package server

import (
	"context"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/library"
	"yoru/internal/store"
)

func TestTheAppWatchesAVideoWithTwoEpisodes(t *testing.T) {
	h, eng := watchHarnessWith(t)
	h.server.syncer = library.NewSync(h.store, anilist.New(quiet), quiet)
	ctx := t.Context()
	for n := 1; n <= 5; n++ {
		if _, err := h.db.W.Exec(`INSERT INTO episode (anime_id, ep_key, number, runtime) VALUES (1, ?1, ?1, 25)`, n); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := h.db.W.Exec(`DELETE FROM torrent_file WHERE info_hash = 'held'`); err != nil {
		t.Fatal(err)
	}
	if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: "held", EngineID: 1, Name: "held",
		AnimeID: 1, EpKey: "2", FilePath: "Show - 02-03.mkv", TotalSize: 16}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetListStatus(ctx, 1, "CURRENT", -1); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.MarkWatched(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	open := func(episode int, media string) map[string]any {
		t.Helper()
		code, out := h.call(t, "POST", "/api/watch/open",
			fmt.Sprintf(`{"animeId":1,"episode":%d,"source":%q%s}`, episode, eng.url, media))
		if code != http.StatusOK {
			t.Fatalf("open %d: %d %v", episode, code, out)
		}
		return out
	}
	states := func(want string) {
		t.Helper()
		_, out := h.call(t, "GET", "/api/episodes/states?of=1:2,1:3,1:4", "")
		if got := fmt.Sprint(out["states"]); got != want {
			t.Fatalf("states %s, want %s", got, want)
		}
	}

	second := open(3, `,"media":{"duration":3000}`)
	id := second["id"].(string)
	if fmt.Sprint(second["episodes"]) != "[2 3]" || second["complete"] != false || !h.pinned(t, "held") {
		t.Fatalf("the second episode opened as %v", second)
	}
	if hash, file, ok := h.server.DownloadBehind(ctx, id); !ok || hash != "held" || file != 0 {
		t.Errorf("behind the second episode: %s %d %v", hash, file, ok)
	}
	if code, out := h.call(t, "GET", "/api/stream/"+id+"/loaded", ""); code != http.StatusOK || fmt.Sprint(out["ranges"]) != "[[0 1500]]" {
		t.Errorf("loaded %d %v", code, out)
	}
	states("map[1:2:coming 1:3:coming 1:4:none]")
	h.call(t, "DELETE", "/api/stream/"+id, "")
	if h.pinned(t, "held") {
		t.Error("the file stays pinned after the second episode closed")
	}
	if out := open(3, `,"media":{"duration":1500}`); out["episodes"] != nil {
		t.Errorf("a video of one episode's length holds %v", out["episodes"])
	}

	file := filepath.Join(h.server.cfg.CacheDir, "held", "Show - 02-03.mkv")
	os.MkdirAll(filepath.Dir(file), 0o755)
	if err := os.WriteFile(file, []byte(episodeBytes), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetCacheBytes(ctx, "held", 0, 16, true); err != nil {
		t.Fatal(err)
	}
	for _, n := range []int{2, 3} {
		if out := open(n, ""); out["path"] != file || out["complete"] != true || fmt.Sprint(out["episodes"]) != "[2 3]" {
			t.Errorf("episode %d on disk opened as %v", n, out)
		}
	}
	states("map[1:2:pc 1:3:pc 1:4:none]")
	if _, out := h.call(t, "GET", "/api/library/all", ""); out["items"].([]any)[0].(map[string]any)["onPc"] != 2.0 {
		t.Errorf("library %v, want 2 episodes on this PC", out)
	}

	many := func(body map[string]any) map[string]any {
		t.Helper()
		res, out := h.postJSON(t, "/api/library/many", body)
		if res.StatusCode != http.StatusOK || out["changed"] != 1.0 {
			t.Fatalf("many %v: %d %v", body, res.StatusCode, out)
		}
		return out
	}
	queued := func() (out []int) {
		items, err := h.store.UpNext(ctx)
		if err != nil {
			t.Fatal(err)
		}
		for _, it := range items {
			out = append(out, it.Episode)
		}
		return out
	}
	undo := many(map[string]any{"animeIds": []int{1}, "action": "upNext"})["undo"]
	if got := fmt.Sprint(queued()); got != "[2]" {
		t.Fatalf("up next %s, want the shared video", got)
	}
	many(map[string]any{"undo": undo})
	for _, n := range []int{3, 4} {
		if _, err := h.store.AddUpNext(ctx, 1, n); err != nil {
			t.Fatal(err)
		}
	}
	_, after := h.call(t, "GET", "/api/upnext/after?id=1&episode=2", "")
	if next, _ := after["next"].(map[string]any); next["episode"] != 4.0 {
		t.Errorf("after the shared video comes %v", after)
	}

	report := func(position float64, final bool) bool {
		t.Helper()
		code, out := h.call(t, "POST", "/api/progress", fmt.Sprintf(
			`{"animeId":1,"episode":2,"position":%v,"duration":3000,"played":120,"final":%v}`, position, final))
		if code != http.StatusOK {
			t.Fatalf("progress %d %v", code, out)
		}
		return out["watched"].(bool)
	}
	for at := 120.0; at <= 1560; at += 120 {
		if report(at, false) {
			t.Fatalf("watched at %v of 3000", at)
		}
	}
	if !report(2990, true) {
		t.Fatal("the end of the video is not watched")
	}
	watched, err := h.store.WatchedEpisodes(ctx, 1)
	if err != nil || !watched[2] || !watched[3] || watched[4] {
		t.Errorf("watched %v %v, want 2 and 3", watched, err)
	}
	if e, err := h.store.ListEntry(ctx, 1); err != nil || e.Progress != 3 {
		t.Errorf("list entry %+v %v, want 3", e, err)
	}
	if got := fmt.Sprint(queued()); got != "[4]" {
		t.Errorf("up next %s, want only 4", got)
	}
	if err := h.store.ClearUpNext(ctx); err != nil {
		t.Fatal(err)
	}
	many(map[string]any{"animeIds": []int{1}, "action": "upNext"})
	if got := fmt.Sprint(queued()); got != "[4]" {
		t.Errorf("the next episode is %s, want 4", got)
	}
}

func TestChangesSayWhenAShowsDetailsArrive(t *testing.T) {
	wait, tick := changesWait, changesTick
	changesWait, changesTick = 2*time.Second, 20*time.Millisecond
	t.Cleanup(func() { changesWait, changesTick = wait, tick })
	h := madeUpServer(t)
	ctx := context.Background()
	if _, err := h.store.ImportEntries(ctx, []store.ExportEntry{{AnimeID: 555, Status: "CURRENT", Progress: 1}}); err != nil {
		t.Fatal(err)
	}
	time.Sleep(changesTick)
	_, before := h.do(t, "GET", "/api/changes")
	_, notes := h.do(t, "GET", "/api/notifications")
	airing := "RELEASING"
	time.AfterFunc(60*time.Millisecond, func() {
		if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 555, Romaji: "Known Now", Status: &airing, Synonyms: "[]", Genres: "[]"}},
			nil, store.ImportMerge); err != nil {
			t.Error(err)
		}
	})
	_, after := h.do(t, "GET", "/api/changes?since="+before["mark"].(string))
	was, now := before["marks"].(map[string]any), after["marks"].(map[string]any)
	for mark := range now {
		if (was[mark] != now[mark]) != (mark == "list") {
			t.Errorf("%s went from %v to %v", mark, was[mark], now[mark])
		}
	}
	if _, later := h.do(t, "GET", "/api/notifications"); later["list"] == notes["list"] || later["list"] != now["list"] {
		t.Errorf("notifications list went from %v to %v, changes say %v", notes["list"], later["list"], now["list"])
	}
}
