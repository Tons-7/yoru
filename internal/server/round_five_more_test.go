package server

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/certs"
	"yoru/internal/config"
	"yoru/internal/deps"
	"yoru/internal/indexer"
	"yoru/internal/jobs"
	"yoru/internal/library"
	"yoru/internal/mal"
	"yoru/internal/metadata"
	"yoru/internal/push"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/tunnel"
)

func init() {
	switch os.Getenv("FAKE_ROOM_TUNNEL") {
	case "fail":
		fmt.Fprintln(os.Stderr, "2026-11-10T10:00:00Z ERR failed to request quick Tunnel: 429 Too Many Requests")
		os.Exit(1)
	case "slow":
		time.Sleep(1500 * time.Millisecond)
		fmt.Fprintln(os.Stderr, "2026-11-10T10:00:01Z INF |  https://quiet-river.trycloudflare.com  |")
		fmt.Fprintln(os.Stderr, "2026-11-10T10:00:02Z INF Registered tunnel connection connIndex=0 protocol=quic")
		time.Sleep(time.Minute)
		os.Exit(0)
	}
}

func tunnelHarness(t *testing.T, mode string) *harness {
	t.Helper()
	t.Setenv("FAKE_ROOM_TUNNEL", mode)
	cfg := config.Config{}
	cfg.BinDir = t.TempDir()
	if err := os.WriteFile(filepath.Join(cfg.BinDir, config.ExeName("cloudflared")), []byte("x"), 0o755); err != nil {
		t.Fatal(err)
	}
	h := newHarness(t, cfg, nil)
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	h.server.tunnel = tunnel.New(func() string { return self }, quiet)
	t.Cleanup(h.server.tunnel.Close)
	return h
}

func TestARoomKeepsThePlaceItWasOpenedAt(t *testing.T) {
	h := tunnelHarness(t, "slow")
	asked := nowMillis()
	code, body := h.call(t, "POST", "/api/together", `{"animeId":7,"episode":1,"infoHash":"h","playing":true,"position":100}`)
	if code != http.StatusOK {
		t.Fatalf("%d %v", code, body)
	}
	if took := nowMillis() - asked; took < 1200 {
		t.Fatalf("the room opened after %d ms; the test needs a slow one", took)
	}
	for _, room := range h.server.rooms {
		if late := room.state.At - asked; late > 700 {
			t.Errorf("the place is counted from %d ms after it was sent", late)
		}
	}
}

func TestAFailedTunnelIsSaidInPlainWords(t *testing.T) {
	h := tunnelHarness(t, "fail")
	code, body := h.call(t, "POST", "/api/together", `{"animeId":7,"episode":1,"infoHash":"h"}`)
	if code != http.StatusBadGateway || body["error"] != "Couldn't open the room to the internet. Check the connection and try again." {
		t.Errorf("%d %v", code, body)
	}
}

