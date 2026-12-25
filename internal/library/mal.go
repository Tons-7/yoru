package library

import (
	"context"
	"errors"
	"log/slog"
	"sync"

	"yoru/internal/mal"
	"yoru/internal/store"
)

const malTracker = "mal"

const MALAuthErrorSetting = "mal.auth_error"

var ErrMALReconnect = errors.New("myanimelist rejected the token; reconnect MyAnimeList in Settings")

var errMoving = errors.New("the entry changed while it was being read")

type MALSync struct {
	store *store.Store
	mal   *mal.Client
	log   *slog.Logger
	mu    sync.Mutex
}

func NewMALSync(s *store.Store, c *mal.Client, log *slog.Logger) *MALSync {
	return &MALSync{store: s, mal: c, log: log}
}

type MALReport struct {
	Pushed  int `json:"pushed"`
	Failed  int `json:"failed"`
	Skipped int `json:"skipped"`
}

func (m *MALSync) Run(ctx context.Context) (MALReport, error) {
	var rep MALReport
	if m.mal == nil || !m.mal.Authenticated() {
		return rep, nil
	}

	pending, err := m.store.PendingMALPushes(ctx, malTracker, 200)
	if err != nil {
		return rep, err
	}

	onList := map[int]mal.Entry{}
	if len(pending) > 0 {
		entries, err := m.mal.List(ctx)
		if mal.Unauthorized(err) {
			return rep, m.refused(ctx)
		}
		if err != nil {
			return rep, err
		}
		for _, e := range entries {
			onList[e.AnimeID] = e
		}
	}

	for _, e := range pending {
		if mal.Status(e.Status) == "" && e.Progress == 0 {
			rep.Skipped++
			continue
		}

		sent, answer, err := m.pushListed(ctx, e, onList)
		if err != nil {
			return rep, err
		}
		if answer != nil {
			rep.Failed++
			m.log.Warn("mal push", "anime", e.AnimeID, "mal", e.RemoteID, "err", answer)
			if mal.Unauthorized(answer) {
				return rep, m.refused(ctx)
			}
			if err := m.store.PushFailed(ctx, malTracker, e.AnimeID); err != nil {
				return rep, err
			}
			if mal.Unreachable(answer) {
				break
			}
			continue
		}
		if sent {
			rep.Pushed++
		}
	}

	if rep.Pushed > 0 {
		m.log.Info("myanimelist updated", "entries", rep.Pushed)
		m.accepted(ctx)
	}
	return rep, nil
}

func (m *MALSync) pushListed(ctx context.Context, listed store.TrackerEntry, onList map[int]mal.Entry) (sent bool, answer, err error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	e, err := m.store.PendingMALPush(ctx, malTracker, listed.AnimeID)
	if err != nil || e.AnimeID == 0 {
		return false, nil, err
	}
	var held *mal.Entry
	if there, ok := onList[e.RemoteID]; ok {
		held = &there
	}
	if e != listed {
		if held, answer = m.mal.Held(ctx, e.RemoteID); answer != nil {
			return false, answer, nil
		}
	}
	if e, err = m.latest(ctx, e, held); err != nil || e.AnimeID == 0 {
		return false, nil, err
	}
	holds, answer := m.send(ctx, e, held)
	if answer != nil {
		return false, answer, nil
	}
	return true, nil, m.store.MarkPushed(ctx, malTracker, e.AnimeID, e.Progress, e.Status, e.Score, holds)
}

func (m *MALSync) send(ctx context.Context, e store.TrackerEntry, held *mal.Entry) (holds int, err error) {
	there := 0
	if held != nil {
		there = held.Rewatched
	}
	count, lower, holds := countToSend(e.Repeat, there, e.Undone)
	return holds, m.mal.SetProgress(ctx, e.RemoteID, e.Progress, e.Status, count, e.Score, clears(e), lower)
}

func (m *MALSync) PushOne(ctx context.Context, animeID int) error {
	if m.mal == nil || !m.mal.Authenticated() {
		return nil
	}
	m.mu.Lock()
	defer m.mu.Unlock()

	e, err := m.store.PendingMALPush(ctx, malTracker, animeID)
	if err != nil || e.AnimeID == 0 {
		return err
	}
	held, err := m.mal.Held(ctx, e.RemoteID)
	if mal.Unauthorized(err) {
		return m.refused(ctx)
	}
	if err != nil {
		return err
	}
	if e, err = m.latest(ctx, e, held); err != nil || e.AnimeID == 0 {
		return err
	}
	holds, err := m.send(ctx, e, held)
	if err != nil {
		if mal.Unauthorized(err) {
			return m.refused(ctx)
		}
		return err
	}
	m.accepted(ctx)
	return m.store.MarkPushed(ctx, malTracker, e.AnimeID, e.Progress, e.Status, e.Score, holds)
}

func (m *MALSync) latest(ctx context.Context, e store.TrackerEntry, held *mal.Entry) (store.TrackerEntry, error) {
	if held == nil {
		return e, nil
	}
	mark, _, err := m.take(ctx, e.AnimeID, *held)
	if err != nil || mark == nil {
		return e, err
	}
	if _, err := m.store.SeedPushed(ctx, malTracker, []store.TrackerEntry{*mark}); err != nil {
		return e, err
	}
	return m.store.PendingMALPush(ctx, malTracker, e.AnimeID)
}

func (m *MALSync) refused(ctx context.Context) error {
	m.store.SetSetting(ctx, MALAuthErrorSetting, "true")
	return ErrMALReconnect
}

