package library

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

type siteEntry struct {
	Status   string
	Progress int
	Score    int
	Repeat   int
	Updated  int64
}

type aniSite struct {
	mu      sync.Mutex
	entries map[int]siteEntry
	saves   []map[string]any
}

func siteJSON(id int, e siteEntry) string {
	return fmt.Sprintf(`{"id":%d,"mediaId":%d,"status":%q,"progress":%d,"score":%d,"repeat":%d,"updatedAt":%d,`+
		`"media":{"id":%d,"idMal":%d,"title":{"romaji":"Show"},"episodes":24}}`, id+5000, id, e.Status, e.Progress, e.Score, e.Repeat, e.Updated, id, id+100)
}

func (a *aniSite) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	var req struct {
		Query     string         `json:"query"`
		Variables map[string]any `json:"variables"`
	}
	json.NewDecoder(r.Body).Decode(&req)
	number := func(key string) int {
		v, _ := req.Variables[key].(float64)
		return int(v)
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	switch {
	case strings.Contains(req.Query, "DeleteMediaListEntry"):
		delete(a.entries, number("id")-5000)
		io.WriteString(w, `{"data":{"DeleteMediaListEntry":{"deleted":true}}}`)
	case strings.Contains(req.Query, "SaveMediaListEntry"):
		a.saves = append(a.saves, req.Variables)
		id := number("mediaId")
		e := a.entries[id]
		e.Progress, e.Updated = number("progress"), max(time.Now().Unix(), e.Updated+1)
		if s, ok := req.Variables["status"].(string); ok {
			e.Status = s
		}
		if _, ok := req.Variables["scoreRaw"]; ok {
			e.Score = number("scoreRaw")
		}
		if _, ok := req.Variables["repeat"]; ok {
			e.Repeat = number("repeat")
		}
		a.entries[id] = e
		fmt.Fprintf(w, `{"data":{"SaveMediaListEntry":%s}}`, siteJSON(id, e))
	case strings.Contains(req.Query, "query Held("):
		e, ok := a.entries[number("id")]
		if !ok {
			io.WriteString(w, `{"data":{"Media":{"mediaListEntry":null}}}`)
			return
		}
		fmt.Fprintf(w, `{"data":{"Media":{"mediaListEntry":%s}}}`, siteJSON(number("id"), e))
	case strings.Contains(req.Query, "MediaListCollection"):
		var all []string
		for id, e := range a.entries {
			all = append(all, siteJSON(id, e))
		}
		fmt.Fprintf(w, `{"data":{"MediaListCollection":{"lists":[{"name":"All","entries":[%s]}]}}}`, strings.Join(all, ","))
	default:
		io.WriteString(w, `{"data":{}}`)
	}
}

func (a *aniSite) set(id int, e siteEntry) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.entries[id] = e
}

func (a *aniSite) at(id int) siteEntry {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.entries[id]
}

func (a *aniSite) sent() int {
	a.mu.Lock()
	defer a.mu.Unlock()
	return len(a.saves)
}

