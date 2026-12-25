package server

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	"yoru/internal/config"
	"yoru/internal/jobs"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func TestOwnSubtitlesAreKeptReadAndForgotten(t *testing.T) {
	h := newHarness(t, config.Config{}.WithDataDir(t.TempDir()), nil)
	if code, _ := h.call(t, "GET", "/api/own-subtitle/5/2", ""); code != http.StatusNoContent {
		t.Fatalf("nothing kept: %d", code)
	}
	long := strings.Repeat("葬送", 150) + ".ass"
	big := strings.Repeat("x", 9<<20)
	if code, body := h.call(t, "PUT", "/api/own-subtitle/5/2", fmt.Sprintf(`{"name":%q,"ass":%q}`, long, big)); code != http.StatusNoContent {
		t.Fatalf("keeping a large file: %d %v", code, body)
	}
	_, kept := h.call(t, "GET", "/api/own-subtitle/5/2", "")
	name, _ := kept["name"].(string)
	if kept["ass"] != big || !strings.HasPrefix(long, name) || utf8.RuneCountInString(name) != 200 {
		t.Errorf("came back as %q (%d characters)", name, utf8.RuneCountInString(name))
	}
	if code, _ := h.call(t, "GET", "/api/own-subtitle/5/3", ""); code != http.StatusNoContent {
		t.Errorf("the next episode has it too: %d", code)
	}
	for _, bad := range []string{"5/0", "0/2", "x/2"} {
		if code, _ := h.call(t, "PUT", "/api/own-subtitle/"+bad, `{"name":"a","ass":"b"}`); code != http.StatusBadRequest {
			t.Errorf("%s: %d", bad, code)
		}
	}
	for range 2 {
		if code, _ := h.call(t, "DELETE", "/api/own-subtitle/5/2", ""); code != http.StatusNoContent {
			t.Errorf("forgetting: %d", code)
		}
	}
	if code, _ := h.call(t, "GET", "/api/own-subtitle/5/2", ""); code != http.StatusNoContent {
		t.Errorf("still there after forgetting: %d", code)
	}
}

func TestAFailedStartOfTheNextEpisodeIsTriedAgainSoon(t *testing.T) {
	s := newHarness(t, config.Config{}, nil).server
	at := func(err error) time.Duration {
		s.readying["1-1"] = time.Now()
		s.readyLater("1-1", err)
		return time.Until(s.readying["1-1"].Add(time.Hour)).Round(time.Second)
	}
	if wait := at(errors.New("connection reset")); wait != readyRetry {
		t.Errorf("after a dropped connection it waits %v, want %v", wait, readyRetry)
	}
	_, err := library.NewPlayback(nil, nil, nil, nil, t.TempDir(), quiet).ReadyNext(t.Context(), 1, 1)
	if wait := at(err); wait != time.Hour {
		t.Errorf("with nothing to prepare (%v) it waits %v, want an hour", err, wait)
	}
}