func TestTheSavedDubBeatsAHeldJapaneseCopy(t *testing.T) {
	held, dub := strings.Repeat("a", 40), strings.Repeat("d", 40)
	play := func(t *testing.T, manual, found bool) string {
		h := newHarness(t, config.Config{}, nil)
		if found {
			h.indexer.results = []indexer.Torrent{{Title: "[Yameii] Sousou no Frieren - S01E02 [English Dub] [CR WEB-DL 1080p].mkv",
				InfoHash: dub, Seeders: 100, Size: 1 << 30, Category: "1_2"}}
		}
		tv, episodes := "TV", 28
		if _, err := h.store.ImportList(t.Context(), []store.Anime{{ID: 7, Romaji: "Sousou no Frieren", Format: &tv, Episodes: &episodes,
			Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
			t.Fatal(err)
		}
		if err := h.store.RecordTorrent(t.Context(), store.TorrentRecord{InfoHash: held, Name: "[SubsPlease] Sousou no Frieren - 02 (1080p).mkv",
			Title: "[SubsPlease] Sousou no Frieren - 02 (1080p).mkv", AnimeID: 7, EpKey: "2", FilePath: "[SubsPlease] Sousou no Frieren - 02 (1080p).mkv",
			TotalSize: 1 << 30, Manual: manual}); err != nil {
			t.Fatal(err)
		}
		if err := h.store.SetAnimePref(t.Context(), 7, "audio.prefer", "dub"); err != nil {
			t.Fatal(err)
		}
		finder := library.NewFinder(h.store, h.indexer, quiet)
		engine := fakeEngine(t)
		if res, err := http.Post(engine.URL+"/torrents", "text/plain", strings.NewReader("magnet:?xt=urn:btih:"+held)); err != nil || res.Body.Close() != nil {
			t.Fatal(err)
		}
		h.server.playback = library.NewPlayback(h.store, finder, torrent.NewClient(engine.URL), nil, t.TempDir(), quiet)
		code, body := h.call(t, "POST", "/api/play", `{"animeId":7,"episode":2}`)
		if code != http.StatusOK && (found || code != http.StatusBadGateway) {
			t.Fatalf("%d %v", code, body)
		}
		hash, _ := body["infoHash"].(string)
		return hash
	}
	if got := play(t, false, true); got != dub {
		t.Errorf("with a dub to be found, %s played", got)
	}
	if got := play(t, false, false); got != "" {
		t.Errorf("with no dub to be found, %s played", got)
	}
	if got := play(t, true, true); got != held {
		t.Errorf("a copy picked by hand gave way to %s", got)
	}
}

func aniListDown(w http.ResponseWriter, _ *http.Request) {
	io.WriteString(w, `{"errors":[{"message":"Internal Server Error","status":500}]}`)
}

func TestFiltersOpenWithoutTheGenreList(t *testing.T) {
	h := newHarness(t, config.Config{}, aniListDown)
	code, body := h.call(t, "GET", "/api/filters", "")
	formats, _ := body["formats"].([]any)
	sorts, _ := body["sorts"].([]any)
	if code != http.StatusOK || body["partial"] != true || len(formats) == 0 || len(sorts) == 0 {
		t.Errorf("%d %v", code, body)
	}
	if genres, ok := body["genres"].([]any); !ok || len(genres) != 0 {
		t.Errorf("genres came back as %v", body["genres"])
	}
}

func TestRankingsAreTriedAgainSoonAfterAnOutage(t *testing.T) {
	was := warmRetry
	warmRetry = 20 * time.Millisecond
	var up atomic.Bool
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		if !up.Load() {
			aniListDown(w, r)
			return
		}
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false,"total":0},"media":[]}}}`)
	})
	ctx, stop := context.WithCancel(t.Context())
	done := make(chan struct{})
	go func() {
		defer close(done)
		h.server.WarmRankings(ctx)
	}()
	defer func() {
		stop()
		<-done
		warmRetry = was
	}()
	until(t, "a first failed try", func() bool { return h.asked.Load() > 0 })
	up.Store(true)
	until(t, "the monthly ranking", func() bool {
		_, ok := h.server.rising.get(anilist.SortMonth)
		return ok
	})
}

func TestAnAnswerSharedWithAnotherDeviceKeepsItsSavedMark(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false,"total":0},"media":[]}}}`)
	})
	running, release := make(chan struct{}), make(chan struct{})
	go h.server.rising.compute(anilist.SortWeek, func() (anilist.DiscoverPage, bool, error) {
		close(running)
		<-release
		return anilist.DiscoverPage{}, true, nil
	})
	<-running
	time.AfterFunc(300*time.Millisecond, func() { close(release) })
	code, headers, _ := h.fetch(t, "GET", "/api/discover?sort="+anilist.SortWeek)
	if code != http.StatusOK || headers.Get(headerRefreshing) == "" && headers.Get(headerSaved) == "" {
		t.Errorf("%d; the second device was told the saved answer is new: %v", code, headers)
	}
}

func TestTheTextExportShowsScoresOutOfTen(t *testing.T) {
	rec := httptest.NewRecorder()
	writeLibraryText(rec, []store.ExportEntry{{Title: "A", Score: 75}, {Title: "B", Score: 80}, {Title: "C", Score: 100}})
	for _, want := range []string{"scored 7.5/10", "scored 8/10", "scored 10/10"} {
		if !strings.Contains(rec.Body.String(), want) {
			t.Errorf("%q is missing from %s", want, rec.Body)
		}
	}
}

func TestADamagedMyAnimeListFileIsExplained(t *testing.T) {
	h := malHarness(t)
	for name, file := range map[string]string{
		"cut short": malXML[:len(malXML)/2], "a broken archive": "\x1f\x8b\x08nonsense", "another kind of page": "<html><body>hello</p></html>",
	} {
		rec := postLibrary(t, h, "/api/library/import", file)
		var out map[string]any
		json.Unmarshal(rec.Body.Bytes(), &out)
		if said, _ := out["error"].(string); rec.Code != http.StatusBadRequest || !strings.HasPrefix(said, "This file is damaged or isn't a MyAnimeList export.") {
			t.Errorf("%s: %d %q", name, rec.Code, said)
		}
	}
}

func TestADenialStopsCountingAfterADay(t *testing.T) {
	h := approvalHarness(t, approvalOnce)
	newDevice(t, h).get("/?token=s3cret", true)
	h.host(t, "POST", "/api/access/devices/"+h.devices(t)[0]["id"].(string), `{"status":"denied"}`)
	if _, err := h.db.W.Exec(`UPDATE access_device SET decided_at = decided_at - 90000`); err != nil {
		t.Fatal(err)
	}
	page, _ := io.ReadAll(newDevice(t, h).get("/?token=s3cret", true).Body)
	if !strings.Contains(string(page), "Waiting for the host") {
		t.Errorf("a new device at an address denied yesterday sees %.700s", page)
	}
	if list := h.devices(t); len(list) != 2 {
		t.Errorf("the host sees %d devices, want the new one too", len(list))
	}
}

