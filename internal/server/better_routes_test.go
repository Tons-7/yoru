package server

import (
	"context"
	"net/http"
	"slices"
	"strings"
	"testing"

	"yoru/internal/store"
)

func TestBetterCopiesRoutes(t *testing.T) {
	h, _ := downloadsHarness(t)
	code, body := h.call(t, "GET", "/api/better-copies?anime=1", "")
	if items, ok := body["items"].([]any); code != http.StatusOK || !ok || len(items) != 0 {
		t.Fatalf("list answered %d: %v", code, body)
	}
	if code, body := h.call(t, "POST", "/api/better-copies/1/replace", `{"infoHash":"`+heldHash+`"}`); code != http.StatusConflict {
		t.Errorf("replacing what isn't offered answered %d: %v", code, body)
	}
	if code, body := h.call(t, "POST", "/api/better-copies/1/dismiss", `{"infoHash":"`+heldHash+`"}`); code != http.StatusOK || body["dismissed"] != true {
		t.Errorf("dismiss answered %d: %v", code, body)
	}
}

func TestRemovingAnEpisodeDropsItFromTheLine(t *testing.T) {
	h, _ := downloadsHarness(t)
	ctx := context.Background()
	if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: heldHash, EngineID: 1, Name: "Show - 01.mkv",
		AnimeID: 1, EpKey: "2", FileIndex: 0, FilePath: "Show - 02.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "DELETE", "/api/downloads/"+heldHash+"/files/0", ""); code != http.StatusOK {
		t.Fatalf("remove answered %d: %v", code, body)
	}
	keys, _ := queuedKeys(t, h)
	if slices.Contains(keys, "2") {
		t.Errorf("queue %v still holds the removed episode", keys)
	}
	if !slices.Contains(keys, "3") {
		t.Errorf("queue %v lost another episode", keys)
	}
}

func TestAPlayingEpisodeIsNotRemoved(t *testing.T) {
	h, _ := downloadsHarness(t)
	ctx := context.Background()
	for i, ep := range []string{"5", "6"} {
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: heldHash, EngineID: 1, Name: "Show",
			AnimeID: 1, EpKey: ep, FileIndex: i + 1, FilePath: "Show - 0" + ep + ".mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
	}
	if err := h.store.PinCache(ctx, heldHash, 2, true); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "DELETE", "/api/downloads/"+heldHash+"/files/2", ""); code != http.StatusConflict {
		t.Errorf("removing the playing episode answered %d: %v", code, body)
	}
	if rec, ok, _ := h.store.TorrentForEpisode(ctx, 1, "6"); !ok || rec.FileIndex != 2 {
		t.Errorf("the playing episode is off the record: %+v", rec)
	}
}

func TestChangingADownloadThatIsGoneSaysSo(t *testing.T) {
	h, _ := downloadsHarness(t)
	for _, path := range []string{"/pause", "/resume", "/keep", "/files/0/pause", "/files/0/resume", "/files/0/keep"} {
		code, body := h.call(t, "POST", "/api/downloads/"+strings.Repeat("9", 40)+path, "")
		msg, _ := body["error"].(string)
		if code != http.StatusNotFound || strings.Contains(msg, "999") || strings.Contains(msg, "engine") || !strings.HasSuffix(msg, ".") {
			t.Errorf("%s answered %d: %q", path, code, msg)
		}
	}
}
