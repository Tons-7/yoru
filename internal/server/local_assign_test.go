package server

import (
	"context"
	"fmt"
	"path/filepath"
	"testing"

	"yoru/internal/config"
	"yoru/internal/store"
)

func TestPreferredGroupsSettingReachesPlaybackPreferences(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()

	if p := h.server.preferences(ctx, 0); len(p.PreferGroups) != 0 {
		t.Fatalf("default groups = %v", p.PreferGroups)
	}
	res, body := h.postJSON(t, "/api/prefs", map[string]any{"key": "release.prefer_groups", "value": `["SubsPlease","Erai-raws"]`})
	if res.StatusCode != 200 {
		t.Fatalf("HTTP %d %v", res.StatusCode, body)
	}
	p := h.server.preferences(ctx, 0)
	if len(p.PreferGroups) != 2 || p.PreferGroups[0] != "SubsPlease" {
		t.Fatalf("groups = %v", p.PreferGroups)
	}
	_, prefs := h.do(t, "GET", "/api/prefs")
	if prefs["effective"].(map[string]any)["release.prefer_groups"] != `["SubsPlease","Erai-raws"]` {
		t.Fatalf("effective = %v", prefs["effective"])
	}
}

func TestAssignAndForgetLocalFiles(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	seedShow(t, h, 1, 12)

	stamp, _ := h.store.NextScanStamp(ctx)
	if _, err := h.store.SaveLocalFiles(ctx, stamp, []store.LocalFile{
		{Path: `D:\lib\mystery.mkv`, Size: 1, Modified: 1},
		{Path: `D:\lib\gone.mkv`, Size: 1, Modified: 1},
	}); err != nil {
		t.Fatal(err)
	}
	files, _ := h.store.LocalFiles(ctx, 0, true, store.Paging{Page: 1, PerPage: 10})
	if len(files.Items) != 2 {
		t.Fatalf("unmatched = %d", len(files.Items))
	}
	var mystery, gone int
	for _, f := range files.Items {
		if f.Path == `D:\lib\mystery.mkv` {
			mystery = f.ID
		} else {
			gone = f.ID
		}
	}

	res, body := h.postJSON(t, "/api/local/assign", map[string]any{"id": mystery, "animeId": 1, "episode": 7})
	if res.StatusCode != 200 {
		t.Fatalf("HTTP %d %v", res.StatusCode, body)
	}
	if f, _ := h.store.LocalEpisode(ctx, 1, 7); f.ID != mystery || f.Confidence != 1 {
		t.Fatalf("assigned file = %+v", f)
	}
	if res, _ := h.postJSON(t, "/api/local/assign", map[string]any{"animeId": 1, "episode": 7}); res.StatusCode != 400 {
		t.Fatalf("missing id: HTTP %d", res.StatusCode)
	}

	next, _ := h.store.NextScanStamp(ctx)
	h.store.SaveLocalFiles(ctx, next, []store.LocalFile{{Path: `D:\lib\mystery.mkv`, Size: 1, Modified: 1, AnimeID: 1, Episode: 7}})
	h.store.SweepLocal(ctx, next, []string{`D:\lib`})
	_, stats := h.do(t, "GET", "/api/local")
	if stats["stats"].(map[string]any)["missing"] != float64(1) {
		t.Fatalf("stats = %v", stats)
	}
	res, body = h.do(t, "POST", "/api/local/forget")
	if res.StatusCode != 200 || body["forgotten"] != float64(1) {
		t.Fatalf("HTTP %d %v", res.StatusCode, body)
	}
	if f, _ := h.store.LocalFile(ctx, gone); f.ID != 0 {
		t.Fatal("missing file still recorded")
	}
	if f, _ := h.store.LocalFile(ctx, mystery); f.ID == 0 {
		t.Fatal("present file was forgotten")
	}
}

