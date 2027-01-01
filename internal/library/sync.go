package library

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

type Sync struct {
	store    *store.Store
	al       *anilist.Client
	mal      *MALSync
	importer *Importer
	pulls    func(context.Context) bool
	log      *slog.Logger

	pushing sync.Mutex
	sending sync.WaitGroup
}

func NewSync(s *store.Store, al *anilist.Client, log *slog.Logger) *Sync {
	return &Sync{store: s, al: al, log: log}
}

func (s *Sync) WithMAL(m *MALSync) *Sync {
	s.mal = m
	return s
}

func (s *Sync) WithImporter(i *Importer) *Sync {
	s.importer = i
	return s
}

func (s *Sync) WithPulls(pulls func(context.Context) bool) *Sync {
	s.pulls = pulls
	return s
}

type SyncReport struct {
	Pushed     int `json:"pushed"`
	Failed     int `json:"failed"`
	Pulled     int `json:"pulled"`
	Favourites int `json:"favourites"`

	reached bool
}

const AuthErrorSetting = "anilist.auth_error"

var ErrReconnect = errors.New("anilist rejected the token; reconnect AniList in Settings")

const pushBatch = 100

func (s *Sync) Run(ctx context.Context) (SyncReport, error) {
	rep, err := s.run(ctx)
	if err == nil && rep.reached {
		if v, _ := s.store.Setting(ctx, AuthErrorSetting); v != "" {
			s.store.SetSetting(ctx, AuthErrorSetting, "")
		}
	}
	return rep, err
}

func (s *Sync) run(ctx context.Context) (SyncReport, error) {
	var rep SyncReport
	if !s.al.Authenticated() {
		return rep, nil
	}
	pushing := ctx
	ctx = anilist.Background(ctx)

	dirty, err := s.store.DirtyEntries(ctx, pushBatch)
	if err != nil {
		return rep, err
	}

	userID, _ := s.store.SettingInt(ctx, "anilist.user_id")
	takes := s.pulls == nil || s.pulls(ctx)
	pulls := s.importer != nil && userID > 0 && takes
	held := s.al.Held
	if userID > 0 && (pulls || len(dirty) > 0) {
		asked := time.Now()
		entries, err := s.al.List(ctx, userID)
		if err != nil && !errors.Is(err, anilist.ErrIncomplete) {
			return rep, s.refused(ctx, err)
		}
		rep.reached = true
		onList := make(map[int]*anilist.ListEntry, len(entries))
		for i, e := range entries {
			onList[e.MediaID] = &entries[i]
		}
		held = func(ctx context.Context, animeID int) (*anilist.ListEntry, error) {
			if e := onList[animeID]; e != nil {
				return e, nil
			}
			return s.al.Held(ctx, animeID)
		}
		if pulls {
			res, err := s.importer.take(ctx, entries, store.ImportMerge, asked)
			if err != nil {
				return rep, err
			}
			rep.Pulled = res.Entries
		}
	}

	for _, d := range dirty {
		if err := s.al.Yield(ctx); err != nil {
			return rep, err
		}
		if err := s.pushLatest(pushing, d.AnimeID, false, held); err != nil {
			rep.Failed++
			s.log.Warn("push progress", "anime", d.AnimeID, "err", err)

			if errors.Is(err, ErrReconnect) {
				return rep, err
			}
			if err := s.store.PushFailed(ctx, "anilist", d.AnimeID); err != nil {
				return rep, err
			}
			if anilist.Unreachable(ctx, err) {
				break
			}
			continue
		}
		rep.Pushed++
		rep.reached = true
	}

	if rep.Pushed > 0 {
		s.log.Info("progress synced", "entries", rep.Pushed)
	}

	if userID > 0 {
		err := s.favourites(ctx, userID, takes, &rep)
		if errors.Is(err, ErrReconnect) {
			return rep, err
		}
		if err != nil {
			s.log.Warn("sync favourites", "err", err)
		}
	}
	return rep, nil
}

