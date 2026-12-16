package library

import (
	"context"
	"errors"
	"strconv"
	"strings"
	"time"

	"yoru/internal/store"
)

var errNotReadied = errors.New("next episode not readied")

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
	if !held {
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
			if _, _, err := p.prefetch.fetch(ctx, next.AnimeID, next.Episode, 0, Preferences(prefs), false); err != nil {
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
	if alone := p.prefetch.rest(rest, id, rec, err == nil, was); alone {
		p.markReadied(rest, rec, added)
	}
	return next, err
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

func (p *Playback) TidyReadied(ctx context.Context) (int, error) {
	if p == nil || p.torrent == nil {
		return 0, nil
	}
	list, err := p.store.ReadiedTorrents(ctx)
	if err != nil || len(list) == 0 {
		return 0, err
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return 0, err
	}
	removed := 0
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