func TestAssignAWholeFolder(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	seedShow(t, h, 1, 12)
	folder := filepath.Join(t.TempDir(), "My Show")
	stamp, _ := h.store.NextScanStamp(ctx)
	if _, err := h.store.SaveLocalFiles(ctx, stamp, []store.LocalFile{
		{Path: filepath.Join(folder, "Odd Name - 01.mkv"), Size: 1, Modified: 1, Title: "Odd Name", Episode: 1},
		{Path: filepath.Join(folder, "Odd Name - 02.mkv"), Size: 1, Modified: 1, Title: "Odd Name", Episode: 2},
		{Path: filepath.Join(folder, "Odd Name - Extra.mkv"), Size: 1, Modified: 1, Title: "Odd Name"},
	}); err != nil {
		t.Fatal(err)
	}
	files, _ := h.store.LocalFiles(ctx, 0, true, store.Paging{Page: 1, PerPage: 10})
	var first int
	for _, f := range files.Items {
		if f.Episode == 1 {
			first = f.ID
		}
	}

	path := fmt.Sprintf("/api/local/%d/folder", first)
	res, found := h.do(t, "GET", path+"?anime=1&episode=1")
	if res.StatusCode != 200 || found["folder"] != "My Show" || found["files"] != float64(2) || found["left"] != float64(1) {
		t.Fatalf("HTTP %d %v", res.StatusCode, found)
	}
	if f, _ := h.store.LocalEpisode(ctx, 1, 1); f.ID != 0 {
		t.Fatal("looking at the folder matched it")
	}
	if res, body := h.postJSON(t, path, map[string]any{"animeId": 1, "episode": 1}); res.StatusCode != 200 {
		t.Fatalf("HTTP %d %v", res.StatusCode, body)
	}
	for episode := 1; episode <= 2; episode++ {
		if f, _ := h.store.LocalEpisode(ctx, 1, episode); f.ID == 0 || f.Confidence != 1 {
			t.Fatalf("episode %d = %+v", episode, f)
		}
	}
	if res, _ := h.postJSON(t, path, map[string]any{"animeId": 0, "episode": 1}); res.StatusCode != 400 {
		t.Fatalf("without a show: HTTP %d", res.StatusCode)
	}
	if res, _ := h.postJSON(t, "/api/local/99999/folder", map[string]any{"animeId": 1, "episode": 1}); res.StatusCode != 404 {
		t.Fatalf("unknown file: HTTP %d", res.StatusCode)
	}
}

func TestPerShowPreferenceOnAMALOnlyShow(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()

	res, body := h.postJSON(t, "/api/prefs", map[string]any{
		"animeId": -12345, "key": "autodownload.enabled", "value": "true",
	})
	if res.StatusCode != 200 {
		t.Fatalf("HTTP %d %v", res.StatusCode, body)
	}
	global, _ := h.store.Prefs(ctx, 0)
	if global.Bool("autodownload.enabled") {
		t.Fatal("the global setting was changed")
	}
	show, _ := h.store.Prefs(ctx, -12345)
	if !show.Bool("autodownload.enabled") {
		t.Fatal("the show's own setting was not saved")
	}
}

func TestPerShowPreferencesReachTheReleasePicker(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()

	res, body := h.postJSON(t, "/api/prefs", map[string]any{
		"key": "release.prefer_groups", "value": `["SubsPlease"]`,
	})
	if res.StatusCode != 200 {
		t.Fatalf("HTTP %d %v", res.StatusCode, body)
	}
	res, body = h.postJSON(t, "/api/prefs", map[string]any{
		"animeId": 21, "key": "release.prefer_groups", "value": `["Erai-raws"]`,
	})
	if res.StatusCode != 200 {
		t.Fatalf("HTTP %d %v", res.StatusCode, body)
	}

	if p := h.server.preferences(ctx, 21); len(p.PreferGroups) != 1 || p.PreferGroups[0] != "Erai-raws" {
		t.Errorf("the show's own groups = %v", p.PreferGroups)
	}
	if p := h.server.preferences(ctx, 99); len(p.PreferGroups) != 1 || p.PreferGroups[0] != "SubsPlease" {
		t.Errorf("another show should still see the global: %v", p.PreferGroups)
	}
}