func (s *Sync) favourites(ctx context.Context, userID int, takes bool, rep *SyncReport) error {
	dirty, err := s.store.DirtyFavourites(ctx)
	if err != nil || !takes && len(dirty) == 0 {
		return err
	}
	remote, err := s.al.Favourites(ctx, userID)
	if err != nil {
		return s.refused(ctx, err)
	}
	rep.reached = true

	on := make(map[int]bool, len(remote))
	for _, id := range remote {
		on[id] = true
	}

	for _, change := range dirty {
		if change.AnimeID <= 0 {
			if err := s.store.MarkFavouriteSynced(ctx, change.AnimeID, change.Favourite); err != nil {
				return err
			}
			continue
		}
		if on[change.AnimeID] != change.Favourite {
			if err := s.refused(ctx, s.al.ToggleFavourite(ctx, change.AnimeID)); err != nil {
				if errors.Is(err, ErrReconnect) {
					return err
				}
				s.log.Warn("push favourite", "anime", change.AnimeID, "err", err)
				continue
			}
			on[change.AnimeID] = change.Favourite
		}
		if err := s.store.MarkFavouriteSynced(ctx, change.AnimeID, change.Favourite); err != nil {
			return err
		}
	}
	if !takes {
		return nil
	}

	ids := make([]int, 0, len(on))
	for id, fav := range on {
		if fav {
			ids = append(ids, id)
		}
	}
	held, err := s.store.ApplyRemoteFavourites(ctx, ids)
	if err != nil {
		return err
	}
	rep.Favourites = held

	if s.importer != nil {
		missing, err := s.store.Unhydrated(ctx, ids)
		if err != nil {
			return err
		}
		if _, err := s.importer.Hydrate(ctx, missing); err != nil {
			s.log.Warn("hydrate favourites", "err", err)
		}
	}
	return nil
}

func (s *Sync) PushOne(ctx context.Context, animeID int) error {
	var onMAL, onAniList error
	var there sync.WaitGroup
	if s.mal != nil {
		there.Go(func() { onMAL = s.mal.PushOne(ctx, animeID) })
	}
	listed := s.al.Authenticated() && animeID > 0
	if listed {
		onAniList = s.pushLatest(ctx, animeID, true, s.al.Held)
	}
	there.Wait()
	if s.mal != nil && listed && onAniList == nil {
		onAniList = s.pushLatest(ctx, animeID, false, s.al.Held)
	}
	return errors.Join(onMAL, onAniList)
}

func (s *Sync) refused(ctx context.Context, err error) error {
	if errs, ok := errors.AsType[anilist.Errors](err); ok && errs.Unauthorized() {
		s.store.SetSetting(ctx, AuthErrorSetting, "true")
		return ErrReconnect
	}
	return err
}

type heldEntry func(ctx context.Context, animeID int) (*anilist.ListEntry, error)

func (s *Sync) pushLatest(ctx context.Context, animeID int, force bool, held heldEntry) error {
	s.pushing.Lock()
	defer s.pushing.Unlock()
	entry, err := s.store.ListEntry(ctx, animeID)
	if err != nil || entry.AnimeID == 0 || (!entry.Dirty && !force) {
		return err
	}
	there, err := held(ctx, animeID)
	if err != nil {
		return s.refused(ctx, err)
	}
	return s.refused(ctx, s.push(ctx, entry, there))
}

