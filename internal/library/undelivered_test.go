package library

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/parse"
	"yoru/internal/score"
	"yoru/internal/torrent"
)

type siteThat struct {
	name    string
	results []indexer.Torrent
	fails   func(query string) error
}

func (s siteThat) Name() string { return s.name }
func (s siteThat) Search(_ context.Context, q indexer.Query) ([]indexer.Torrent, error) {
	if s.fails != nil {
		if err := s.fails(q.Text); err != nil {
			return nil, err
		}
	}
	return s.results, nil
}

func ranked(prefs score.Preferences, change func(*score.Candidate), titles ...string) []score.Result {
	var cands []score.Candidate
	for i, title := range titles {
		c := score.Candidate{Torrent: release(fmt.Sprintf("%040d", i+1), title, 40), Release: parse.Parse(title)}
		if change != nil {
			change(&c)
		}
		cands = append(cands, c)
	}
	return score.Rank(cands, prefs)
}

func TestNoReleaseBlamesTheSettingsOnlyWhenTheyAreTheCause(t *testing.T) {
	prefs := score.DefaultPreferences()
	avoiding := prefs
	avoiding.AvoidGroups = []string{"Bad"}
	wrong := ranked(prefs, func(c *score.Candidate) { c.WrongShow = true }, "[A] Other Show - 05 [1080p].mkv")
	unshared := ranked(prefs, func(c *score.Candidate) { c.Torrent.Seeders = 0 }, "[A] Show - 05 [1080p].mkv")
	avoided := ranked(avoiding, nil, "[Bad] Show - 05 [1080p].mkv")
	for name, c := range map[string]struct {
		results []score.Result
		problem string
		want    string
	}{
		"nothing":                 {nil, "", "no release found for episode 5"},
		"only other shows":        {wrong, "", "no release found for episode 5"},
		"a site failed":           {wrong, "nyaa timed out", "no release found for episode 5. Not every release site answered: nyaa timed out"},
		"no seeders":              {append(wrong, unshared...), "", "nobody is sharing a usable copy of episode 5 right now"},
		"an avoided group too":    {append(unshared, avoided...), "", "found 1 release for episode 5, but none met your quality or audio preferences: pick one by hand or change the settings"},
		"two of an avoided group": {append(avoided, avoided...), "", "found 2 releases for episode 5, but none met your quality or audio preferences: pick one by hand or change the settings"},
	} {
		err := noRelease(Candidates{Results: c.results, Problem: c.problem}, PlayRequest{Episode: 5}, true, 0)
		if err.Error() != c.want {
			t.Errorf("%s: %q, want %q", name, err, c.want)
		}
	}
}

func TestNoReleaseSaysWhenOnlyTheOtherAudioExists(t *testing.T) {
	dub := score.DefaultPreferences()
	dub.Audio = "dub"
	japanese := ranked(dub, nil, "[A] Show - 05 [1080p].mkv")
	err := noRelease(Candidates{Results: japanese}, PlayRequest{Episode: 5, Prefs: dub}, true, 0)
	want := "no English dub found for episode 5, only 1 release without one: pick one by hand, or switch this show to Japanese"
	if err.Error() != want {
		t.Errorf("%q, want %q", err, want)
	}
}

