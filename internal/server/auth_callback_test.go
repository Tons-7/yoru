package server

import (
	"encoding/base64"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func TestAniListCallbackInstallsTheTokenOnlyOnceSaved(t *testing.T) {
	viewerFails := true
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/token" {
			io.WriteString(w, `{"access_token":"fresh","expires_in":3600}`)
			return
		}
		if viewerFails {
			w.WriteHeader(http.StatusForbidden)
			io.WriteString(w, `{"errors":[{"message":"temporarily disabled","status":403}]}`)
			return
		}
		if r.Header.Get("Authorization") != "Bearer fresh" {
			t.Errorf("viewer asked with %q, want the new token", r.Header.Get("Authorization"))
		}
		io.WriteString(w, `{"data":{"Viewer":{"id":7,"name":"tony","mediaListOptions":{"scoreFormat":"POINT_100"}}}}`)
	})
	ctx := t.Context()
	h.store.SetSetting(ctx, "anilist.client_id", "1")

	callback := func() string {
		h.store.SetSetting(ctx, "anilist.state", "s")
		res, _ := h.do(t, "GET", "/callback?state=s&code=c")
		return res.Header.Get("Location")
	}

	if to := callback(); to != "/settings?tab=Accounts&failed=anilist&why=refused" {
		t.Fatalf("sent to %q, want the viewer failure", to)
	}
	if h.server.anilist.Authenticated() {
		t.Fatal("a half-finished login left its token on the live client")
	}
	if tok, _ := h.store.Setting(ctx, "anilist.token"); tok != "" {
		t.Fatalf("stored token = %q", tok)
	}

	h.store.SetSettings(ctx, map[string]string{"anilist.state": "s", "auth.back": "setup"})
	res, _ := h.do(t, "GET", "/callback?state=s&error=access_denied")
	if to := res.Header.Get("Location"); to != "/setup?step=account&failed=anilist&why=declined" {
		t.Fatalf("a declined sign-in went to %q", to)
	}

	h.store.SetSettings(ctx, map[string]string{"anilist.state": "s", "auth.back": "app"})
	res, _ = h.do(t, "GET", "/callback?state=s&error=access_denied")
	if to := res.Header.Get("Location"); to != "/signed-in/anilist?why=declined" {
		t.Fatalf("a declined sign-in from the app went to %q", to)
	}

	viewerFails = false
	h.store.SetSetting(ctx, "auth.back", "app")
	if to := callback(); to != "/signed-in/anilist" {
		t.Fatalf("a sign-in from the app went to %q", to)
	}
	if to := callback(); to != "/settings?connected=anilist" {
		t.Fatalf("sent to %q", to)
	}
	if !h.server.anilist.Authenticated() {
		t.Fatal("a finished login should install the token")
	}
	if name, _ := h.store.Setting(ctx, "anilist.user_name"); name != "tony" {
		t.Fatalf("user = %q", name)
	}
}

func TestTheSignedInPageOnlyLeadsBackToYoru(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil)
	for path, link := range map[string]string{
		"/signed-in/anilist":         `href="yoru://signed-in/anilist"`,
		"/signed-in/mal?why=expired": `href="yoru://signed-in/mal?why=expired"`,
		"/signed-in/other":           "",
		"/signed-in/mal?why=%22%3E":  "",
	} {
		res := h.raw("127.0.0.1:1", path)
		if ok := res.Code == http.StatusOK; ok != (link != "") || !strings.Contains(res.Body.String(), link) {
			t.Errorf("%s answered %d without %q", path, res.Code, link)
		}
	}
}