func TestTheWaitingPageMovesOnWithoutItsCookie(t *testing.T) {
	h := approvalHarness(t, approvalOnce)
	page, _ := io.ReadAll(newDevice(t, h).get("/?token=s3cret", true).Body)
	if !strings.Contains(string(page), `if(s!=='pending')location.reload()`) {
		t.Errorf("the page only reloads for a known answer: %s", page[bytes.Index(page, []byte("<script>")):])
	}
	status := func() string {
		var out struct {
			Status string `json:"status"`
		}
		json.NewDecoder(newDevice(t, h).get("/api/access/me?token=s3cret", false).Body).Decode(&out)
		return out.Status
	}
	if got := status(); got != store.DevicePending {
		t.Errorf("while the host decides, the page is told %q", got)
	}
	h.host(t, "POST", "/api/access/devices/"+h.devices(t)[0]["id"].(string), `{"status":"approved"}`)
	if got := status(); got == store.DevicePending {
		t.Error("still told to wait after the host accepted")
	}
}

func TestADevicePairedAgainStaysOneDevice(t *testing.T) {
	h := approvalHarness(t, approvalOnce)
	tv := newDevice(t, h)
	tv.ua, tv.addr = tvAgent, "192.168.1.60:5555"
	for range 2 {
		code := pairingCode(t, tv)
		if rec := h.host(t, "POST", "/api/pair", `{"code":"`+code+`"}`); rec.Code != http.StatusOK {
			t.Fatalf("%d %s", rec.Code, rec.Body)
		}
		if got := waitStatus(t, tv); got != "approved" {
			t.Fatalf("after the code: %q", got)
		}
		delete(tv.cookies, accessCookie)
	}
	if list := h.devices(t); len(list) != 1 {
		t.Errorf("the host sees %d devices, want one: %v", len(list), list)
	}
}

func TestThePairingPageWithoutACodeWaitsBeforeAskingAgain(t *testing.T) {
	page := pairingPage("", "TV", false)
	if !strings.Contains(page, "setTimeout(()=>location.reload(),30000)") || strings.Contains(page, "/api/pair/wait") {
		t.Errorf("%s", page[strings.Index(page, "<script>"):])
	}
	if page := pairingPage("ABC234", "TV", false); !strings.Contains(page, "/api/pair/wait") || strings.Contains(page, "30000") {
		t.Errorf("with a code: %s", page[strings.Index(page, "<script>"):])
	}
}

func TestAMissingPersonIsSaidWithoutANumber(t *testing.T) {
	site := httptest.NewServer(http.NotFoundHandler())
	t.Cleanup(site.Close)
	meta := metadata.New()
	for _, name := range []string{"tenrai-person", "tenrai-character"} {
		meta.SetURL(name, site.URL)
	}
	h := newHarness(t, config.Config{}, nil, func(d *Deps) { d.Enricher = library.NewEnricher(d.Store, meta, quiet) })
	for path, want := range map[string]string{
		"/api/person/5":    "There is no page for this person yet.",
		"/api/character/5": "There is no page for this character yet.",
	} {
		if code, out := h.call(t, "GET", path, ""); code != http.StatusNotFound || out["error"] != want {
			t.Errorf("%s: %d %v", path, code, out)
		}
	}
}