func newSite(t *testing.T) (*aniSite, *Sync, *store.Store) {
	t.Helper()
	site := &aniSite{entries: map[int]siteEntry{}}
	srv := httptest.NewServer(site)
	t.Cleanup(srv.Close)
	st := openStore(t)
	st.SetSetting(t.Context(), "anilist.user_id", "1")
	episodes := 24
	if _, err := st.ImportList(t.Context(), []store.Anime{{ID: 1, Romaji: "Show", Episodes: &episodes}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	al := anilist.New(discard(), anilist.WithEndpoint(srv.URL), anilist.WithoutRateLimit())
	al.SetToken("tok")
	return site, NewSync(st, al, discard()).WithImporter(NewImporter(st, al, discard())), st
}

func ago(d time.Duration) int64 { return time.Now().Add(-d).Unix() }

func synced(t *testing.T, s *Sync) {
	t.Helper()
	if _, err := s.Run(t.Context()); err != nil {
		t.Fatal(err)
	}
}

func wantBoth(t *testing.T, site *aniSite, st *store.Store, status string, progress, score int) {
	t.Helper()
	there := site.at(1)
	here := malRow(t, st, 1)
	if there.Status != status || there.Progress != progress || there.Score != score {
		t.Errorf("AniList holds %+v, want %s %d scored %d", there, status, progress, score)
	}
	if here.Status != status || here.Progress != progress || here.Score != score || here.Dirty {
		t.Errorf("Yoru holds %+v, want %s %d scored %d and nothing left to send", here, status, progress, score)
	}
}

func TestFirstConnectNeverLowersAniList(t *testing.T) {
	old := ago(300 * 24 * time.Hour)
	finished := siteEntry{Status: "COMPLETED", Progress: 24, Score: 80, Updated: old}
	watch := func(n int) func(context.Context, *store.Store) {
		return func(ctx context.Context, st *store.Store) { st.MarkWatched(ctx, 1, n) }
	}
	cases := []struct {
		name            string
		site            siteEntry
		here            func(context.Context, *store.Store)
		status          string
		progress, score int
		sent            int
	}{
		{"finished there, episode 1 here", finished, watch(1), "COMPLETED", 24, 80, 0},
		{"finished there, only rated here", finished,
			func(ctx context.Context, st *store.Store) { st.SetScore(ctx, 1, 60) }, "COMPLETED", 24, 60, 1},
		{"further there", siteEntry{Status: "CURRENT", Progress: 9, Updated: old}, watch(3), "CURRENT", 9, 0, 0},
		{"further here", siteEntry{Status: "CURRENT", Progress: 2, Score: 70, Updated: old}, watch(5), "CURRENT", 5, 70, 1},
		{"further here, edited there since", siteEntry{Status: "CURRENT", Progress: 2, Updated: time.Now().Add(time.Hour).Unix()}, watch(5), "CURRENT", 5, 0, 1},
		{"a rewatch started here", finished,
			func(ctx context.Context, st *store.Store) { st.SetListStatus(ctx, 1, "REPEATING", -1) }, "REPEATING", 0, 80, 1},
		{"a rewatch going there", siteEntry{Status: "REPEATING", Progress: 4, Updated: old}, watch(2), "REPEATING", 4, 0, 0},
	}
	for _, c := range cases {
		for _, how := range []string{"timed sync", "one change"} {
			t.Run(c.name+", "+how, func(t *testing.T) {
				site, s, st := newSite(t)
				site.set(1, c.site)
				c.here(t.Context(), st)
				if how == "timed sync" {
					synced(t, s)
				} else if err := s.PushOne(t.Context(), 1); err != nil {
					t.Fatal(err)
				}
				wantBoth(t, site, st, c.status, c.progress, c.score)
				if got := site.sent(); got != c.sent {
					t.Errorf("sent %d saves, want %d", got, c.sent)
				}
			})
		}
	}
}

func TestAFirstConnectWithCheckingOffStillReadsFirst(t *testing.T) {
	site, s, st := newSite(t)
	s.WithPulls(func(context.Context) bool { return false })
	site.set(1, siteEntry{Status: "COMPLETED", Progress: 24, Updated: ago(time.Hour)})
	site.set(2, siteEntry{Status: "CURRENT", Progress: 2, Updated: ago(time.Hour)})
	st.MarkWatched(t.Context(), 1, 1)
	synced(t, s)
	wantBoth(t, site, st, "COMPLETED", 24, 0)
	if e := malRow(t, st, 2); e.AnimeID != 0 {
		t.Error("a show was brought in though checking the list is off")
	}
}

func TestAnImportedFileNeverLowersAniList(t *testing.T) {
	site, s, st := newSite(t)
	site.set(1, siteEntry{Status: "CURRENT", Progress: 9, Score: 90, Updated: ago(24 * time.Hour)})
	if _, err := st.ImportEntries(t.Context(), []store.ExportEntry{{AnimeID: 1, Status: "CURRENT", Progress: 3, Score: 50}}); err != nil {
		t.Fatal(err)
	}
	synced(t, s)
	wantBoth(t, site, st, "CURRENT", 9, 90)
	if site.sent() != 0 {
		t.Errorf("sent %d saves from an old file", site.sent())
	}
}

func TestEpisodesMarkedElsewhereSurviveAChangeHere(t *testing.T) {
	start := func(t *testing.T, e siteEntry) (*aniSite, *Sync, *store.Store) {
		site, s, st := newSite(t)
		e.Updated = ago(2 * time.Hour)
		site.set(1, e)
		synced(t, s)
		return site, s, st
	}
	watching := siteEntry{Status: "CURRENT", Progress: 4, Score: 70}
	ctx := t.Context()

	t.Run("a score", func(t *testing.T) {
		site, s, st := start(t, watching)
		site.set(1, siteEntry{Status: "CURRENT", Progress: 6, Score: 70, Updated: ago(time.Hour)})
		st.SetScore(ctx, 1, 90)
		if err := s.PushOne(ctx, 1); err != nil {
			t.Fatal(err)
		}
		wantBoth(t, site, st, "CURRENT", 6, 90)
	})
	t.Run("an episode", func(t *testing.T) {
		site, s, st := start(t, watching)
		site.set(1, siteEntry{Status: "COMPLETED", Progress: 24, Score: 70, Updated: ago(time.Hour)})
		if err := s.Watched(ctx, 1, 5); err != nil {
			t.Fatal(err)
		}
		s.sending.Wait()
		wantBoth(t, site, st, "COMPLETED", 24, 70)
	})
	t.Run("a rewatch begun there", func(t *testing.T) {
		site, s, st := start(t, siteEntry{Status: "COMPLETED", Progress: 24})
		site.set(1, siteEntry{Status: "REPEATING", Progress: 2, Updated: ago(time.Hour)})
		st.SetScore(ctx, 1, 90)
		if err := s.PushOne(ctx, 1); err != nil {
			t.Fatal(err)
		}
		wantBoth(t, site, st, "REPEATING", 2, 90)
	})
	t.Run("a rewatch finished there", func(t *testing.T) {
		site, s, st := start(t, siteEntry{Status: "REPEATING", Progress: 5})
		site.set(1, siteEntry{Status: "COMPLETED", Progress: 24, Repeat: 1, Updated: ago(time.Hour)})
		if err := s.Watched(ctx, 1, 6); err != nil {
			t.Fatal(err)
		}
		s.sending.Wait()
		wantBoth(t, site, st, "COMPLETED", 24, 0)
	})
}

func TestLoweringOnPurposeStillReachesAniList(t *testing.T) {
	ctx := t.Context()
	site, s, st := newSite(t)
	site.set(1, siteEntry{Status: "COMPLETED", Progress: 24, Score: 80, Updated: ago(time.Hour)})
	synced(t, s)

	st.Unwatch(ctx, 1, 20)
	if err := s.PushOne(ctx, 1); err != nil {
		t.Fatal(err)
	}
	wantBoth(t, site, st, "CURRENT", 19, 80)

	st.SetListStatus(ctx, 1, "REPEATING", -1)
	if err := s.PushOne(ctx, 1); err != nil {
		t.Fatal(err)
	}
	wantBoth(t, site, st, "REPEATING", 0, 80)

	st.SetScore(ctx, 1, 0)
	synced(t, s)
	wantBoth(t, site, st, "REPEATING", 0, 0)
}

func TestAChangeMadeDuringAMergeIsNotLostOrLowered(t *testing.T) {
	ctx := t.Context()
	site, s, st := newSite(t)
	site.set(1, siteEntry{Status: "CURRENT", Progress: 9, Updated: ago(time.Hour)})
	st.MarkWatched(ctx, 1, 3)
	st.SetScore(ctx, 1, 60)
	d := malRow(t, st, 1)
	st.MarkWatched(ctx, 1, 4)
	there, err := s.al.Held(ctx, 1)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.push(ctx, d, there); err != nil {
		t.Fatal(err)
	}
	if err := s.PushOne(ctx, 1); err != nil {
		t.Fatal(err)
	}
	wantBoth(t, site, st, "CURRENT", 9, 60)
}

func TestARemovedShowIsNotBroughtBackByAListReadBefore(t *testing.T) {
	ctx := t.Context()
	site, s, st := newSite(t)
	site.set(1, siteEntry{Status: "CURRENT", Progress: 4, Updated: ago(time.Hour)})
	synced(t, s)
	asked := time.Now()
	entries, err := s.al.List(ctx, 1)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.Remove(ctx, 1); err != nil {
		t.Fatal(err)
	}
	if _, err := s.importer.take(ctx, entries, store.ImportMerge, asked); err != nil {
		t.Fatal(err)
	}
	if onList(t, st) {
		t.Fatal("the show is back on the list")
	}
}

func TestARefusedLoginIsNotedAtOnce(t *testing.T) {
	up := &aniServer{list: emptyList}
	up.refuse = func(string, map[string]any) int { return http.StatusUnauthorized }
	s, st := newAniSync(t, up)
	ctx := t.Context()
	st.ImportList(ctx, []store.Anime{{ID: 100, Romaji: "Frieren"}}, nil, store.ImportMerge)
	s.Watched(ctx, 100, 3)
	s.sending.Wait()
	if v, _ := st.Setting(ctx, AuthErrorSetting); v == "" {
		t.Fatal("nothing says that AniList refused the login")
	}
}

func TestFirstMALConnectNeverLowersIt(t *testing.T) {
	ctx := t.Context()
	old := time.Now().Add(-300 * 24 * time.Hour)
	cases := []struct {
		name     string
		here     func(*store.Store)
		status   string
		progress int
		pushes   int
	}{
		{"episode 1 here", func(st *store.Store) { st.MarkWatched(ctx, 1, 1) }, "COMPLETED", 24, 0},
		{"only rated here", func(st *store.Store) { st.SetScore(ctx, 1, 60) }, "COMPLETED", 24, 0},
		{"a rewatch started here", func(st *store.Store) {
			st.SetListStatus(ctx, 1, "REPEATING", -1)
			st.MarkWatched(ctx, 1, 1)
		}, "REPEATING", 1, 1},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			up := &malServer{list: malList(malEntry(101, 24, 6, "completed", old))}
			s, st := newMALSync(t, up)
			st.ForgetPushed(ctx, malTracker)
			addAnime(t, st, 1, 101, 24)
			c.here(st)
			pull(t, s)
			if _, err := s.Run(ctx); err != nil {
				t.Fatal(err)
			}
			if e := malRow(t, st, 1); e.Status != c.status || e.Progress != c.progress {
				t.Errorf("Yoru holds %+v, want %s %d", e, c.status, c.progress)
			}
			if p := up.pushed(); len(p) != c.pushes {
				t.Errorf("sent %v, want %d changes", p, c.pushes)
			}
		})
	}
}

func TestMALEpisodesMarkedElsewhereSurviveAChangeHere(t *testing.T) {
	ctx := t.Context()
	up := &malServer{list: malList(malEntry(101, 4, 7, "watching", time.Now().Add(-time.Hour)))}
	s, st := newMALSync(t, up)
	addAnime(t, st, 1, 101, 24)
	pull(t, s)
	up.mu.Lock()
	up.held = `{"id":101,"num_episodes":24,"my_list_status":{"status":"watching","score":7,"num_episodes_watched":6,"updated_at":"` +
		time.Now().UTC().Format(time.RFC3339) + `"}}`
	up.mu.Unlock()
	st.SetScore(ctx, 1, 90)
	if err := s.PushOne(ctx, 1); err != nil {
		t.Fatal(err)
	}
	p := up.pushed()
	if len(p) != 1 || p[0].Get("num_watched_episodes") != "6" || p[0].Get("score") != "9" {
		t.Fatalf("sent %v, want MyAnimeList's 6 with the new score", p)
	}
	if e := malRow(t, st, 1); e.Progress != 6 || e.Score != 90 {
		t.Fatalf("Yoru holds %+v", e)
	}
}
