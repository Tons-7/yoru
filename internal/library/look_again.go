package library

import (
	"context"
	"time"
)

func (p *Playback) LookAgain(ctx context.Context, req PlayRequest) error {
	if p.holdsFinished(ctx, req) {
		return nil
	}
	aired, airsAt := p.store.EpisodeAired(ctx, req.AnimeID, req.Episode)
	if !aired && airsAt > time.Now().Unix() {
		return noRelease(Candidates{}, req, aired, airsAt)
	}
	found, err := p.finder.Find(ctx, Request{
		AnimeID: req.AnimeID, Episode: req.Episode, Season: req.Season, Prefs: req.Prefs, Background: true,
	})
	if err != nil {
		return err
	}
	if found.Best != nil {
		return nil
	}
	return noRelease(found, req, aired, airsAt)
}