func TestTheDailyLookKeepsTheAccountUpToDate(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"data":{"Viewer":{"id":5,"name":"renamed","avatar":{"medium":"https://s4.anilist.co/new.png"},"mediaListOptions":{"scoreFormat":"POINT_5"}}}}`)
	})
	ctx := t.Context()
	h.server.anilist.SetToken("tok")
	h.store.SetSettings(ctx, map[string]string{"anilist.token": "tok", "anilist.avatar": "https://s4.anilist.co/old.png",
		"anilist.user_name": "old", "anilist.score_fmt": "POINT_100"})
	h.server.trackerAvatarURL(ctx)
	until(t, "the new name", func() bool {
		name, _ := h.store.Setting(ctx, "anilist.user_name")
		format, _ := h.store.Setting(ctx, "anilist.score_fmt")
		picture, _ := h.store.Setting(ctx, "anilist.avatar")
		return name == "renamed" && format == "POINT_5" && picture == "https://s4.anilist.co/new.png"
	})
	h.server.recheckAccount("anilist.token", func(context.Context) (map[string]string, error) {
		return map[string]string{"anilist.user_name": "someone else"}, h.store.SetSetting(ctx, "anilist.token", "another")
	})
	if name, _ := h.store.Setting(ctx, "anilist.user_name"); name != "renamed" {
		t.Errorf("an answer for the account that left was kept: %q", name)
	}
}

type answerer func(*http.Request) (*http.Response, error)

func (f answerer) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestTheAccountPictureOutlivesAFailedReload(t *testing.T) {
	image, _ := base64.StdEncoding.DecodeString(strings.TrimPrefix(tinyPNG, "data:image/png;base64,"))
	var down atomic.Bool
	was := avatarClient.Transport
	avatarClient.Transport = answerer(func(r *http.Request) (*http.Response, error) {
		if err := r.Context().Err(); err != nil {
			return nil, err
		}
		if down.Load() {
			return nil, errors.New("no connection")
		}
		return &http.Response{StatusCode: http.StatusOK, Header: http.Header{"Content-Type": {"image/png"}},
			Body: io.NopCloser(bytes.NewReader(image)), Request: r}, nil
	})
	t.Cleanup(func() { avatarClient.Transport = was })

	const link = "https://s4.anilist.co/me.png"
	var a trackerAvatars
	left, leave := context.WithCancel(t.Context())
	leave()
	if _, body, err := a.fetch(left, link); err != nil || !bytes.Equal(body, image) {
		t.Fatalf("a page left while the picture loads: %v", err)
	}
	down.Store(true)
	a.loaded = time.Now().Add(-48 * time.Hour)
	for range 2 {
		if _, body, err := a.fetch(t.Context(), link); err != nil || !bytes.Equal(body, image) {
			t.Fatalf("after a failed reload the picture is gone: %v", err)
		}
	}
}

func TestEmptyingYourOwnNameKeepsTheChosenAccount(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.store.SetSettings(t.Context(), map[string]string{"anilist.user_name": "ani", "mal.user_name": "mal"})
	h.call(t, "PUT", "/api/profile/name", `{"name":"Me"}`)
	h.call(t, "PUT", "/api/profile/name", `{"from":"mal"}`)
	if _, body := h.call(t, "PUT", "/api/profile/name", `{"name":""}`); body["nameFrom"] != "mal" || body["shown"] != "mal" {
		t.Errorf("from %v, shown %v", body["nameFrom"], body["shown"])
	}
}

func TestAFailedTestAlertIsSaidInPlainWords(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	vapid, err := push.NewKeys()
	if err != nil {
		t.Fatal(err)
	}
	h.server.push = push.NewSender(vapid, h.store, quiet)
	answer := http.StatusGone
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(answer) }))
	t.Cleanup(site.Close)
	ask := func() (int, any) {
		if err := h.store.SavePushSubscription(t.Context(), store.PushSubscription{Endpoint: site.URL + "/x",
			P256dh: "BNcRdreALRFXTkOOUHK1EtK2wtaz5Ry4YfYCA_0QTpQtUbVlUls0VJXg7A8u-Ts1XbjhazAkj7I99e8QcYP7DkM", Auth: "tBHItJI5svbpez7KI4CCXg"}); err != nil {
			t.Fatal(err)
		}
		res, body := sendJSON(t, h, "POST", "/api/push/test", map[string]any{"endpoint": site.URL + "/x"})
		return res.StatusCode, body["error"]
	}
	if code, said := ask(); code != http.StatusBadGateway || said != alertsAgain {
		t.Errorf("a dropped subscription: %d %v", code, said)
	}
	answer = http.StatusInternalServerError
	if code, said := ask(); code != http.StatusBadGateway || strings.Contains(fmt.Sprint(said), "push") || strings.Contains(fmt.Sprint(said), site.URL) {
		t.Errorf("a failed send: %d %v", code, said)
	}
	if res, body := sendJSON(t, h, "POST", "/api/push/test", map[string]any{"endpoint": "https://fcm.googleapis.com/x"}); res.StatusCode != http.StatusNotFound || body["error"] != alertsAgain {
		t.Errorf("never subscribed: %d %v", res.StatusCode, body)
	}
}

func TestAlertsOfUnknownPhonesStopWhenApprovalIsSwitchedOn(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	keys := `"keys":{"p256dh":"` + base64.RawURLEncoding.EncodeToString(append([]byte{4}, make([]byte, 64)...)) +
		`","auth":"` + base64.RawURLEncoding.EncodeToString(make([]byte, 16)) + `"}`
	d := newDevice(t, h)
	d.get("/?token=s3cret", true)
	if res := d.do("POST", "/api/push/subscribe", `{"endpoint":"https://fcm.googleapis.com/fcm/send/phone",`+keys+`}`, false); res.StatusCode != http.StatusOK {
		t.Fatalf("the phone: %d", res.StatusCode)
	}
	if rec := h.host(t, "POST", "/api/push/subscribe", `{"endpoint":"https://fcm.googleapis.com/fcm/send/host",`+keys+`}`); rec.Code != http.StatusOK {
		t.Fatalf("the host: %d", rec.Code)
	}
	h.host(t, "POST", "/api/access/approval", `{"mode":"once"}`)
	subs, err := h.store.PushSubscriptions(t.Context())
	if err != nil || len(subs) != 1 || !strings.HasSuffix(subs[0].Endpoint, "/host") {
		t.Errorf("alerts still go to %+v %v, want only the host's", subs, err)
	}
}

func TestAnUnreadableDeviceListKeepsPhonesOut(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	h.server.approvals = approvals{}
	h.db.R.Close()
	if res := newDevice(t, h).get("/api/health?token=s3cret", false); res.StatusCode != http.StatusForbidden {
		t.Errorf("a phone got %d while nobody could check it, want 403", res.StatusCode)
	}
}