func (s *Sync) push(ctx context.Context, d store.DirtyEntry, held *anilist.ListEntry) error {
	want, there := d, 0
	if held != nil {
		there = held.Repeat
		last, met, err := s.store.Pushed(ctx, store.AniListTracker, d.AnimeID)
		if err != nil {
			return err
		}
		remote := standing{Progress: held.Progress, Score: held.Score, Repeat: held.Repeat, Updated: int64(held.UpdatedAt)}
		if held.Status != nil {
			remote.Status = *held.Status
		}
		merged := standingOf(d)
		if !met || held.UpdatedAt > d.RemoteUpdated {
			merged = settle(merged, toldOf(last), met, remote)
		}
		finished := held.CompletedAt.String()
		if merged.same(remote) && (finished != "" || merged.Status != "COMPLETED" || d.CompletedAt == "") {
			entry := toEntry(*held)
			if entry.StartedAt == "" {
				entry.StartedAt = d.StartedAt
			}
			return s.store.TakeRemote(ctx, entry, d.Changed)
		}
		want.Status, want.Progress, want.Score, want.Repeat = merged.Status, merged.Progress, merged.Score, merged.Repeat
		if merged.Status == "COMPLETED" && d.Status != "COMPLETED" && finished != "" {
			want.CompletedAt = finished
		}
	}

	var completed *anilist.FuzzyDate
	if strings.EqualFold(want.Status, "COMPLETED") {
		completed = fuzzyDate(want.CompletedAt)
	}

	repeat, lower, holds := countToSend(want.Repeat, there, d.Undone)
	saved, err := s.al.SetProgress(ctx, d.AnimeID, want.Progress, want.Status, completed, repeat, want.Score,
		d.ScoreCleared && want.Score == 0, lower)
	if err != nil {
		return err
	}
	if !standingOf(want).same(standingOf(d)) {
		if kept, err := s.store.TakeMerged(ctx, want); err != nil || !kept {
			return err
		}
	}
	if err := s.store.ClearDirtyAt(ctx, d.AnimeID, saved.ID, saved.UpdatedAt, d.Changed); err != nil {
		return err
	}
	return s.store.MarkPushed(ctx, store.AniListTracker, d.AnimeID, want.Progress, want.Status, want.Score, holds)
}

func fuzzyDate(s string) *anilist.FuzzyDate {
	parts := strings.Split(s, "-")
	if len(parts) != 3 {
		return nil
	}
	year, err1 := strconv.Atoi(parts[0])
	month, err2 := strconv.Atoi(parts[1])
	day, err3 := strconv.Atoi(parts[2])
	if err1 != nil || err2 != nil || err3 != nil || year == 0 {
		return nil
	}
	date := &anilist.FuzzyDate{Year: &year}
	if month > 0 {
		date.Month = &month
		if day > 0 {
			date.Day = &day
		}
	}
	return date
}

func (s *Sync) Watched(ctx context.Context, animeID, episode int) error {
	seen, err := s.store.SeenInVideo(ctx, animeID, episode)
	if err != nil {
		s.log.Warn("episodes in the same video", "anime", animeID, "episode", episode, "err", err)
	}
	changed := false
	for _, number := range seen {
		moved, err := s.store.MarkWatched(ctx, animeID, number)
		if err != nil {
			return err
		}
		changed = changed || moved
	}
	if !changed {
		return nil
	}
	s.log.Info("episode watched", "anime", animeID, "episodes", seen)

	s.sending.Go(func() {
		ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 5*time.Minute)
		defer cancel()
		if err := s.PushOne(ctx, animeID); err != nil {
			s.log.Warn("send the watched episode", "anime", animeID, "err", err)
		}
	})
	return nil
}

const removeLimit = 90 * time.Second

func (s *Sync) Remove(ctx context.Context, animeID int) error {
	s.pushing.Lock()
	defer s.pushing.Unlock()
	if s.mal != nil {
		s.mal.mu.Lock()
		defer s.mal.mu.Unlock()
	}
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), removeLimit)
	defer cancel()
	entry, err := s.store.ListEntry(ctx, animeID)
	if err != nil {
		return err
	}
	if s.mal != nil {
		if err := s.mal.Removable(ctx, animeID); err != nil {
			return fmt.Errorf("remove from MyAnimeList: %w", err)
		}
	}
	if entry.ID > 0 && s.al.Authenticated() {
		if err := s.al.DeleteEntry(ctx, entry.ID); err != nil {
			return fmt.Errorf("remove from AniList: %w", s.refused(ctx, err))
		}
	}
	if s.mal != nil {
		if err := s.mal.Remove(ctx, animeID); err != nil {
			return fmt.Errorf("remove from MyAnimeList: %w", err)
		}
	}
	if s.importer != nil {
		s.importer.removed.note(animeID)
	}
	return s.store.RemoveListEntry(ctx, animeID)
}
