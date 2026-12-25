package library

import (
	"fmt"
	"io"
	"math/rand/v2"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/mal"
	"yoru/internal/store"
)

type malSite struct {
	mu      sync.Mutex
	status  string
	watched int
	repeat  int
	again   bool
	updated time.Time
	counts  []string
	saves   int
	down    bool
}

func (m *malSite) row() string {
	return fmt.Sprintf(`{"status":%q,"score":0,"num_episodes_watched":%d,"is_rewatching":%v,"num_times_rewatched":%d,"updated_at":%q}`,
		m.status, m.watched, m.again, m.repeat, m.updated.UTC().Format(time.RFC3339))
}

func (m *malSite) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	m.mu.Lock()
	defer m.mu.Unlock()
	switch {
	case m.down:
		w.WriteHeader(http.StatusBadRequest)
	case r.Method == http.MethodPatch:
		r.ParseForm()
		m.saves++
		m.watched, _ = strconv.Atoi(r.PostForm.Get("num_watched_episodes"))
		m.status, m.again, m.updated = r.PostForm.Get("status"), r.PostForm.Get("is_rewatching") == "true", time.Now()
		if r.PostForm.Has("num_times_rewatched") {
			m.counts = append(m.counts, r.PostForm.Get("num_times_rewatched"))
			m.repeat, _ = strconv.Atoi(r.PostForm.Get("num_times_rewatched"))
		}
		io.WriteString(w, `{}`)
	case strings.Contains(r.URL.Path, "/animelist"):
		fmt.Fprintf(w, `{"data":[{"node":{"id":101,"title":"Show","num_episodes":24},"list_status":%s}],"paging":{}}`, m.row())
	default:
		fmt.Fprintf(w, `{"id":101,"num_episodes":24,"my_list_status":%s}`, m.row())
	}
}

func (m *malSite) edit(change func()) {
	m.mu.Lock()
	defer m.mu.Unlock()
	change()
	m.updated = time.Now()
}

type countRig struct {
	t   *testing.T
	al  *aniSite
	mal *malSite
	s   *Sync
	st  *store.Store
}

func rewatched(t *testing.T, onAniList, onMAL int) *countRig {
	t.Helper()
	old := ago(48 * time.Hour)
	al, s, st := newSite(t)
	al.set(1, siteEntry{Status: "COMPLETED", Progress: 24, Repeat: onAniList, Updated: old})
	addAnime(t, st, 1, 101, 24)
	there := &malSite{status: "completed", watched: 24, repeat: onMAL, updated: time.Unix(old, 0)}
	srv := httptest.NewServer(there)
	t.Cleanup(srv.Close)
	client := mal.New(discard(), mal.WithAPI(srv.URL), mal.WithOAuthBase(srv.URL), mal.WithCredentials("id", ""), mal.WithoutRateLimit())
	client.SetToken(mal.Token{Access: "acc", Expires: time.Now().Add(time.Hour)})
	s.WithMAL(NewMALSync(st, client, discard()))
	return &countRig{t: t, al: al, mal: there, s: s, st: st}
}

func (r *countRig) round() {
	r.t.Helper()
	ctx := r.t.Context()
	pull(r.t, r.s.mal)
	if _, err := r.s.mal.Run(ctx); err != nil {
		r.t.Fatal(err)
	}
	synced(r.t, r.s)
}

func (r *countRig) push() {
	r.t.Helper()
	if err := r.s.PushOne(r.t.Context(), 1); err != nil {
		r.t.Fatal(err)
	}
}

func (r *countRig) finish() {
	r.t.Helper()
	if err := r.st.SetListStatus(r.t.Context(), 1, store.StatusRepeating, -1); err != nil {
		r.t.Fatal(err)
	}
	if _, err := r.st.MarkWatched(r.t.Context(), 1, 24); err != nil {
		r.t.Fatal(err)
	}
}