func TestTheSeasonCountSaysWhenItIsNotKnown(t *testing.T) {
	h := newHarness(t, config.Config{}, nil, func(d *Deps) { d.Relations = library.NewRelations(d.Store, d.AniList, quiet) })
	tv := "TV"
	if _, err := h.store.ImportList(t.Context(), []store.Anime{{ID: 1, Romaji: "Show", Format: &tv}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if code, _ := h.call(t, "GET", "/api/seasons", ""); code != http.StatusBadRequest {
		t.Errorf("without a show: %d", code)
	}
	if code, body := h.call(t, "GET", "/api/seasons?id=1", ""); code != http.StatusServiceUnavailable || body["error"] == nil {
		t.Errorf("before the seasons are known: %d %v", code, body)
	}
}

func TestStoppingLetsGoOfTheEpisodeThatPlays(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	hash := strings.Repeat("a", 40)
	h.indexer.results = []indexer.Torrent{{Title: "[SubsPlease] Sousou no Frieren - 02 (1080p).mkv", InfoHash: hash, Seeders: 100, Size: 1 << 30, Category: "1_2"}}
	tv, episodes := "TV", 28
	if _, err := h.store.ImportList(t.Context(), []store.Anime{{ID: 7, Romaji: "Sousou no Frieren", Format: &tv, Episodes: &episodes,
		Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	mpv := &desktopPlayer{}
	h.server.playback = library.NewPlayback(h.store, library.NewFinder(h.store, h.indexer, quiet), torrent.NewClient(fakeEngine(t).URL), mpv, t.TempDir(), quiet)
	pinned := func() (n int) {
		entries, err := h.store.CacheEntries(t.Context())
		if err != nil {
			t.Fatal(err)
		}
		for _, e := range entries {
			if e.Pinned {
				n++
			}
		}
		return n
	}
	if code, body := h.call(t, "POST", "/api/play", `{"animeId":7,"episode":2,"external":true}`); code != http.StatusOK {
		t.Fatalf("%d %v", code, body)
	}
	if animeID, episode, _ := h.server.playback.External(); animeID != 7 || episode != 2 || pinned() != 1 {
		t.Fatalf("playing %d episode %d with %d marked, want 7 episode 2 with one", animeID, episode, pinned())
	}
	h.call(t, "POST", "/api/stop", `{"animeId":7,"episode":9}`)
	if n := pinned(); n != 0 {
		t.Errorf("%d still marked as playing after stopping", n)
	}

	h.server.playback = library.NewPlayback(h.store, nil, torrent.NewClient(fakeEngine(t).URL), nil, t.TempDir(), quiet)
	if err := h.store.PinPlaying(t.Context(), 7, "2", hash, 0); err != nil {
		t.Fatal(err)
	}
	h.call(t, "POST", "/api/stop", `{"animeId":7,"episode":2}`)
	if n := pinned(); n != 0 {
		t.Errorf("%d still marked with no player on this computer", n)
	}
}

func TestSmoothMotionFilesAreLookedAtAgain(t *testing.T) {
	scheduler := jobs.New(quiet)
	newHarness(t, config.Config{}.WithDataDir(t.TempDir()), nil, func(d *Deps) {
		d.Jobs, d.Deps = scheduler, deps.New(t.TempDir(), quiet)
	})
	if !slices.ContainsFunc(scheduler.Status(), func(s jobs.Status) bool { return s.Name == "pinned-tools" }) {
		t.Error("nothing tries the smooth motion files again")
	}
}

func TestAnAnswerThatCannotBeWrittenIsAFailure(t *testing.T) {
	rec := httptest.NewRecorder()
	send(rec, http.StatusOK, map[string]any{"bad": make(chan int)})
	var out map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &out); rec.Code != http.StatusInternalServerError || err != nil || out["error"] == nil {
		t.Errorf("%d %s", rec.Code, rec.Body)
	}
}

func TestAShowAniListHidesIsNotCalledMissing(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "" {
			io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false},"media":[]}}}`)
			return
		}
		aniListDown(w, r)
	})
	h.server.anilist.SetToken("tok")
	if code, body := h.call(t, "GET", "/api/anime/4242", ""); code == http.StatusNotFound {
		t.Errorf("%d %v; the show was never checked", code, body)
	}
}

func TestAPremiereAsksOnceWhileAniListHasNothingNew(t *testing.T) {
	aired := time.Now().Add(-time.Minute).Unix()
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, _ *http.Request) {
		fmt.Fprintf(w, `{"data":{"Page":{"media":[{"id":6,"status":"NOT_YET_RELEASED","title":{"romaji":"Show"},
			"nextAiringEpisode":{"episode":1,"airingAt":%d,"timeUntilAiring":1},"studios":{"nodes":[]}}]}}}`, aired)
	})
	status, title := "NOT_YET_RELEASED", "Show"
	if _, err := h.server.importer.Save(t.Context(), []anilist.Media{{ID: 6, Status: &status, Title: anilist.Title{Romaji: &title},
		NextAiring: &anilist.Airing{Episode: 1, AiringAt: int(aired)}}}); err != nil {
		t.Fatal(err)
	}
	if !h.store.AiringDue(t.Context(), 6) {
		t.Fatal("the premiere is not counted as due")
	}
	ask := func() { h.server.refreshShow(t.Context(), 6, time.Now()) }
	ask()
	until(t, "the first answer", func() bool {
		missed, _ := h.server.showRefresh.justMissed(6, showAiredAgain)
		return missed
	})
	first := h.asked.Load()
	for range 3 {
		ask()
		time.Sleep(60 * time.Millisecond)
	}
	if n := h.asked.Load(); n != first {
		t.Errorf("AniList was asked %d more times within seconds", n-first)
	}
}

func TestEveryDayOfTheWeekIsThereWhereClocksChangeAtMidnight(t *testing.T) {
	for _, c := range []struct {
		zone       string
		year       int
		month, day int
	}{{"Atlantic/Azores", 2027, 3, 26}, {"America/Santiago", 2027, 9, 3}, {"America/Santiago", 2027, 4, 1}, {"Europe/Amsterdam", 2027, 3, 26}} {
		zone, err := time.LoadLocation(c.zone)
		if err != nil {
			t.Fatal(err)
		}
		start := midnightIn(time.Date(c.year, time.Month(c.month), c.day, 15, 0, 0, 0, zone), zone).Unix()
		days := groupByDayIn(nil, zone, start, 7)
		for i, d := range days {
			want := time.Date(c.year, time.Month(c.month), c.day+i, 12, 0, 0, 0, zone)
			if d.Date != want.Format("2006-01-02") || d.Weekday != want.Weekday().String() {
				t.Errorf("%s: day %d is %s %s, want %s", c.zone, i, d.Weekday, d.Date, want.Format("Monday 2006-01-02"))
			}
			if from := midnightIn(want, zone); from.Day() != want.Day() {
				t.Errorf("%s: %s starts on %s", c.zone, d.Date, from)
			}
		}
	}
}

func TestADayThatFailedToLoadIsMarked(t *testing.T) {
	start := midnightIn(time.Now(), time.UTC).Unix()
	const day = 24 * 3600
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		var q struct {
			Variables struct{ Start, End int64 } `json:"variables"`
		}
		json.Unmarshal(body, &q)
		if at := start + day + day/2; strings.Contains(string(body), "airingSchedules") && q.Variables.Start < at && at < q.Variables.End {
			aniListDown(w, r)
			return
		}
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false},"airingSchedules":[],"media":[]}}}`)
	})
	code, body := h.call(t, "GET", "/api/schedule?group=day&tz=0&days=3&start="+strconv.FormatInt(start, 10), "")
	days, _ := body["days"].([]any)
	if code != http.StatusOK || len(days) != 3 {
		t.Fatalf("%d %v", code, body)
	}
	for i, d := range days {
		if missing := d.(map[string]any)["missing"] == true; missing != (i == 1) {
			t.Errorf("day %d: missing %v", i, missing)
		}
	}
}