func TestConnectingBringsTheListInAndKeepsFavourites(t *testing.T) {
	viewer, down := 7, false
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		switch {
		case down:
			w.WriteHeader(http.StatusForbidden)
			io.WriteString(w, `{"errors":[{"message":"temporarily disabled","status":403}]}`)
		case strings.Contains(string(body), "MediaListCollection"):
			io.WriteString(w, `{"data":{"MediaListCollection":{"hasNextChunk":false,"lists":[{"entries":[
				{"id":900,"mediaId":5,"status":"CURRENT","score":80,"progress":4,"updatedAt":1700000000,
				 "media":{"id":5,"title":{"romaji":"Listed"}}}]}]}}}`)
		case strings.Contains(string(body), "mutation"):
			t.Errorf("connecting wrote to AniList: %s", body)
		default:
			fmt.Fprintf(w, `{"data":{"Viewer":{"id":%d,"name":"tony","mediaListOptions":{"scoreFormat":"POINT_10"}}}}`, viewer)
		}
	})
	ctx := t.Context()
	connect := func() (int, map[string]any) {
		return h.call(t, "POST", "/api/auth/token", `{"token":"`+jwt+`"}`)
	}

	down = true
	if code, body := connect(); code != http.StatusBadGateway {
		t.Fatalf("while AniList is down: %d %v", code, body)
	}
	down = false

	if _, err := h.store.ApplyRemoteFavourites(ctx, []int{1}); err != nil {
		t.Fatal(err)
	}
	if code, body := connect(); code != http.StatusOK {
		t.Fatalf("status %d %v", code, body)
	}
	deadline := time.Now().Add(5 * time.Second)
	for {
		if e, _ := h.store.ListEntry(ctx, 5); e.Progress == 4 && e.Score == 80 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("the list never came in")
		}
		time.Sleep(10 * time.Millisecond)
	}

	h.call(t, "POST", "/api/auth/logout", "")
	viewer = 8
	other := strings.Replace(jwt, ".sig", ".gis", 1)
	if code, body := h.call(t, "POST", "/api/auth/token", `{"token":"`+other+`"}`); code != http.StatusOK {
		t.Fatalf("status %d %v", code, body)
	}
	if id, _ := h.store.Setting(ctx, "anilist.user_id"); id != "8" {
		t.Fatalf("connected as %q, want the other account", id)
	}
	if _, err := h.store.ApplyRemoteFavourites(ctx, []int{2}); err != nil {
		t.Fatal(err)
	}
	for _, id := range []int{1, 2} {
		if b, _ := h.store.Bookmark(ctx, id); !b.Favourite {
			t.Errorf("favourite %d was lost to the new account", id)
		}
	}
	if err := h.store.PatchBookmark(ctx, 1, store.BookmarkPatch{Note: new("again")}); err != nil {
		t.Fatal(err)
	}
	if dirty, _ := h.store.DirtyFavourites(ctx); len(dirty) != 0 {
		t.Errorf("%v would be sent to the new account", dirty)
	}
}

func TestPastedAniListTokenConnects(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer "+jwt {
			w.WriteHeader(http.StatusUnauthorized)
			io.WriteString(w, `{"errors":[{"message":"Invalid token","status":401}]}`)
			return
		}
		io.WriteString(w, `{"data":{"Viewer":{"id":7,"name":"tony","mediaListOptions":{"scoreFormat":"POINT_10"}}}}`)
	})
	ctx := t.Context()

	for _, bad := range []string{`{"token":"not one at all"}`, `{"token":"nope"}`} {
		if code, _ := h.call(t, "POST", "/api/auth/token", bad); code != http.StatusBadRequest {
			t.Fatalf("%s: status %d, want refused", bad, code)
		}
	}
	if h.server.anilist.Authenticated() {
		t.Fatal("a refused token was installed")
	}

	pasted := `{"token":"https://anilist.co/api/v2/oauth/pin#access_token=` + jwt + `&token_type=Bearer&expires_in=31536000"}`
	if code, body := h.call(t, "POST", "/api/auth/token", pasted); code != http.StatusOK || body["user"] != "tony" {
		t.Fatalf("status %d %v", code, body)
	}
	if !h.server.anilist.Authenticated() {
		t.Fatal("the pasted token wasn't installed")
	}
	if at, _ := h.store.Setting(ctx, "anilist.expires_at"); at != "4102444800" {
		t.Errorf("expires_at = %s, want the token's own exp", at)
	}
}

var jwt = "eyJhbGciOiJub25lIn0." + base64.RawURLEncoding.EncodeToString([]byte(`{"exp":4102444800}`)) + ".sig"

func TestIdleSessionReleasesTheEpisode(t *testing.T) {
	engine := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"torrents":[]}`)
	}))
	t.Cleanup(engine.Close)
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil, func(d *Deps) {
		log := slog.New(slog.NewTextHandler(io.Discard, nil))
		d.Playback = library.NewPlayback(d.Store, nil, torrent.NewClient(engine.URL), nil, t.TempDir(), log)
	})
	ctx := t.Context()
	if err := h.store.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: "abc", EngineID: 1, Name: "x", AnimeID: 1, EpKey: "5", FilePath: "x.mkv", TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.PinCache(ctx, "abc", 0, true); err != nil {
		t.Fatal(err)
	}

	h.server.SessionIdle("1-5")
	entries, _ := h.store.CacheEntries(ctx)
	if len(entries) != 1 || entries[0].Pinned {
		t.Fatalf("entries = %+v, want the episode unpinned", entries)
	}
}
