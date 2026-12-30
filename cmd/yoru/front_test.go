package main

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"
	"sync"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/push"
	"yoru/internal/store"
)

type fakeApp struct {
	here bool
	err  error
	did  []string
}

func (f *fakeApp) Here() bool { return f.here }

func (f *fakeApp) Open(_ context.Context, args ...string) error {
	f.did = append(f.did, "open")
	return f.err
}

func (f *fakeApp) Play(_ context.Context, animeID, episode int) error {
	f.did = append(f.did, fmt.Sprintf("play %d %d", animeID, episode))
	return f.err
}

func (f *fakeApp) Quit(forUpdate bool) (string, error) {
	f.did = append(f.did, fmt.Sprintf("quit %v", forUpdate))
	return "closed", f.err
}

func faceOf(app *fakeApp) *front {
	return &front{app: app, log: quiet(),
		showBrowser: func(context.Context) { app.did = append(app.did, "browser show") },
		openBrowser: func(context.Context) { app.did = append(app.did, "browser open") }}
}

func TestTheAppOpensInsteadOfTheBrowserWindow(t *testing.T) {
	for name, c := range map[string]struct {
		here bool
		err  error
		want []string
	}{
		"no app":              {want: []string{"browser show", "browser open", "browser show"}},
		"the app":             {here: true, want: []string{"open", "open", "play 21 3", "quit false"}},
		"the app won't start": {true, errors.New("damaged"), []string{"open", "browser show", "open", "browser open", "play 21 3", "browser show", "quit false"}},
	} {
		app := &fakeApp{here: c.here, err: c.err}
		f := faceOf(app)
		f.show(t.Context())
		f.open(t.Context())
		f.play(t.Context(), upNext{anime: 21, episode: 3})
		f.close(false)
		if !slices.Equal(app.did, c.want) {
			t.Errorf("%s: %q, want %q", name, app.did, c.want)
		}
	}
}

func TestTheAppIsClosedOnceAndNotOpenedAgain(t *testing.T) {
	app := &fakeApp{here: true}
	f := faceOf(app)
	f.close(true)
	f.close(false)
	f.show(t.Context())
	if !slices.Equal(app.did, []string{"quit true"}) {
		t.Errorf("an update that closes the app: %q", app.did)
	}
	app = &fakeApp{here: true}
	f = faceOf(app)
	f.stay()
	f.close(false)
	if len(app.did) != 0 {
		t.Errorf("Yoru starting itself again took the app down: %q", app.did)
	}
}

func TestTheTrayNamesTheNextEpisode(t *testing.T) {
	st, ctx := openStore(t), t.Context()
	if _, ok := nextUp(ctx, st); ok {
		t.Fatal("something to play in an empty Yoru")
	}
	for want, n := range map[string]upNext{
		"Play Frieren Ep 13": {title: "Frieren", episode: 13},
		"Play Your Name":     {title: "Your Name", episode: 1, film: true},
		"Play " + strings.Repeat("長", 39) + "… Ep 2": {title: strings.Repeat("長", 90), episode: 2},
	} {
		if got := n.label(); got != want {
			t.Errorf("%q, want %q", got, want)
		}
	}
	twelve, one, film, watching := 12, 1, "MOVIE", "CURRENT"
	if _, err := st.ImportList(ctx, []store.Anime{
		{ID: 7, Romaji: "Queued", Episodes: &twelve},
		{ID: 8, Romaji: "Film", Episodes: &one, Format: &film},
	}, []store.Entry{{ID: 1, AnimeID: 7, Status: &watching, Progress: 4}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for _, add := range [][2]int{{8, 1}, {7, 5}} {
		if _, err := st.AddUpNext(ctx, add[0], add[1]); err != nil {
			t.Fatal(err)
		}
	}
	if next, ok := nextUp(ctx, st); !ok || next.label() != "Play Film" || next.anime != 8 {
		t.Errorf("first in line: %+v, %v", next, ok)
	}
	for _, id := range []int{8, 7} {
		if err := st.RemoveUpNext(ctx, id, 0); err != nil {
			t.Fatal(err)
		}
	}
	if next, ok := nextUp(ctx, st); !ok || next.label() != "Play Queued Ep 5" || next.anime != 7 {
		t.Errorf("carrying on: %+v, %v", next, ok)
	}
	var set []bool
	for _, paused := range []bool{false, true} {
		pauseItem(paused, func(to bool) { set = append(set, to) }).Do()
	}
	if !slices.Equal(set, []bool{true, false}) {
		t.Errorf("the switch set %v", set)
	}
}

type sentAlerts struct {
	mu    sync.Mutex
	phone []string
	pc    []string
	app   [][]int64
}

func bellOf(here bool, answer error, takes time.Duration) (*alerts, *sentAlerts) {
	sent := &sentAlerts{}
	return &alerts{
		here: func() bool { return here },
		show: func(_ context.Context, ids []int64) error {
			time.Sleep(takes)
			sent.mu.Lock()
			defer sent.mu.Unlock()
			sent.app = append(sent.app, ids)
			return answer
		},
		send: func(_ context.Context, a push.Alert, wanted func(store.PushSubscription) bool) {
			sent.mu.Lock()
			defer sent.mu.Unlock()
			if wanted(store.PushSubscription{Paired: true}) {
				sent.phone = append(sent.phone, a.Tag)
			}
			if wanted(store.PushSubscription{}) {
				sent.pc = append(sent.pc, a.Tag)
			}
		},
		log: quiet(),
	}, sent
}

func TestAnAlertIsShownOncePerDevice(t *testing.T) {
	for name, c := range map[string]struct {
		here     bool
		answer   error
		pc       int
		appCalls [][]int64
	}{
		"no app: browsers and phones as before":    {pc: 3},
		"the app shows them, the browser does not": {here: true, appCalls: [][]int64{{41, 42, 43}}},
		"alerts are off in the app":                {true, errors.New("off"), 3, [][]int64{{41, 42, 43}}},
	} {
		synctest.Test(t, func(t *testing.T) {
			bell, sent := bellOf(c.here, c.answer, time.Second)
			var all sync.WaitGroup
			for _, id := range []int64{43, 41, 42} {
				all.Go(func() { bell.tell(t.Context(), id, push.Alert{Tag: fmt.Sprint(id)}) })
			}
			all.Wait()
			if len(sent.phone) != 3 || len(sent.pc) != c.pc || fmt.Sprint(sent.app) != fmt.Sprint(c.appCalls) {
				t.Errorf("%s: phone %v, browser here %v, app %v", name, sent.phone, sent.pc, sent.app)
			}
		})
	}
}

func TestAlertsThatComeWhileOthersShowWaitForThem(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		bell, sent := bellOf(true, nil, 10*time.Second)
		var all sync.WaitGroup
		for id := range int64(4) {
			all.Go(func() { bell.tell(t.Context(), id+1, push.Alert{}) })
			time.Sleep(3100 * time.Millisecond)
		}
		all.Wait()
		if got := fmt.Sprint(sent.app); got != "[[1] [2 3 4]]" {
			t.Errorf("shown as %s", got)
		}
	})
}