func TestAStudiosFirstPageCountsOnlyWhatItShows(t *testing.T) {
	h, _ := studioHarnessOf(t, func(int) (string, bool) {
		return `{"id":1,"title":{"romaji":"A"},"format":"TV","popularity":3,"type":"ANIME"},
			{"id":2,"title":{"romaji":"B"},"format":"TV","isAdult":true,"popularity":2,"type":"ANIME"},
			{"id":3,"title":{"romaji":"C"},"format":"TV","popularity":1,"type":"ANIME"},
			{"id":4,"title":{"romaji":"D"},"format":"TV","popularity":1,"type":"ANIME"},
			{"id":5,"title":{"romaji":"E"},"format":"TV","popularity":1,"type":"ANIME"},
			{"id":6,"title":{"romaji":"F"},"format":"TV","popularity":1,"type":"ANIME"}`, false
	})
	ids, first := browseIDs(t, h, "/api/browse?studio=9")
	until(t, "the whole list", func() bool { return h.server.studioWorks.have(9) })
	_, whole := browseIDs(t, h, "/api/browse?studio=9")
	if len(ids) != 5 || first["total"] != whole["total"] {
		t.Errorf("%d shows, %v counted at first and %v with the whole list", len(ids), first["total"], whole["total"])
	}
}

func TestStudioSearchReadsAccentsAndCurlyQuotes(t *testing.T) {
	h, _ := studioHarnessOf(t, func(int) (string, bool) {
		return `{"id":1,"title":{"romaji":"Pokémon"},"format":"TV","type":"ANIME"},
			{"id":2,"title":{"romaji":"Journey’s End, 2nd Season"},"format":"TV","type":"ANIME"},
			{"id":3,"title":{"romaji":"Shōjo","native":"ガールズ"},"format":"TV","type":"ANIME"}`, false
	})
	for typed, want := range map[string]string{
		"pokemon": "[1]", "POKÉMON": "[1]", "journey's": "[2]", "journey’s": "[2]", "2nd": "[2]", "shojo": "[3]", "ガールズ": "[3]", "カールス": "[]",
	} {
		if ids, _ := browseIDs(t, h, "/api/browse?studio=9&q="+url.QueryEscape(typed)); fmt.Sprint(ids) != want {
			t.Errorf("%q found %v, want %s", typed, ids, want)
		}
	}
}