func TestFindNamesTheSiteThatFailed(t *testing.T) {
	st := monsterStore(t)
	busy := func(string) error { return errors.New("HTTP 429 (asked to wait 10m0s)") }
	both := func(tosho ...indexer.Torrent) indexer.Source {
		return indexer.Multi{Sources: []indexer.Source{siteThat{name: "nyaa", fails: busy}, siteThat{name: "tokyotosho", results: tosho}}}
	}
	ask := Request{AnimeID: 19, Episode: 3, Season: 1, Prefs: score.DefaultPreferences()}

	got, err := NewFinder(st, both(), discard()).Find(context.Background(), ask)
	if err != nil {
		t.Fatal(err)
	}
	if got.Problem != "nyaa is busy; try again in a minute" {
		t.Errorf("problem = %q", got.Problem)
	}
	for wait, want := range map[time.Duration]string{
		30 * time.Second:               "nyaa is busy; try again in a minute",
		8*time.Minute + 20*time.Second: "nyaa is busy; try again in 9 minutes",
	} {
		if got := SiteProblem(fmt.Errorf("nyaa: %w", &indexer.Paused{Status: 429, Wait: wait})); got != want {
			t.Errorf("a pause of %s reads %q, want %q", wait, got, want)
		}
	}

	lone := indexer.Multi{Sources: []indexer.Source{siteThat{name: "nyaa", fails: func(q string) error {
		if q != "kaibutsu" {
			return errors.New("HTTP 503")
		}
		return nil
	}, results: []indexer.Torrent{release(goodHash, "[sam] Kaibutsu - 08 [1080p].mkv", 9)}}}}
	f := NewFinder(st, lone, discard())
	f.Ask(19, 3, "kaibutsu", nil)
	if got, err = f.Find(context.Background(), ask); err != nil {
		t.Fatal(err)
	}
	if len(got.Queries) != 1 || got.Problem != "nyaa is having trouble right now" {
		t.Errorf("queries %v, problem %q; failed searches count as searched", got.Queries, got.Problem)
	}
	if got.Asked == nil || got.Asked.Found != 1 || got.Asked.Dropped != 1 || got.Asked.Problem != "" {
		t.Errorf("asked = %+v; the typed search found one release and it was not episode 3", got.Asked)
	}
}

func TestAPastedMagnetIsShownWhenTheSearchTurnedItsReleaseDown(t *testing.T) {
	st := monsterStore(t)
	for name, title := range map[string]string{
		"another episode": "[sam] Monster (2004) - 08 (DVD 572p)",
		"another show":    "[sam] Naruto - 03 [1080p].mkv",
	} {
		f := NewFinder(st, fixedIndexer{results: []indexer.Torrent{release(goodHash, title, 48)}}, discard())
		f.Ask(19, 3, "", &indexer.Torrent{Title: title, InfoHash: goodHash, Indexer: Pasted})
		got, err := f.Find(context.Background(), Request{AnimeID: 19, Episode: 3, Season: 1, Prefs: score.DefaultPreferences()})
		if err != nil {
			t.Fatal(err)
		}
		if len(got.Results) != 1 || got.Results[0].Torrent.Indexer != Pasted || got.Results[0].WrongShow {
			t.Errorf("%s: %+v, want the pasted magnet", name, got.Results)
		}
		if got.Best != nil {
			t.Errorf("%s: a pasted release could be chosen automatically", name)
		}
	}
}

func TestAFailedStartSaysWhyInPlainWords(t *testing.T) {
	few := fmt.Errorf("no data from the swarm: %w after 8s", errNoPeers)
	list := fmt.Errorf("inspect torrent: %w", torrent.ErrNoFileList)
	stall := fmt.Errorf("no data from the swarm: %w: nothing arrived for 45s", errStalled)
	disk := fmt.Errorf("no data from the swarm: %w: write D:\\x: There is not enough space on the disk.", errDisk)
	missing := fmt.Errorf("%w: %q", errNotInside, "Show - 08")
	vpn := fmt.Errorf("add torrent: %w: waiting for ProtonVPN to connect", torrent.ErrUnavailable)
	for name, c := range map[string]struct {
		causes []error
		picked bool
		want   string
	}{
		"nobody":     {[]error{few, list}, false, "nobody is sharing episode 5 right now"},
		"picked":     {[]error{list}, true, "nobody is sharing that release right now"},
		"too slow":   {[]error{few, stall}, false, "sending nothing right now"},
		"disk":       {[]error{few, disk, stall}, false, "the download drive can't be written to"},
		"not inside": {[]error{missing, missing}, false, "none of the releases found holds episode 5"},
		"unknown":    {[]error{errors.New("engine /torrents: HTTP 500"), few}, false, "episode 5 could not be started"},
		"vpn":        {[]error{few, vpn}, false, "waiting for ProtonVPN to connect"},
	} {
		err := notDelivered(5, c.picked, c.causes, 12)
		if !strings.Contains(err.Error(), c.want) {
			t.Errorf("%s: %q, want %q in it", name, err, c.want)
		}
		if name != "vpn" && (strings.Contains(err.Error(), "swarm") || strings.Contains(err.Error(), "torrent") || strings.Contains(err.Error(), "(s)")) {
			t.Errorf("%s: %q carries engine words", name, err)
		}
	}
	if err := notDelivered(5, false, []error{vpn}, 0); !errors.Is(err, torrent.ErrUnavailable) {
		t.Error("the page can no longer tell that the network is the cause")
	}
	if err := notDelivered(5, false, []error{few, list, list}, 400); !strings.Contains(err.Error(), "none of the 400 people listed for episode 5 answered. This network may block torrents") {
		t.Errorf("well shared releases that nobody answered for say %q", err)
	}
	if err := notDelivered(5, false, []error{few, missing}, 400); strings.Contains(err.Error(), "may block") {
		t.Errorf("a release that did arrive still blames the network: %q", err)
	}
}