func (r *countRig) undo() {
	r.t.Helper()
	if err := r.st.Unwatch(r.t.Context(), 1, 24); err != nil {
		r.t.Fatal(err)
	}
}

func (r *countRig) editAniList(change func(*siteEntry)) {
	e := r.al.at(1)
	change(&e)
	e.Updated = max(time.Now().Unix(), e.Updated+1)
	r.al.set(1, e)
}

func (r *countRig) want(step string, here, onAniList, onMAL int) {
	r.t.Helper()
	r.mal.mu.Lock()
	there := r.mal.repeat
	r.mal.mu.Unlock()
	if got := malRow(r.t, r.st, 1).Repeat; got != here || r.al.at(1).Repeat != onAniList || there != onMAL {
		r.t.Errorf("%s: Yoru %d, AniList %d, MyAnimeList %d; want %d, %d, %d", step, got, r.al.at(1).Repeat, there, here, onAniList, onMAL)
	}
}

func TestAnUndoneRewatchIsTakenBackOnBothSites(t *testing.T) {
	for _, before := range []int{0, 2} {
		for _, how := range []string{"one change", "timed sync"} {
			t.Run(fmt.Sprintf("%d before, %s", before, how), func(t *testing.T) {
				r := rewatched(t, before, before)
				r.round()
				send := r.push
				if how == "timed sync" {
					send = r.round
				}
				r.finish()
				send()
				r.want("finished", before+1, before+1, before+1)
				r.undo()
				send()
				r.want("undone", before, before, before)
				r.round()
				r.want("a round later", before, before, before)
				if _, err := r.st.MarkWatched(t.Context(), 1, 24); err != nil {
					t.Fatal(err)
				}
				send()
				r.want("finished again", before+1, before+1, before+1)
			})
		}
	}
}

func TestTheUndoButtonTakesTheRewatchBackToo(t *testing.T) {
	r := rewatched(t, 0, 0)
	r.round()
	ctx := t.Context()
	r.st.SetListStatus(ctx, 1, store.StatusRepeating, -1)
	r.st.MarkWatched(ctx, 1, 23)
	r.push()
	before, err := r.st.BeforeMark(ctx, 1, 24)
	if err != nil {
		t.Fatal(err)
	}
	r.st.MarkWatched(ctx, 1, 24)
	r.push()
	r.want("finished", 1, 1, 1)
	if err := r.st.UndoMark(ctx, 1, 24, before); err != nil {
		t.Fatal(err)
	}
	r.push()
	r.want("undone", 0, 0, 0)
}

func TestAnUndoOnlyTakesBackItsOwnRewatch(t *testing.T) {
	r := rewatched(t, 0, 0)
	r.round()
	ctx := t.Context()
	r.st.SetListStatus(ctx, 1, store.StatusRepeating, -1)
	r.st.MarkWatched(ctx, 1, 23)
	r.push()
	before, err := r.st.BeforeMark(ctx, 1, 24)
	if err != nil {
		t.Fatal(err)
	}
	r.st.MarkWatched(ctx, 1, 24)
	r.push()
	r.editAniList(func(e *siteEntry) { e.Repeat = 5 })
	synced(t, r.s)
	r.want("corrected on AniList", 5, 5, 1)
	if err := r.st.UndoMark(ctx, 1, 24, before); err != nil {
		t.Fatal(err)
	}
	r.push()
	if got := r.al.at(1).Repeat; got != 4 {
		t.Errorf("AniList holds %d, want only the undone rewatch gone", got)
	}
}

func TestACountHigherOnASiteIsNotLoweredByAnUndo(t *testing.T) {
	r := rewatched(t, 0, 0)
	r.round()
	r.editAniList(func(e *siteEntry) { e.Repeat = 7 })
	r.mal.edit(func() { r.mal.repeat = 9 })
	r.finish()
	r.push()
	r.want("raised there meanwhile", 9, 9, 9)

	r = rewatched(t, 5, 5)
	r.round()
	r.editAniList(func(e *siteEntry) { e.Repeat = 1 })
	synced(t, r.s)
	r.finish()
	r.push()
	r.want("one more here", 2, 2, 5)
	r.undo()
	r.push()
	r.round()
	r.want("undone here", 1, 1, 5)
}

