package library

import (
	"context"
	"errors"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/store"
)

var errNotReadied = errors.New("next episode not readied")

func NotReadied(err error) bool { return errors.Is(err, errNotReadied) }

func (p *Playback) ReadyNext(ctx context.Context, animeID, episode int) (store.Pick, error) {
	if p == nil || p.torrent == nil || p.prefetch == nil {
		return store.Pick{}, errNotReadied
	}
	if global, err := p.store.Prefs(ctx, 0); err != nil || !global.Bool("playback.ready_next") {
		return store.Pick{}, errNotReadied
	}
	picks, fromList, err := p.store.PlayOrder(ctx, animeID, episode, 1)
	if err != nil || len(picks) == 0 {
		return store.Pick{}, errNotReadied
	}
	next := picks[0]
	if _, ok := localCopy(ctx, p.store, p.log, next.AnimeID, next.Episode); ok {
		return next, nil
	}

	rec, held, err := p.store.TorrentForEpisode(ctx, next.AnimeID, epKey(next.Episode))
	if err != nil {
		return next, err
	}
	wanted, fetched, added := false, false, false
	outdated := ""
	if held && p.prefetch.chosenBeforeRules(ctx, rec) {
		outdated = rec.InfoHash
	}
	if !held || outdated != "" {
		if rec, held = p.prefetch.peekFetching(next.AnimeID, next.Episode); held {
			wanted = true
		} else {
			prefs, err := p.store.Prefs(ctx, next.AnimeID)
			if err != nil {
				return next, errNotReadied
			}
			before, err := p.torrent.Live(ctx)
			if err != nil {
				return next, err
			}
			loads := int64(readiedRoom)
			if p.prefetch.aheadCovers(animeID, next, fromList > 0) {
				loads = wholeEpisode
			}
			if _, _, err := p.prefetch.fetchRelease(ctx, next.AnimeID, next.Episode, 0, Preferences(prefs), false, "", loads); err != nil {
				rest := context.WithoutCancel(ctx)
				if left, ok, _ := p.store.TorrentForEpisode(rest, next.AnimeID, epKey(next.Episode)); ok && left.InfoHash != outdated && !errors.Is(err, errOvertaken) && !p.prefetch.Claimed(left.InfoHash) {
					if _, had := before[strings.ToLower(left.InfoHash)]; !had {
						p.markReadied(rest, left, true)
					} else {
						p.markFileReadied(rest, left, true)
					}
				}
				return next, err
			}
			if rec, held, err = p.store.TorrentForEpisode(ctx, next.AnimeID, epKey(next.Episode)); err != nil || !held {
				return next, errNotReadied
			}
			_, had := before[strings.ToLower(rec.InfoHash)]
			fetched, added = true, !had
		}
	}
	if p.prefetch.pausedByUser(rec.InfoHash) || p.prefetch.pausedByUser(FileKey(rec.InfoHash, rec.FileIndex)) {
		return next, errNotReadied
	}

	live, err := p.torrent.Live(ctx)
	if err != nil {
		return next, err
	}
	id, ok := live[strings.ToLower(rec.InfoHash)]
	if !ok {
		return next, errNotReadied
	}
	var was readyBefore
	if !wanted && !fetched {
		wanted, was = p.prefetch.leaveRunning(ctx, id, rec.FileIndex)
	}
	if err := p.torrent.Start(ctx, id); err != nil {
		p.log.Debug("ready next: start", "torrent", id, "err", err)
	}
	err = p.torrent.Prewarm(ctx, id, rec.FileIndex, 0)
	if wanted || p.prefetch.aheadCovers(animeID, next, fromList > 0) {
		return next, err
	}
	rest := context.WithoutCancel(ctx)
	if _, starting := p.Stage(next.AnimeID, next.Episode); starting || p.prefetch.filePlaying(rest, rec) {
		p.log.Info("the readied episode is playing now; its download is left running", "anime", next.AnimeID, "episode", next.Episode)
		return next, err
	}
	if p.inLine(rest, rec) {
		p.log.Info("the readied episode is in the download line now; its download is left running", "anime", next.AnimeID, "episode", next.Episode)
		return next, err
	}
	alone, rested := p.prefetch.rest(rest, id, rec, err == nil, was)
	switch {
	case alone && added:
		p.markReadied(rest, rec, true)
	case rested:
		if alone {
			p.markReadied(rest, rec, false)
		}
		p.markFileReadied(rest, rec, fetched)
	}
	return next, err
}

func (p *Playback) NextWithoutRelease(ctx context.Context, animeID, episode int) (store.Pick, bool) {
	if p == nil || p.finder == nil {
		return store.Pick{}, false
	}
	picks, _, err := p.store.PlayOrder(ctx, animeID, episode, 1)
	if err != nil || len(picks) == 0 || !p.finder.foundNone(picks[0].AnimeID, picks[0].Episode) {
		return store.Pick{}, false
	}
	next := picks[0]
	if _, held, err := p.store.PlayableForEpisode(ctx, next.AnimeID, epKey(next.Episode)); err != nil || held {
		return store.Pick{}, false
	}
	if _, ok := localCopy(ctx, p.store, p.log, next.AnimeID, next.Episode); ok {
		return store.Pick{}, false
	}
	if prefs, err := p.store.Prefs(ctx, next.AnimeID); err == nil && p.inBrowser(animeID, episode) {
		p.prefetch.PrepareTarget(next.AnimeID, next.Episode, 0, Preferences(prefs))
	}
	return next, true
}