func TestADriveThatRefusesWritesIsNamedAtOnce(t *testing.T) {
	peerProbeDeadline = 200 * time.Millisecond
	t.Cleanup(func() { peerProbeDeadline = 8 * time.Second })
	engine := newFakeEngine()
	engine.stuck[goodHash] = true
	engine.warning = "can't write the download to disk: There is not enough space on the disk."
	p := newPlayback(t, engine, []indexer.Torrent{release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50)})
	started := time.Now()
	_, err := p.Start(context.Background(), PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()})
	if err == nil || !strings.Contains(err.Error(), "the download drive can't be written to") {
		t.Fatalf("err = %v, want the disk named", err)
	}
	if took := time.Since(started); took > 10*time.Second {
		t.Errorf("took %s to say so", took)
	}
}

func TestADownloadSaysWhyEveryReleaseWasRuledOut(t *testing.T) {
	_, pref, _ := pipeline(t, newFakeEngine(), frieren(ep2Hash, 2))
	prefs := score.DefaultPreferences()
	prefs.AvoidGroups = []string{"Best"}
	_, _, err := pref.fetch(context.Background(), 1, 2, 1, prefs, true)
	if err == nil || !strings.Contains(err.Error(), "none met your quality or audio preferences") {
		t.Errorf("err = %v, want the settings named", err)
	}
	if _, _, err = pref.fetch(context.Background(), 1, 4, 1, prefs, true); err == nil || err.Error() != "no release found for episode 4" {
		t.Errorf("err = %v, want nothing found", err)
	}
}

func TestAFailedSearchIsNotCountedAsChecked(t *testing.T) {
	st := watchedShow(t, time.Now().Add(-time.Hour))
	down := true
	idx := indexer.Multi{Sources: []indexer.Source{
		siteThat{name: "nyaa", fails: func(string) error {
			if down {
				return errors.New("HTTP 503")
			}
			return nil
		}},
		siteThat{name: "tokyotosho"},
	}}
	w := NewWatcher(st, NewFinder(st, idx, discard()), discard())
	if _, err := w.Poll(context.Background()); err != nil {
		t.Fatal(err)
	}
	if _, ok := w.CheckedAt(1, 5); ok {
		t.Error("an episode reads as checked although the main site failed")
	}
	down = false
	if _, err := w.Poll(context.Background()); err != nil {
		t.Fatal(err)
	}
	if _, ok := w.CheckedAt(1, 5); !ok {
		t.Error("a search that worked left no time")
	}
}

func TestCatchingUpTriesAgainSoonerAfterASiteFailed(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 6, time.Now().Add(time.Hour))
	ctx := context.Background()
	if err := st.SetAnimePref(ctx, 1, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordNotified(ctx, "old:3", 1, 3); err != nil {
		t.Fatal(err)
	}
	w := NewWatcher(st, NewFinder(st, downIndexer{}, discard()), discard())
	if _, err := w.Poll(ctx); err == nil {
		t.Fatal("no error though no site answered")
	}
	at, ok := w.waiting[[2]int{1, 4}]
	if left := recheckWanted - time.Since(at); !ok || left > recheckFailed || left < recheckFailed-time.Minute {
		t.Errorf("episode 4 waits %s (%v), want about %s", left, ok, recheckFailed)
	}
}