func TestACountLoweredOnOneSiteStaysLowered(t *testing.T) {
	t.Run("MyAnimeList", func(t *testing.T) {
		r := rewatched(t, 5, 5)
		r.round()
		r.want("connected", 5, 5, 5)
		r.mal.edit(func() { r.mal.repeat = 1 })
		r.round()
		r.want("lowered there", 1, 5, 1)
		r.st.SetScore(t.Context(), 1, 80)
		r.push()
		r.round()
		r.want("rated after", 1, 5, 1)
		r.editAniList(func(e *siteEntry) { e.Score = 60 })
		r.round()
		r.round()
		r.want("edited on AniList after", 1, 5, 1)
	})
	t.Run("AniList", func(t *testing.T) {
		r := rewatched(t, 5, 5)
		r.round()
		r.editAniList(func(e *siteEntry) { e.Repeat = 1 })
		r.round()
		r.want("lowered there", 1, 1, 5)
		r.mal.edit(func() { r.mal.watched, r.mal.status = 20, "watching" })
		r.round()
		r.round()
		r.want("edited on MyAnimeList after", 1, 1, 5)
	})
	t.Run("both to 0", func(t *testing.T) {
		r := rewatched(t, 3, 3)
		r.round()
		r.editAniList(func(e *siteEntry) { e.Repeat = 0 })
		r.mal.edit(func() { r.mal.repeat = 0 })
		r.round()
		r.round()
		r.want("cleared", 0, 0, 0)
	})
	t.Run("while a rewatch ends here", func(t *testing.T) {
		r := rewatched(t, 5, 5)
		r.round()
		r.editAniList(func(e *siteEntry) { e.Repeat = 1 })
		r.mal.edit(func() { r.mal.repeat = 1 })
		r.finish()
		r.push()
		r.round()
		r.want("one more than the corrected count", 2, 2, 2)
	})
}

func TestAHigherCountAloneReachesMyAnimeList(t *testing.T) {
	r := rewatched(t, 2, 0)
	r.round()
	synced(t, r.s)
	r.round()
	r.want("connected", 2, 2, 2)
	saves := r.mal.saves
	r.editAniList(func(e *siteEntry) { e.Repeat = 4 })
	r.round()
	r.round()
	r.want("raised on AniList", 4, 4, 4)
	r.mal.edit(func() { r.mal.repeat = 6 })
	r.round()
	r.round()
	r.want("raised on MyAnimeList", 6, 6, 6)
	if r.mal.saves != saves+1 {
		t.Errorf("%d saves to MyAnimeList, want one", r.mal.saves-saves)
	}
	sent := r.al.sent()
	r.round()
	if r.al.sent() != sent || r.mal.saves != saves+1 {
		t.Error("a round with nothing new still sent something")
	}
}

func TestAFirstConnectNeverLowersACount(t *testing.T) {
	r := rewatched(t, 3, 4)
	ctx := t.Context()
	r.st.SetListStatus(ctx, 1, store.StatusRepeating, -1)
	r.st.MarkWatched(ctx, 1, 24)
	r.undo()
	r.round()
	r.round()
	r.want("connected after an undo", 4, 4, 4)
	for _, c := range r.mal.counts {
		if c != "4" {
			t.Errorf("sent %v to MyAnimeList", r.mal.counts)
		}
	}
}

func TestAnUndoWhileASiteIsAwayIsSentLater(t *testing.T) {
	r := rewatched(t, 0, 0)
	r.round()
	r.finish()
	r.push()
	r.mal.edit(func() { r.mal.down = true })
	r.undo()
	r.s.PushOne(t.Context(), 1)
	r.want("away", 0, 0, 1)
	r.mal.edit(func() { r.mal.down = false })
	r.round()
	r.want("back", 0, 0, 0)
}