func (p *Playback) inLine(ctx context.Context, rec store.TorrentRecord) bool {
	active, err := p.store.ActiveQueued(ctx)
	return err == nil && slices.Contains(active, store.EpisodeRef{AnimeID: rec.AnimeID, EpKey: rec.EpKey})
}

func (p *Playback) markFileReadied(ctx context.Context, rec store.TorrentRecord, added bool) {
	if rec.FileIndex < 0 {
		return
	}
	mark := p.store.RenewFileReadied
	if added {
		mark = p.store.MarkFileReadied
	}
	if err := mark(ctx, rec.InfoHash, rec.FileIndex, time.Now().Unix()); err != nil {
		p.log.Warn("note the episode of a pack readied ahead", "anime", rec.AnimeID, "episode", rec.EpKey, "err", err)
	}
}

func (p *Playback) markReadied(ctx context.Context, rec store.TorrentRecord, added bool) {
	now := time.Now().Unix()
	var err error
	if added {
		err = p.store.MarkReadied(ctx, rec.InfoHash, now)
	} else {
		err = p.store.RenewReadied(ctx, rec.InfoHash, now)
	}
	if err != nil {
		p.log.Warn("note the download readied ahead", "anime", rec.AnimeID, "episode", rec.EpKey, "err", err)
		return
	}
	if added {
		p.log.Info("the next episode was added only to start fast; it goes if not played within the hour",
			"anime", rec.AnimeID, "episode", rec.EpKey)
	}
}

func (p *Playback) tidyReadiedFiles(ctx context.Context) (int, error) {
	list, err := p.store.ReadiedFiles(ctx)
	if err != nil || p.cache == nil || p.prefetch == nil {
		return 0, err
	}
	removed := 0
	for _, r := range list {
		episode, _ := strconv.Atoi(r.EpKey)
		if r.Wanted || p.whole(ctx, r.InfoHash, r.FileIndex) || p.prefetch.pausedByUser(r.InfoHash) || p.prefetch.pausedByUser(FileKey(r.InfoHash, r.FileIndex)) {
			if err := p.store.ClearFileReadied(ctx, r.InfoHash, r.FileIndex); err != nil {
				p.log.Warn("keep the episode readied ahead", "err", err)
			}
			continue
		}
		if time.Since(time.Unix(r.At, 0)) < store.ReadiedKeep {
			continue
		}
		if _, starting := p.Stage(r.AnimeID, episode); starting || p.prefetch.inFlight(r.AnimeID, episode) != nil || p.prefetch.Claimed(r.InfoHash) {
			continue
		}
		if _, err := p.cache.RemoveFile(ctx, r.InfoHash, r.FileIndex); err != nil {
			p.log.Warn("remove the episode readied ahead", "anime", r.AnimeID, "episode", r.EpKey, "err", err)
			continue
		}
		removed++
		p.log.Info("the episode readied ahead was not played; its part of the pack is removed", "anime", r.AnimeID, "episode", r.EpKey)
	}
	return removed, nil
}

func (p *Playback) TidyReadied(ctx context.Context) (int, error) {
	if p == nil || p.torrent == nil {
		return 0, nil
	}
	removed, err := p.tidyReadiedFiles(ctx)
	if err != nil {
		return removed, err
	}
	list, err := p.store.ReadiedTorrents(ctx)
	if err != nil || len(list) == 0 {
		return removed, err
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return removed, err
	}
	for _, r := range list {
		episode, _ := strconv.Atoi(r.EpKey)
		if r.Wanted || (p.prefetch != nil && p.prefetch.pausedByUser(r.InfoHash)) {
			if err := p.store.ClearReadied(ctx, r.InfoHash); err != nil {
				p.log.Warn("keep the download readied ahead", "err", err)
				continue
			}
			p.log.Info("the episode readied ahead is wanted now; its download stays", "anime", r.AnimeID, "episode", r.EpKey)
			continue
		}
		if time.Since(time.Unix(r.At, 0)) < store.ReadiedKeep {
			continue
		}
		if _, starting := p.Stage(r.AnimeID, episode); starting {
			continue
		}
		if p.prefetch != nil && p.prefetch.Claimed(r.InfoHash) {
			continue
		}
		id, ok := live[strings.ToLower(r.InfoHash)]
		if !ok {
			continue
		}
		if err := p.torrent.Delete(ctx, id); err != nil {
			p.log.Warn("remove the download readied ahead", "torrent", id, "err", err)
			continue
		}
		if err := p.store.DropTorrentCache(ctx, r.InfoHash); err != nil {
			p.log.Warn("forget the download readied ahead", "torrent", id, "err", err)
			continue
		}
		removed++
		p.log.Info("the episode readied ahead was not played; its download is removed", "anime", r.AnimeID, "episode", r.EpKey)
	}
	return removed, nil
}