func TestAStudioByTitleFollowsTheTitlesShown(t *testing.T) {
	works := `{"id":1,"title":{"romaji":"Shingeki no Kyojin","english":"Attack on Titan"},"format":"TV","type":"ANIME"},
		{"id":2,"title":{"romaji":"Bakuman"},"format":"TV","type":"ANIME"},
		{"id":3,"title":{"romaji":"Boku","english":"Zeta"},"format":"TV","type":"ANIME"}`
	for mode, want := range map[string]string{store.TitleEnglish: "[1 2 3]", store.TitleRomaji: "[2 3 1]"} {
		h, _ := studioHarnessOf(t, func(int) (string, bool) { return works, false })
		if err := h.store.SetSetting(t.Context(), "display.titles", mode); err != nil {
			t.Fatal(err)
		}
		for _, filter := range []string{"", "&formats=TV"} {
			if ids, _ := browseIDs(t, h, "/api/browse?studio=9&sort=title"+filter); mode == store.TitleEnglish || filter != "" {
				if fmt.Sprint(ids) != want {
					t.Errorf("%s titles%s: %v, want %s", mode, filter, ids, want)
				}
			}
		}
	}
}

func TestARefusedDuckDNSNameLeavesTheOldOne(t *testing.T) {
	answer := "KO"
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, answer) }))
	t.Cleanup(site.Close)
	was := certs.DuckUpdateURL
	certs.DuckUpdateURL = site.URL
	t.Cleanup(func() { certs.DuckUpdateURL = was })
	h := newHarness(t, config.Config{}, nil)
	notAFolder := filepath.Join(t.TempDir(), "certs")
	if err := os.WriteFile(notAFolder, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	source := certs.New(notAFolder, func() string { return "192.168.1.10" }, quiet)
	h.server.SetCerts(source)
	h.store.SetSettings(t.Context(), map[string]string{duckDomainSetting: "old.duckdns.org", duckTokenSetting: "good"})

	code, body := h.call(t, "POST", "/api/access/https", `{"domain":"new","token":"typo"}`)
	domain, _ := h.store.Setting(t.Context(), duckDomainSetting)
	token, _ := h.store.Setting(t.Context(), duckTokenSetting)
	if code != http.StatusBadRequest || !strings.Contains(fmt.Sprint(body["error"]), "nothing changed") || domain != "old.duckdns.org" || token != "good" {
		t.Errorf("%d %v; kept %q %q", code, body, domain, token)
	}
	for _, said := range []string{"OK", "Bad gateway"} {
		answer = said
		if !source.DuckAccepts(t.Context(), "new", "typo") {
			t.Errorf("%q counts as a refusal", said)
		}
	}
	site.Close()
	if !source.DuckAccepts(t.Context(), "new", "typo") {
		t.Error("no connection counts as a refusal")
	}
}

func TestAShowThatCouldNotBeRemovedIsSaidToBeStillThere(t *testing.T) {
	h := newHarness(t, config.Config{}, aniListDown)
	h.server.anilist.SetToken("tok")
	h.server.syncer = library.NewSync(h.store, h.server.anilist, quiet)
	seedList(t, h, map[int][2]any{7: {"CURRENT", 0}})
	if _, err := h.db.W.Exec(`UPDATE list_entry SET id = 70 WHERE anime_id = 7`); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "DELETE", "/api/status/7", ""); code != http.StatusBadGateway || body["error"] != "AniList isn't answering, so the show is still on your list. Try again later." {
		t.Errorf("AniList down: %d %v", code, body)
	}

	site := httptest.NewServer(http.NotFoundHandler())
	site.Close()
	client := mal.New(quiet, mal.WithAPI(site.URL), mal.WithOAuthBase(site.URL), mal.WithoutRateLimit())
	client.SetToken(mal.Token{Access: "acc", Expires: time.Now().Add(time.Hour)})
	h.server.syncer = library.NewSync(h.store, h.server.anilist, quiet).WithMAL(library.NewMALSync(h.store, client, quiet))
	if _, err := h.db.W.Exec(`UPDATE anime SET mal_id = 50 WHERE id = 7`); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "DELETE", "/api/status/7", ""); code != http.StatusBadGateway || body["error"] != "MyAnimeList isn't answering, so the show is still on your list. Try again later." {
		t.Errorf("MyAnimeList down: %d %v", code, body)
	}
}

func TestSettingsSayWhenTheNetworkPortIsTaken(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil)
	h.server.OnRebind(func(string) error { return nil })
	if err := h.store.SetSetting(t.Context(), lanSetting, "true"); err != nil {
		t.Fatal(err)
	}
	if _, body := h.call(t, "GET", "/api/access", ""); body["reachable"] != true || body["problem"] != nil {
		t.Fatalf("while it works: %v", body)
	}
	h.server.NetworkFailed()
	if _, body := h.call(t, "GET", "/api/access", ""); body["reachable"] != false || body["listening"] != "127.0.0.1:4321" ||
		!strings.Contains(fmt.Sprint(body["problem"]), "port 4321") {
		t.Errorf("after the port was taken: %v", body)
	}
	if code, body := h.call(t, "POST", "/api/access/network", `{"lan":true}`); code != http.StatusOK {
		t.Fatalf("%d %v", code, body)
	}
	if _, body := h.call(t, "GET", "/api/access", ""); body["reachable"] != true || body["problem"] != nil {
		t.Errorf("after turning it on again: %v", body)
	}
}