func TestCountsFromBeforeThisVersionAreNotGuessed(t *testing.T) {
	for _, c := range []struct{ here, there int }{{5, 1}, {1, 5}} {
		r := rewatched(t, c.here, c.here)
		r.round()
		forgetCounts(t, r.st)
		r.mal.edit(func() { r.mal.repeat = c.there })
		saves, sent := r.mal.saves, r.al.sent()
		r.round()
		r.round()
		r.want("nothing else changed", c.here, c.here, c.there)
		if r.mal.saves != saves || r.al.sent() != sent {
			t.Errorf("%d and %d: something was sent only because of the update", c.here, c.there)
		}
	}
	r := rewatched(t, 1, 1)
	r.round()
	r.finish()
	r.push()
	forgetCounts(t, r.st)
	r.undo()
	r.push()
	r.round()
	r.want("an undo right after the update", 1, 1, 1)
}

func TestNoOrderOfChangesLowersACountThatWasNotUndone(t *testing.T) {
	for seed := range uint64(12) {
		dice := rand.New(rand.NewPCG(seed, 7))
		r := rewatched(t, dice.IntN(4), dice.IntN(4))
		var steps []string
		undone := map[string]bool{}
		counts := func() map[string]int {
			r.mal.mu.Lock()
			defer r.mal.mu.Unlock()
			return map[string]int{"AniList": r.al.at(1).Repeat, "MyAnimeList": r.mal.repeat}
		}
		watched := func(name string, send func()) {
			before := counts()
			send()
			steps = append(steps, name)
			for site, now := range counts() {
				if now < before[site] && (!undone[site] || now != before[site]-1) {
					t.Fatalf("seed %d, %v: %s went from %d to %d", seed, steps, site, before[site], now)
				}
				if now != before[site] {
					undone[site] = false
				}
			}
		}
		watched("round", r.round)
		for range 14 {
			switch dice.IntN(7) {
			case 0:
				steps = append(steps, "finish")
				r.finish()
				clear(undone)
			case 1:
				before := malRow(t, r.st, 1).Repeat
				r.undo()
				steps = append(steps, "undo")
				if malRow(t, r.st, 1).Repeat < before {
					undone["AniList"], undone["MyAnimeList"] = true, true
				}
			case 2:
				n := dice.IntN(6)
				steps = append(steps, fmt.Sprintf("AniList says %d", n))
				r.editAniList(func(e *siteEntry) { e.Repeat = n })
			case 3:
				n := dice.IntN(6)
				steps = append(steps, fmt.Sprintf("MyAnimeList says %d", n))
				r.mal.edit(func() { r.mal.repeat = n })
			case 4:
				r.st.SetScore(t.Context(), 1, 10*(1+dice.IntN(10)))
				watched("rate", r.push)
			case 5:
				watched("push", r.push)
			default:
				watched("round", r.round)
			}
		}
		for range 3 {
			watched("round", r.round)
		}
		sent, saves := r.al.sent(), r.mal.saves
		watched("round", r.round)
		if r.al.sent() != sent || r.mal.saves != saves {
			t.Errorf("seed %d, %v: still sending after three quiet rounds", seed, steps)
		}
	}
}

func forgetCounts(t *testing.T, st *store.Store) {
	t.Helper()
	for _, tracker := range []string{malTracker, store.AniListTracker} {
		e, seen, err := st.Pushed(t.Context(), tracker, 1)
		if err != nil || !seen {
			t.Fatalf("%s: %v %v", tracker, seen, err)
		}
		if err := st.MarkPushed(t.Context(), tracker, 1, e.Progress, e.Status, e.Score, -1); err != nil {
			t.Fatal(err)
		}
	}
}
