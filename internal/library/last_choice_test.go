package library

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
)

type sortedSite struct {
	subbed, raws []indexer.Torrent
	askedRaw     int
	down         error
}

func (*sortedSite) Name() string { return "site" }
func (s *sortedSite) Search(_ context.Context, q indexer.Query) ([]indexer.Torrent, error) {
	if q.Category == indexer.CategoryRaw {
		s.askedRaw++
		return s.raws, s.down
	}
	return s.subbed, s.down
}

func rawTorrent(hash, title string, age time.Duration) indexer.Torrent {
	raw := release(hash, title, 40)
	raw.Category, raw.Published = "Anime - Raw", time.Now().Add(-age)
	return raw
}

func TestARawIsOfferedWhenNothingElseIsOut(t *testing.T) {
	const title = "[Ohys-Raws] Sousou no Frieren - 01 (NTV 1280x720 x264 AAC).mp4"
	fresh, old := rawTorrent(goodHash, title, time.Hour), rawTorrent(goodHash, title, 400*24*time.Hour)
	otherEpisode := rawTorrent(goodHash, "[Ohys-Raws] Sousou no Frieren - 02 (NTV 1280x720 x264 AAC).mp4", time.Hour)
	otherShow := release(otherHash, "[Group] Bocchi the Rock - 01 [1080p].mkv", 90)
	dead := release(otherHash, "[Group] Sousou no Frieren - 01 [1080p].mkv", 0)
	for name, c := range map[string]struct {
		site  sortedSite
		audio string
		raw   string
		asked int
		says  string
	}{
		"only a raw, just out":       {site: sortedSite{raws: []indexer.Torrent{fresh}}, raw: title, asked: 1, says: "subs usually follow"},
		"only a raw, long out":       {site: sortedSite{raws: []indexer.Torrent{old}}, raw: title, asked: 1, says: "only as a raw broadcast, without subtitles"},
		"a raw of another episode":   {site: sortedSite{raws: []indexer.Torrent{otherEpisode}}, asked: 1, says: "no release found"},
		"another show has a release": {site: sortedSite{subbed: []indexer.Torrent{otherShow}, raws: []indexer.Torrent{fresh}}, raw: title, asked: 1, says: "raw broadcast"},
		"a subtitled one nobody has": {site: sortedSite{subbed: []indexer.Torrent{dead}, raws: []indexer.Torrent{fresh}}, says: "nobody is sharing"},
		"the dub is wanted":          {site: sortedSite{raws: []indexer.Torrent{fresh}}, audio: "dub", says: "no release found"},
		"nothing at all":             {site: sortedSite{}, asked: 1, says: "no release found"},
	} {
		p := newPlayback(t, newFakeEngine(), nil)
		p.finder = NewFinder(p.store, &c.site, discard())
		req := askFor(1)
		if c.audio != "" {
			req.Prefs.Audio = c.audio
		}
		_, _, err := p.candidates(t.Context(), req)
		var missing *NoRelease
		if !errors.As(err, &missing) || missing.RawTitle != c.raw || c.site.askedRaw != c.asked || !strings.Contains(err.Error(), c.says) {
			t.Errorf("%s: raw %+v, asked for raws %d times, %v; want %q after %d", name, missing, c.site.askedRaw, err, c.raw, c.asked)
			continue
		}
		req.AllowRaw = true
		if got, _, err := p.candidates(t.Context(), req); c.raw != "" && (err != nil || got[0].Torrent.InfoHash != goodHash) {
			t.Errorf("%s: the raw was offered and doesn't play: %+v, %v", name, got, err)
		}
	}
}

func TestARawIsNotAskedForBesideARelease(t *testing.T) {
	site := &sortedSite{subbed: []indexer.Torrent{release(goodHash, "[Group] Sousou no Frieren - 01 [1080p].mkv", 9)}}
	p := newPlayback(t, newFakeEngine(), nil)
	p.finder = NewFinder(p.store, site, discard())
	if _, _, err := p.candidates(t.Context(), askFor(1)); err != nil || site.askedRaw != 0 {
		t.Errorf("%v, asked for raws %d times with a release there", err, site.askedRaw)
	}
	site.subbed = nil
	if _, err := p.finder.Find(t.Context(), Request{AnimeID: 1, Episode: 2, Season: 1, Prefs: score.DefaultPreferences()}); err != nil || site.askedRaw != 0 {
		t.Errorf("%v, a search nobody sees asked for raws %d times", err, site.askedRaw)
	}
}

func TestTheNextEpisodeWithoutAReleaseIsKnown(t *testing.T) {
	ctx := t.Context()
	site := &sortedSite{}
	p := newPlayback(t, newFakeEngine(), nil)
	p.finder = NewFinder(p.store, site, discard())
	look := func() {
		t.Helper()
		p.finder.Find(ctx, Request{AnimeID: 1, Episode: 2, Season: 1, Prefs: score.DefaultPreferences()})
	}
	says := func(when string, want bool) {
		t.Helper()
		if next, none := p.NextWithoutRelease(ctx, 1, 1); none != want || none && next != (store.Pick{AnimeID: 1, Episode: 2}) {
			t.Errorf("%s: %+v, %v; want %v", when, next, none, want)
		}
	}
	says("before anyone looked", false)
	dub := Request{AnimeID: 1, Episode: 2, Season: 1, Prefs: score.DefaultPreferences(), Raws: true}
	dub.Prefs.Audio = "dub"
	p.finder.Find(ctx, dub)
	dub.Raws, dub.Background = false, true
	p.finder.Find(ctx, dub)
	says("after someone looked for a dub in the list, or for a dub alert", false)
	look()
	says("after a search that found nothing", true)
	NewPrefetcher(p.store, p.finder, p.torrent, discard()).PrefsChanged()
	says("after the rules changed", false)
	site.down = errors.New("site: HTTP 500")
	look()
	says("when the site didn't answer", false)
	site.down = nil
	look()
	site.subbed = []indexer.Torrent{release(goodHash, "[Group] Sousou no Frieren - 02 [1080p].mkv", 9)}
	look()
	says("once a release is out", false)
	site.subbed = nil
	look()
	says("with the release gone again", true)
	own := filepath.Join(t.TempDir(), "Frieren - 02.mkv")
	if err := os.WriteFile(own, make([]byte, 1024), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := p.store.SaveLocalFiles(ctx, 77, []store.LocalFile{{Path: own, Size: 1024, AnimeID: 1, Episode: 2, Season: 1, Confidence: 1}}); err != nil {
		t.Fatal(err)
	}
	says("with a file of your own", false)
	var nobody *Playback
	if _, none := nobody.NextWithoutRelease(ctx, 1, 1); none {
		t.Error("a missing player says there is no release")
	}
}