func twoEpisodeHarness(t *testing.T, engine http.HandlerFunc) *harness {
	t.Helper()
	srv := httptest.NewServer(engine)
	t.Cleanup(srv.Close)
	h := newHarness(t, config.Config{}, nil)
	client := torrent.NewClient(srv.URL)
	h.server.cache = library.NewCache(h.store, client, t.TempDir(), quiet)
	h.server.downloader = library.NewDownloader(h.store, library.NewPrefetcher(h.store, library.NewFinder(h.store, h.indexer, quiet), client, quiet),
		func(context.Context, int) score.Preferences { return score.Preferences{} }, quiet)
	episodes := 12
	if _, err := h.store.ImportList(t.Context(), []store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for i := range 2 {
		if err := h.store.RecordTorrent(t.Context(), store.TorrentRecord{InfoHash: heldHash, EngineID: 1, Name: "[Group] Show - 01-12 [1080p]", AnimeID: 1,
			EpKey: strconv.Itoa(i + 1), FileIndex: i, FilePath: strconv.Itoa(i+1) + ".mkv", TotalSize: 1 << 30}); err != nil {
			t.Fatal(err)
		}
	}
	return h
}

func TestAnEpisodeThatCouldNotBeRemovedKeepsItsPlaceInLine(t *testing.T) {
	var fail atomic.Bool
	fail.Store(true)
	h := twoEpisodeHarness(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodGet && r.URL.Path == "/torrents" {
			fmt.Fprintf(w, `{"torrents":[{"id":1,"info_hash":%q,"name":"pack"}]}`, heldHash)
			return
		}
		if fail.Load() {
			w.WriteHeader(http.StatusInternalServerError)
			return
		}
		io.WriteString(w, `{}`)
	})
	if _, err := h.store.Enqueue(t.Context(), 1, 1, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	h.server.downloader.SetUserPaused(library.FileKey(heldHash, 0), true)
	remove := func() int {
		code, _ := h.call(t, "DELETE", "/api/downloads/"+heldHash+"/files/0", "")
		return code
	}
	if code := remove(); code == http.StatusOK {
		t.Fatal("a failed removal was reported as done")
	}
	if keys, _ := queuedKeys(t, h); !slices.Contains(keys, "1") || !h.server.downloader.PausedByHand(library.FileKey(heldHash, 0)) {
		t.Errorf("after a failed removal the line is %v and the pause is %v", keys, h.server.downloader.PausedByHand(library.FileKey(heldHash, 0)))
	}
	fail.Store(false)
	if code := remove(); code != http.StatusOK {
		t.Fatalf("removing: %d", code)
	}
	if keys, _ := queuedKeys(t, h); slices.Contains(keys, "1") || !slices.Contains(keys, "2") {
		t.Errorf("after removing episode 1 the line is %v", keys)
	}
}

func TestPausingADownloadStopsItsWorkerAtOnce(t *testing.T) {
	var mu sync.Mutex
	h := twoEpisodeHarness(t, func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		defer mu.Unlock()
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/torrents":
			fmt.Fprintf(w, `{"torrents":[{"id":1,"info_hash":%q,"name":"pack"}]}`, heldHash)
		case strings.HasSuffix(r.URL.Path, "/stats/v1"):
			io.WriteString(w, `{"state":"live","total_bytes":2147483648,"progress_bytes":1000,"file_progress":[1000,0]}`)
		case r.Method == http.MethodGet && r.URL.Path == "/torrents/1":
			fmt.Fprintf(w, `{"info_hash":%q,"files":[{"name":"1.mkv","length":1073741824,"included":true},{"name":"2.mkv","length":1073741824,"included":false}]}`, heldHash)
		default:
			io.WriteString(w, `{}`)
		}
	})
	if _, err := h.store.Enqueue(t.Context(), 1, 1, []int{1}); err != nil {
		t.Fatal(err)
	}
	ctx, stop := context.WithCancel(t.Context())
	done := make(chan struct{})
	go func() {
		defer close(done)
		h.server.downloader.Run(ctx)
	}()
	defer func() {
		stop()
		<-done
	}()
	busy := func() bool { return h.server.downloader.Downloading(sessionID(1, 1)) }
	until(t, "the download to start", busy)
	time.Sleep(300 * time.Millisecond)
	if !busy() {
		t.Fatal("the download did not stay running")
	}
	if code, body := h.call(t, "POST", "/api/downloads/"+heldHash+"/pause", ""); code != http.StatusOK {
		t.Fatalf("%d %v", code, body)
	}
	for end := time.Now().Add(2 * time.Second); busy(); time.Sleep(10 * time.Millisecond) {
		if time.Now().After(end) {
			t.Fatal("the worker still runs two seconds after the pause")
		}
	}
	if keys, _ := queuedKeys(t, h); !slices.Contains(keys, "1") {
		t.Errorf("pausing took the episode out of the line: %v", keys)
	}
	if code, _ := h.call(t, "POST", "/api/downloads/"+heldHash+"/resume", ""); code != http.StatusOK {
		t.Fatalf("resume: %d", code)
	}
	until(t, "the download to start again", busy)
}