func TestFinishedShowsComeLastAmongTheAlerts(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := t.Context()
	var shows []store.Anime
	for id, status := range []string{"", "FINISHED", "RELEASING", "CANCELLED", "NOT_YET_RELEASED"} {
		if id == 0 {
			continue
		}
		shows = append(shows, store.Anime{ID: id, Romaji: string(rune('A' + id)), Synonyms: "[]", Genres: "[]", Status: &status})
	}
	if _, err := h.store.ImportList(ctx, shows, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for _, a := range shows {
		if err := h.store.SetNotify(ctx, a.ID, true); err != nil {
			t.Fatal(err)
		}
	}
	_, body := h.call(t, "GET", "/api/alerts", "")
	var order []float64
	for _, a := range body["shows"].([]any) {
		order = append(order, a.(map[string]any)["animeId"].(float64))
	}
	if !slices.Equal(order, []float64{2, 4, 1, 3}) {
		t.Errorf("order %v, want the two that can still alert first", order)
	}
}

func TestAStartClearsHalfMadeBackups(t *testing.T) {
	dir := t.TempDir()
	for _, name := range []string{".backup-1.db", ".backup-1.db-journal", ".restore-2.db", "yoru.db", "yoru.db.restore"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte("x"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	newHarness(t, config.Config{}.WithDataDir(dir), nil)
	if left := leftovers(t, dir); len(left) != 0 {
		t.Errorf("still there: %v", left)
	}
	for _, name := range []string{"yoru.db", "yoru.db.restore"} {
		if !fileExists(filepath.Join(dir, name)) {
			t.Errorf("%s was removed", name)
		}
	}
}

func TestSavingSitesSearchesShowsThatFoundNothing(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.deriveFailed = map[int]time.Time{7: time.Now()}
	if res, body := sendJSON(t, h, "PUT", "/api/sites", map[string]any{"sites": []any{}}); res.StatusCode != http.StatusOK {
		t.Fatalf("%d %v", res.StatusCode, body)
	}
	if len(h.server.deriveFailed) != 0 {
		t.Error("a show opened before the site was added still waits ten minutes")
	}
}

func TestALowerBudgetIsAppliedSoon(t *testing.T) {
	was := budgetSettle
	budgetSettle = time.Millisecond
	t.Cleanup(func() { budgetSettle = was })
	h := newHarness(t, config.Config{}, nil)
	swept := make(chan struct{}, 4)
	h.server.jobs = jobs.New(quiet)
	h.server.jobs.Add(jobs.Job{Name: "cache-sweep", Every: time.Hour, Run: func(context.Context) error {
		swept <- struct{}{}
		return nil
	}})
	h.server.jobs.Start(t.Context())
	if code, body := h.call(t, "POST", "/api/prefs", `{"key":"cache.budget_bytes","value":"5368709120"}`); code != http.StatusOK {
		t.Fatalf("%d %v", code, body)
	}
	select {
	case <-swept:
	case <-time.After(5 * time.Second):
		t.Error("the new budget waits for the next regular clean-up")
	}
}

func TestALimitThatNeverReachedTheEngineIsSaid(t *testing.T) {
	eng := &limitsEngine{}
	h := newHarness(t, config.Config{}, nil, func(d *Deps) {
		d.Engine = torrent.NewClient("http://127.0.0.1:1").WithEngine(eng)
	})
	h.db.R.Close()
	code, body := h.call(t, "POST", "/api/prefs", `{"key":"downloads.limit_bytes","value":"1048576"}`)
	if why, _ := body["error"].(string); code != http.StatusInternalServerError || !strings.HasPrefix(why, "Saved, but") {
		t.Errorf("a limit the engine never got answered %d %v", code, body)
	}
}

func TestTheAlertButtonDoesNotWaitForASlowAniList(t *testing.T) {
	was := hydrateWait
	hydrateWait = 50 * time.Millisecond
	t.Cleanup(func() { hydrateWait = was })
	release := make(chan struct{})
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) { <-release })
	t.Cleanup(func() { close(release) })
	done := make(chan map[string]any, 1)
	go func() {
		_, body := h.call(t, "POST", "/api/anime/9/notify", `{"on":true}`)
		done <- body
	}()
	select {
	case body := <-done:
		if body["on"] != true {
			t.Errorf("answered %v", body)
		}
	case <-time.After(5 * time.Second):
		t.Error("the button waits for AniList")
	}
}

func TestASecondWantedEpisodeNamesTheOneItReplaces(t *testing.T) {
	h := watchHarness(t)
	want := func(episode int) map[string]any {
		t.Helper()
		code, body := h.call(t, "POST", "/api/anime/1/want", fmt.Sprintf(`{"episode":%d}`, episode))
		if code != http.StatusOK {
			t.Fatalf("%d %v", code, body)
		}
		return body
	}
	if body := want(6); body["wanted"] != float64(6) || body["instead"] != nil {
		t.Errorf("the first: %v", body)
	}
	if body := want(6); body["instead"] != nil {
		t.Errorf("the same again: %v", body)
	}
	if body := want(7); body["wanted"] != float64(7) || body["instead"] != float64(6) {
		t.Errorf("the second: %v, want it to name episode 6", body)
	}
}

func TestALongListOfLeftoversCanBeDeleted(t *testing.T) {
	h, _ := downloadsHarness(t)
	names := make([]string, 0, 1200)
	for i := range 1200 {
		names = append(names, fmt.Sprintf("[Group] A Show With A Rather Long Name - %04d (1080p) [ABCDEF01].mkv", i))
	}
	if res, body := sendJSON(t, h, "POST", "/api/cache/orphans", map[string]any{"names": names}); body["error"] == "invalid request body" {
		t.Errorf("%d %v", res.StatusCode, body)
	}
}

func TestABrokenMagnetIsExplainedInWords(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.finder = library.NewFinder(h.store, h.indexer, quiet)
	code, body := h.call(t, "POST", "/api/episode/sources?id=-1&episode=1&magnet=magnet%3A%3Fxt%3Durn%3Abtih%3A0123", "")
	why, _ := body["error"].(string)
	if code != http.StatusBadRequest || !strings.HasPrefix(why, "Yoru can't read that magnet link.") || strings.Contains(why, "infohash") {
		t.Errorf("%d %v", code, body)
	}
}

func TestAFolderFromAnotherSystemCanStayWhileOthersChange(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.scanner = library.NewScanner(h.store, quiet)
	foreign := `/home/me/Anime`
	if runtime.GOOS != "windows" {
		foreign = `D:\Anime`
	}
	if err := h.store.SetSetting(t.Context(), "library.paths", fmt.Sprintf(`[%q]`, foreign)); err != nil {
		t.Fatal(err)
	}
	here := t.TempDir()
	res, body := sendJSON(t, h, "POST", "/api/local/paths", map[string]any{"paths": []string{filepath.Clean(foreign), here}})
	if paths, _ := body["paths"].([]any); res.StatusCode != http.StatusOK || len(paths) != 2 {
		t.Errorf("adding a folder beside one from the old PC: %d %v", res.StatusCode, body)
	}
}

func TestAnUnpluggedLinkedFolderKeepsItsFiles(t *testing.T) {
	h, id, _, dir := localHarness(t)
	link := filepath.Join(t.TempDir(), "Anime")
	if err := os.Symlink(dir, link); err != nil {
		t.Skip(err)
	}
	if err := h.store.SetSetting(t.Context(), "library.paths", fmt.Sprintf(`[%q]`, link)); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(dir, dir+"-away"); err != nil {
		t.Fatal(err)
	}
	h.server.scanning.Store(true)
	if res, body := sendJSON(t, h, "POST", "/api/local/paths", map[string]any{"paths": []string{link, t.TempDir()}}); res.StatusCode != http.StatusOK {
		t.Fatalf("%d %v", res.StatusCode, body)
	}
	if f, err := h.store.LocalFile(t.Context(), id); err != nil || f.Missing {
		t.Errorf("a file on the unplugged drive counts as gone: %+v %v", f, err)
	}
}

func TestARemovedFolderGoesWhileALinkedOneIsUnplugged(t *testing.T) {
	h, id, _, dir := localHarness(t)
	away := filepath.Join(t.TempDir(), "drive")
	link := filepath.Join(t.TempDir(), "Anime")
	if err := os.Symlink(away, link); err != nil {
		t.Skip(err)
	}
	if _, err := h.store.SaveLocalFiles(t.Context(), 1, []store.LocalFile{{Path: filepath.Join(away, "Other - 01.mkv"), Size: 20}}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetSetting(t.Context(), "library.paths", fmt.Sprintf(`[%q,%q]`, dir, link)); err != nil {
		t.Fatal(err)
	}
	h.server.scanning.Store(true)
	if res, body := sendJSON(t, h, "POST", "/api/local/paths", map[string]any{"paths": []string{link}}); res.StatusCode != http.StatusOK {
		t.Fatalf("%d %v", res.StatusCode, body)
	}
	if f, err := h.store.LocalFile(t.Context(), id); err == nil && !f.Missing {
		t.Errorf("a file of the removed folder is still listed: %+v", f)
	}
	if !h.store.HoldsLocal(t.Context(), away) {
		t.Error("the unplugged folder's file went too")
	}
}
