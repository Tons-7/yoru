package server

import (
	"encoding/base64"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strconv"
	"strings"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func TestAniListCallbackInstallsTheTokenOnlyOnceSaved(t *testing.T) {
	viewerFails, exchange := true, http.StatusOK
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/token" {
			w.WriteHeader(exchange)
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

	if to := callback(); to != "/settings?tab=Accounts&failed=anilist&why=away" {
		t.Fatalf("sent to %q, want the viewer failure", to)
	}
	for status, why := range map[int]string{http.StatusUnauthorized: "refused", http.StatusBadGateway: "away"} {
		exchange = status
		if to := callback(); to != "/settings?tab=Accounts&failed=anilist&why="+why {
			t.Errorf("a code answered with %d sent to %q, want %s", status, to, why)
		}
	}
	exchange = http.StatusOK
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

func TestAniListComesStraightBack(t *testing.T) {
	refuses, away := false, false
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, func(w http.ResponseWriter, r *http.Request) {
		if away {
			w.WriteHeader(http.StatusForbidden)
			io.WriteString(w, `{"errors":[{"message":"temporarily disabled","status":403}]}`)
			return
		}
		if refuses {
			w.WriteHeader(http.StatusUnauthorized)
			io.WriteString(w, `{"errors":[{"message":"Invalid token","status":401}]}`)
			return
		}
		io.WriteString(w, `{"data":{"Viewer":{"id":7,"name":"tony","mediaListOptions":{"scoreFormat":"POINT_100"}}}}`)
	})
	ctx := t.Context()
	if trackerByName(t, h, "anilist")["straight"] != true {
		t.Fatal("the app isn't told that AniList comes straight back")
	}
	state := "none"
	begin := func(from string) {
		t.Helper()
		res, _ := h.do(t, "GET", "/api/auth/login?from="+from)
		to := res.Header.Get("Location")
		if res.StatusCode != http.StatusFound || !strings.Contains(to, "response_type=token") || !strings.Contains(to, "client_id="+anilist.YoruReturnClientID) {
			t.Fatalf("the sign-in went to %q (%d)", to, res.StatusCode)
		}
		asked, err := url.Parse(to)
		if err != nil || len(asked.Query().Get("state")) < 32 {
			t.Fatalf("the sign-in went to %q without its own mark", to)
		}
		state = asked.Query().Get("state")
	}
	given := func(token, state string, sure bool) map[string]any {
		t.Helper()
		code, body := h.call(t, "POST", "/callback", fmt.Sprintf(`{"token":%q,"state":%q,"sure":%t}`, token, state, sure))
		if code != http.StatusOK {
			t.Fatalf("coming back: %d %v", code, body)
		}
		return body
	}
	back := func(token string) any {
		t.Helper()
		return given(token, state, false)["next"]
	}

	if to := back(jwt); to != "/settings?tab=Accounts&failed=anilist&why=expired" {
		t.Errorf("a token nobody asked for went to %v", to)
	}
	if h.server.anilist.Authenticated() {
		t.Fatal("a token nobody asked for signed in")
	}

	begin("app")
	page := h.raw("127.0.0.1:1", "/callback")
	if page.Code != http.StatusOK || !strings.Contains(page.Body.String(), "access_token") || page.Header().Get("Cache-Control") != "no-store" {
		t.Fatalf("the page AniList comes back to: %d", page.Code)
	}
	if to := back(""); to != "/signed-in/anilist?why=declined" {
		t.Errorf("a declined sign-in went to %v", to)
	}
	begin("app")
	refuses = true
	if to := back(jwt); to != "/signed-in/anilist?why=refused" {
		t.Errorf("a refused token went to %v", to)
	}
	refuses, away = false, true
	begin("app")
	if to := back(jwt); to != "/signed-in/anilist?why=away" {
		t.Errorf("with AniList away it went to %v", to)
	}
	away = false
	h.store.SetSetting(ctx, askedSetting, strconv.FormatInt(time.Now().Add(-askedFor-time.Second).Unix(), 10))
	if to := back(jwt); to != "/settings?tab=Accounts&failed=anilist&why=expired" {
		t.Errorf("a sign-in begun long ago went to %v", to)
	}

	begin("app")
	if to := given(jwt, "guess", true)["next"]; to != "/signed-in/anilist?why=expired" {
		t.Errorf("another page's answer went to %v", to)
	}
	begin("app")
	refuses = true
	if to := given(jwt, "", false)["next"]; to != "/signed-in/anilist?why=refused" {
		t.Errorf("a refused token without a mark went to %v", to)
	}
	refuses = false
	begin("app")
	if got := given(jwt, "", false); got["ask"] != "tony" || got["next"] != nil || h.server.anilist.Authenticated() {
		t.Errorf("an answer without a mark wasn't asked about: %v", got)
	}
	if to := given("", "", false)["next"]; to != "/signed-in/anilist?why=declined" {
		t.Errorf("saying no went to %v", to)
	}
	if h.server.anilist.Authenticated() {
		t.Fatal("signed in without a yes")
	}
	begin("app")
	given(jwt, "", false)
	if to := given(jwt, "", true)["next"]; to != "/signed-in/anilist" || !h.server.anilist.Authenticated() {
		t.Errorf("saying yes went to %v", to)
	}

	begin("setup")
	if to := back(jwt); to != "/setup?step=account" {
		t.Errorf("a sign-in from setup went to %v", to)
	}
	if name, _ := h.store.Setting(ctx, "anilist.user_name"); name != "tony" || !h.server.anilist.Authenticated() {
		t.Errorf("signed in as %q", name)
	}
	if to := back(jwt); to != "/settings?tab=Accounts&failed=anilist&why=expired" {
		t.Errorf("the same answer counted twice: %v", to)
	}

	begin("app")
	if code, _ := h.call(t, "POST", "/api/auth/cancel", ""); code != http.StatusOK {
		t.Errorf("cancelling answered %d", code)
	}
	if to := back(jwt); to != "/signed-in/anilist?why=expired" {
		t.Errorf("a cancelled sign-in went to %v", to)
	}
}

func TestAnotherSiteCannotStartASignIn(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil)
	opened := func(site string) int {
		header := map[string]string{"Accept": "text/html", "Sec-Fetch-Mode": "navigate", "Sec-Fetch-Dest": "document"}
		if site != "" {
			header["Sec-Fetch-Site"] = site
		}
		return h.aside("GET", "/api/auth/login?from=app", header).Code
	}
	for _, site := range []string{"cross-site", "same-site"} {
		if code := opened(site); code != http.StatusForbidden || h.server.askedAniList(t.Context()) {
			t.Errorf("a %s page began a sign-in: %d", site, code)
		}
		if page := h.raw("127.0.0.1:1", "/callback"); strings.Contains(page.Body.String(), "access_token") {
			t.Errorf("a %s page got the page that hands over a token", site)
		}
	}
	for _, site := range []string{"none", "same-origin", ""} {
		if code := opened(site); code != http.StatusFound || !h.server.askedAniList(t.Context()) {
			t.Errorf("a sign-in from %q answered %d", site, code)
		}
		h.store.SetSetting(t.Context(), askedSetting, "")
	}
}

func TestAniListShowsACodeWhereItCannotComeBack(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4396"}, nil)
	entry := trackerByName(t, h, "anilist")
	if entry["straight"] == true || entry["tokenUrl"] == nil {
		t.Errorf("on another port: %v", entry)
	}
	own := config.Config{Addr: "127.0.0.1:4321"}
	own.AniList.ClientID = "1234"
	if entry := trackerByName(t, newHarness(t, own, nil), "anilist"); entry["straight"] == true {
		t.Errorf("with an own client: %v", entry)
	}
}

func TestTheSignedInPageOnlyLeadsBackToYoru(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil)
	for path, link := range map[string]string{
		"/signed-in/anilist":         `href="yoru://signed-in/anilist"`,
		"/signed-in/mal?why=expired": `href="yoru://signed-in/mal?why=expired"`,
		"/signed-in/mal?why=away":    `href="yoru://signed-in/mal?why=away"`,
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