func (m *MALSync) accepted(ctx context.Context) {
	if v, _ := m.store.Setting(ctx, MALAuthErrorSetting); v != "" {
		m.store.SetSetting(ctx, MALAuthErrorSetting, "")
	}
}

func clears(e store.TrackerEntry) bool { return e.Score == 0 && e.LastScore > 0 }

type MALImport struct {
	Entries   int `json:"entries"`
	Matched   int `json:"matched"`
	Unmatched int `json:"unmatched"`
	Applied   int `json:"applied"`
}

func (m *MALSync) Pull(ctx context.Context) (MALImport, error) {
	var rep MALImport
	if m.mal == nil || !m.mal.Authenticated() {
		return rep, nil
	}
	m.mu.Lock()
	defer m.mu.Unlock()

	entries, err := m.mal.List(ctx)
	if mal.Unauthorized(err) {
		return rep, m.refused(ctx)
	}
	if err != nil {
		return rep, err
	}
	m.accepted(ctx)
	rep.Entries = len(entries)

	malIDs := make([]int, 0, len(entries))
	for _, e := range entries {
		malIDs = append(malIDs, e.AnimeID)
	}
	mapping, err := m.store.AniListIDsForMAL(ctx, malIDs)
	if err != nil {
		return rep, err
	}

	var marks []store.TrackerEntry
	for _, e := range entries {
		animeID, ok := mapping[e.AnimeID]
		if !ok {
			rep.Unmatched++
			continue
		}
		rep.Matched++

		mark, applied, err := m.take(ctx, animeID, e)
		if err != nil {
			return rep, err
		}
		if applied {
			rep.Applied++
		}
		if mark != nil {
			marks = append(marks, *mark)
		}
	}
	if _, err := m.store.SeedPushed(ctx, malTracker, marks); err != nil {
		return rep, err
	}
	if err := m.store.Pulled(ctx, malTracker); err != nil {
		return rep, err
	}

	if rep.Applied > 0 {
		m.log.Info("myanimelist changes applied", "entries", rep.Applied)
	}
	return rep, nil
}

func (m *MALSync) take(ctx context.Context, animeID int, e mal.Entry) (mark *store.TrackerEntry, applied bool, err error) {
	remote := store.TrackerEntry{
		AnimeID: animeID, RemoteID: e.AnimeID,
		Progress: e.Watched, Status: e.ListStatus(), Score: e.LocalScore(), Repeat: e.Rewatched,
	}
	last, seen, err := m.store.Pushed(ctx, malTracker, animeID)
	if err != nil {
		return nil, false, err
	}
	here := 0
	for tries := 0; ; tries++ {
		local, err := m.store.ListEntry(ctx, animeID)
		if err != nil {
			return nil, false, err
		}
		here = local.Repeat
		switch {
		case seen && (mal.MALScore(last.Score) == e.Score || e.Score == 0 && last.Score < 5):
			remote.Score = last.Score
		case !seen && mal.MALScore(local.Score) == e.Score:
			remote.Score = local.Score
		}
		apply := pulled(remote, local, last, seen, e)
		if apply == nil {
			break
		}
		apply.Since = local.Changed
		if applied, err = m.store.ApplyRemote(ctx, *apply); err != nil {
			return nil, false, err
		}
		if applied {
			break
		}
		if tries == 3 {
			return nil, false, errMoving
		}
	}
	if seen && agrees(last, remote, here) {
		return nil, applied, nil
	}
	return &remote, applied, nil
}

func pulled(remote store.TrackerEntry, local store.DirtyEntry, last store.TrackerEntry, seen bool, e mal.Entry) *store.RemoteEntry {
	site := store.RemoteEntry{AnimeID: remote.AnimeID, Status: remote.Status, Progress: remote.Progress, Score: remote.Score, Repeat: remote.Repeat,
		Finished: e.Finished, Updated: e.Updated}
	if seen && agrees(last, remote, local.Repeat) {
		return nil
	}
	if local.AnimeID == 0 {
		return &site
	}
	mine, theirs := standingOf(local), standing{Status: remote.Status, Progress: remote.Progress, Score: remote.Score, Repeat: remote.Repeat}
	if !e.Updated.IsZero() {
		theirs.Updated = e.Updated.Unix()
	}
	merged := settle(mine, toldOf(last), seen, theirs)
	if merged.same(mine) {
		return nil
	}
	site.Status, site.Progress, site.Score, site.Repeat = merged.Status, merged.Progress, merged.Score, merged.Repeat
	return &site
}

func agrees(told, site store.TrackerEntry, here int) bool {
	sameCount := told.Repeat == site.Repeat || told.Repeat < 0 && site.Repeat != here
	return told.Progress == site.Progress && told.Status == site.Status && told.Score == site.Score && sameCount
}

func (m *MALSync) Remove(ctx context.Context, animeID int) error {
	if m.mal == nil || !m.mal.Authenticated() {
		return nil
	}
	malID, err := m.store.MalID(ctx, animeID)
	if err != nil || malID == 0 {
		return err
	}
	shared, err := m.store.HandOverMAL(ctx, malTracker, animeID)
	if err != nil || shared {
		return err
	}
	err = m.mal.DeleteEntry(ctx, malID)
	if mal.Unauthorized(err) {
		return m.refused(ctx)
	}
	return err
}

func (m *MALSync) Removable(ctx context.Context, animeID int) error {
	if m.mal == nil || !m.mal.Authenticated() {
		return nil
	}
	malID, err := m.store.MalID(ctx, animeID)
	if err != nil || malID == 0 {
		return err
	}
	_, err = m.mal.Held(ctx, malID)
	if mal.Unauthorized(err) {
		return m.refused(ctx)
	}
	return err
}
