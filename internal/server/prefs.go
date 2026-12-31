package server

import (
	"context"
	"encoding/json"
	"maps"
	"net/http"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/disk"
	"yoru/internal/library"
	"yoru/internal/score"
	"yoru/internal/sound"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

var allowed = map[string][]string{
	"playback.player":          store.Players,
	"playback.anime4k_mode":    store.Anime4KModes,
	"playback.anime4k_size":    store.Anime4KSizes,
	"audio.prefer":             store.AudioPrefs,
	"display.titles":           store.TitleModes,
	"display.theme":            store.Themes,
	"notify.releases":          {"sub", "dub", "both"},
	"cache.autodelete":         store.AutoDeletes,
	"playback.voice":           sound.Levels,
	"playback.boost":           sound.Levels,
	"downloads.while_watching": {"pause", "continue"},
	"downloads.on_mobile_data": {"wait", "continue"},
	"downloads.parallel":       {"1", "2", "3", "5"},
	"display.speed":            {"mbps", "mbs"},
	"quality.prefer":           {"best", "720p", "480p"},
	"quality.codec":            {"hevc", "av1", "any"},
	"downloads.upload":         {torrent.UploadWhileDownloading, torrent.UploadNever},
	"window.mode":              {"fullscreen", "maximized"},
	"window.on_close":          {"exit", "tray"},
	"quality.max_auto_bytes":   {"2147483648", "3221225472", "5368709120", "10737418240", "0"},
	"display.spoilers":         {store.SpoilersOff, store.SpoilersAfterNext, store.SpoilersUnwatched},
	"playback.still_watching":  {"0", "2", "3", "5"},
	"sync.progress_at":         {"0.8", "0.85", "0.9", "0.95", store.EndingThreshold},
	"subtitle.with_dub":        {"signs", "off", "same"},
	"subtitle.look":            {"outline", "yellow", "box", "yellow-box"},
	"playback.autoskip_op":     store.SkipValues,
	"playback.autoskip_ed":     store.SkipValues,
	"autodownload.wait_hours":  {"0", "1", "3", "6", "12"},
	"playback.smooth_rate":     {"auto", "high", "mid", "low"},
}

var hexColour = regexp.MustCompile(`^#[0-9a-f]{6}$`)

var numeric = map[string]bool{
	"cache.budget_bytes": true, "sync.poll_seconds": true, "cache.prefetch_count": true, "downloads.limit_bytes": true,
}

type valueRange struct {
	Min int64 `json:"min"`
	Max int64 `json:"max"`
	Off bool  `json:"off,omitempty"`
}

var numericRange = map[string]valueRange{
	"sync.poll_seconds":     {Min: store.SyncMinSeconds, Max: store.SyncMaxSeconds},
	"cache.budget_bytes":    {Min: 1 << 30, Max: 10 << 40},
	"downloads.limit_bytes": {Min: 125_000, Max: 1_250_000_000, Off: true},
}

func (s *Server) ranges() map[string]valueRange {
	out := maps.Clone(numericRange)
	if _, total, _, err := disk.Space(s.cfg.CacheDir); err == nil && total > 0 {
		c := out["cache.budget_bytes"]
		c.Max = max(min(c.Max, total), c.Min)
		out["cache.budget_bytes"] = c
	}
	return out
}

var listSettings = map[string]bool{
	"release.prefer_groups": true, "release.avoid_groups": true, "release.exclude_terms": true,
}

const listSettingMax = 4000

var homeLists = map[string]bool{"home.order": true, "home.folded": true}

func rowNames(value string) bool {
	var names []string
	if len(value) > listSettingMax || json.Unmarshal([]byte(value), &names) != nil || names == nil || len(names) > 60 {
		return false
	}
	return !slices.ContainsFunc(names, func(name string) bool { return name == "" || len(name) > 60 })
}

func isBool(def string) bool { return def == "true" || def == "false" }

func (s *Server) getPrefs(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.URL.Query().Get("anime"))

	prefs, err := s.store.Prefs(r.Context(), animeID)
	if err != nil {
		s.fail(w, "prefs", err)
		return
	}

	body := map[string]any{"effective": prefs.All(), "defaults": store.Defaults, "ranges": s.ranges()}
	if animeID != 0 {
		overrides, err := s.store.AnimePrefs(r.Context(), animeID)
		if err != nil {
			s.fail(w, "anime prefs", err)
			return
		}
		body["overrides"] = overrides
	}
	send(w, http.StatusOK, body)
}

func (s *Server) setPref(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int    `json:"animeId"`
		Key     string `json:"key"`
		Value   string `json:"value"`
	}
	if !decode(w, r, &body) {
		return
	}

	if _, known := store.Defaults[body.Key]; !known {
		send(w, http.StatusBadRequest, map[string]any{"error": "unknown setting " + body.Key})
		return
	}
	if hostSettings[body.Key] && !fromHost(r) {
		send(w, http.StatusForbidden, map[string]any{"error": "change this from the host machine"})
		return
	}
	if isBool(store.Defaults[body.Key]) {
		if body.Value != "" && body.Value != "true" && body.Value != "false" {
			send(w, http.StatusBadRequest, map[string]any{
				"error": "invalid value for " + body.Key, "allowed": []string{"true", "false"},
			})
			return
		}
	} else if valid, ok := allowed[body.Key]; ok && body.Value != "" && !slices.Contains(valid, body.Value) {
		send(w, http.StatusBadRequest, map[string]any{
			"error": "invalid value for " + body.Key, "allowed": valid,
		})
		return
	} else if numeric[body.Key] && body.Value != "" {
		n, err := strconv.ParseInt(body.Value, 10, 64)
		if err != nil {
			send(w, http.StatusBadRequest, map[string]any{"error": "invalid value for " + body.Key + ": a whole number"})
			return
		}
		if lim, ok := s.ranges()[body.Key]; ok && !(n == 0 && lim.Off) && (n < lim.Min || n > lim.Max) {
			send(w, http.StatusBadRequest, map[string]any{"error": "That value is out of range.", "min": lim.Min, "max": lim.Max})
			return
		}
	} else if body.Key == "display.accent" && body.Value != "" && !hexColour.MatchString(body.Value) {
		send(w, http.StatusBadRequest, map[string]any{"error": "invalid value for " + body.Key + ": a colour like #5865f2"})
		return
	} else if homeLists[body.Key] && body.Value != "" && !rowNames(body.Value) {
		send(w, http.StatusBadRequest, map[string]any{"error": "invalid value for " + body.Key + ": a list of row names"})
		return
	} else if listSettings[body.Key] && len(body.Value) > listSettingMax {
		send(w, http.StatusBadRequest, map[string]any{"error": "That list is too long."})
		return
	}

	var err error
	if body.AnimeID != 0 {
		err = s.store.SetAnimePref(r.Context(), body.AnimeID, body.Key, body.Value)
	} else {
		err = s.store.SetSetting(r.Context(), body.Key, body.Value)
	}
	if err != nil {
		s.fail(w, "set pref", err)
		return
	}
	if body.AnimeID == 0 && limitSettings[body.Key] {
		if err := s.applyLimits(context.WithoutCancel(r.Context())); err != nil {
			s.log.Error("apply limits", "err", err)
			send(w, http.StatusInternalServerError, map[string]any{"error": "Saved, but Yoru couldn't start using it. Choose it again."})
			return
		}
	}
	if body.AnimeID == 0 && body.Key == "cache.budget_bytes" && s.jobs != nil {
		time.AfterFunc(budgetSettle, func() { s.jobs.Trigger("cache-sweep") })
	}
	if body.AnimeID == 0 && body.Key == "downloads.parallel" {
		s.downloader.Wake()
	}
	if body.AnimeID == 0 && body.Key == "downloads.while_watching" && body.Value == "continue" {
		s.downloader.Proceed()
	}
	if body.AnimeID == 0 && body.Key == "downloads.on_mobile_data" {
		s.applyMobile(context.WithoutCancel(r.Context()))
	}
	if names, ok := retimes[body.Key]; ok && body.AnimeID == 0 && s.jobs != nil {
		s.jobs.Retime(names...)
	}
	if body.AnimeID == 0 && body.Key == "sync.auto" && body.Value == "true" && s.jobs != nil {
		for _, name := range retimes["sync.poll_seconds"] {
			s.jobs.Trigger(name)
		}
	}
	if s.jobs != nil && (body.Key == "autodownload.enabled" && body.Value == "true" || body.Key == "autodownload.wait_hours") {
		s.jobs.Trigger("release-watch")
	}
	rules := body.Key == "audio.prefer" || strings.HasPrefix(body.Key, "release.") || strings.HasPrefix(body.Key, "quality.")
	if rules {
		s.prefetch.PrefsChanged()
	}
	if s.watcher != nil {
		switch {
		case body.Key == "autodownload.enabled" && body.Value != "true":
			s.watcher.EndStoppedWaits(r.Context())
		case rules:
			s.watcher.RulesChanged()
		}
	}
	if s.cache != nil && (body.Key == "cache.autodelete" && body.Value != "off" || body.Key == "cache.autodelete_downloads" && body.Value == "true") {
		go func(animeID int) {
			ctx, cancel := detached(time.Minute)
			defer cancel()
			if _, err := s.cache.AutoDelete(ctx, animeID); err != nil {
				s.log.Warn("auto-delete watched", "anime", animeID, "err", err)
			}
		}(body.AnimeID)
	}
	if body.AnimeID == 0 && strings.HasPrefix(body.Key, "discord.") && s.presence != nil {
		if prefs, err := s.store.Prefs(r.Context(), 0); err == nil {
			s.presence.Apply(prefs)
		}
	}
	send(w, http.StatusOK, map[string]any{"ok": true})
}

var (
	retimes       = map[string][]string{"sync.poll_seconds": {"anilist-sync", "mal-sync"}}
	limitSettings = map[string]bool{"downloads.limit_bytes": true, "downloads.upload": true, "downloads.adapter": true}
	hostSettings  = map[string]bool{"downloads.adapter": true, "discord.enabled": true, "discord.everywhere": true,
		"power.awake_watching": true, "power.awake_downloading": true, "update.auto": true}
)

var budgetSettle = 10 * time.Second

func (s *Server) applyLimits(ctx context.Context) error {
	prefs, err := s.store.Prefs(ctx, 0)
	if err != nil {
		return err
	}
	if s.engine != nil {
		s.engine.SetLimits(library.TorrentLimits(prefs))
	}
	return nil
}

func (s *Server) setBookmark(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int `json:"animeId"`
		store.BookmarkPatch
	}
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<16)).Decode(&body); err != nil || body.AnimeID == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId is required"})
		return
	}
	if err := s.store.PatchBookmark(r.Context(), body.AnimeID, body.BookmarkPatch); err != nil {
		s.fail(w, "set bookmark", err)
		return
	}
	if body.Hidden != nil {
		s.forYouMu.Lock()
		s.forYou = forYouPicks{}
		s.forYouMu.Unlock()
	}
	send(w, http.StatusOK, map[string]any{"ok": true})
}

func (s *Server) notifications(w http.ResponseWriter, r *http.Request) {
	limit, _ := strconv.Atoi(r.URL.Query().Get("limit"))
	unread := r.URL.Query().Get("unread") == "true"

	last := s.store.NewestNotification(r.Context())
	items, err := s.store.Notifications(r.Context(), unread, limit)
	if err != nil {
		s.fail(w, "notifications", err)
		return
	}
	count, _ := s.store.UnreadCount(r.Context())
	checking := s.jobs != nil && s.jobs.Busy("release-watch", "airing-refresh")
	send(w, http.StatusOK, map[string]any{"items": s.withShows(r, items), "unread": count, "last": last, "checking": checking,
		"releases": s.store.ReleasesStamp(r.Context()) + "/" + s.store.ReadyStamp(r.Context()), "list": s.listMark(r.Context()), "files": s.store.FilesStamp(r.Context()),
		"alerts": s.store.AlertsStamp(r.Context())})
}

func (s *Server) markRead(w http.ResponseWriter, r *http.Request) {
	ids, ok := notificationIDs(w, r)
	if !ok {
		return
	}
	last, ok := notificationID(w, r, "through")
	if !ok {
		return
	}
	for _, id := range ids {
		mark := func() error { return s.store.MarkRead(r.Context(), id) }
		if id == 0 && last > 0 {
			mark = func() error { return s.store.MarkReadThrough(r.Context(), last) }
		}
		if err := mark(); err != nil {
			s.fail(w, "mark read", err)
			return
		}
	}
	send(w, http.StatusOK, map[string]any{"ok": true})
}

func notificationIDs(w http.ResponseWriter, r *http.Request) ([]int64, bool) {
	if !r.URL.Query().Has("id") {
		return []int64{0}, true
	}
	var ids []int64
	for raw := range strings.SplitSeq(r.URL.Query().Get("id"), ",") {
		id, err := strconv.ParseInt(raw, 10, 64)
		if err != nil || id <= 0 {
			send(w, http.StatusBadRequest, map[string]any{"error": "invalid id"})
			return nil, false
		}
		ids = append(ids, id)
	}
	return ids, true
}

func notificationID(w http.ResponseWriter, r *http.Request, name string) (int64, bool) {
	raw := r.URL.Query().Get(name)
	if raw == "" {
		return 0, true
	}
	id, err := strconv.ParseInt(raw, 10, 64)
	if err != nil || id <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "invalid id"})
		return 0, false
	}
	return id, true
}

func (s *Server) deleteNotification(w http.ResponseWriter, r *http.Request) {
	ids, ok := notificationIDs(w, r)
	if !ok {
		return
	}
	last, ok := notificationID(w, r, "through")
	if !ok {
		return
	}

	removed := 0
	for _, id := range ids {
		var n int
		var err error
		if id == 0 && last > 0 {
			n, err = s.store.DeleteNotificationsThrough(r.Context(), last)
		} else {
			n, err = s.store.DeleteNotification(r.Context(), id)
		}
		if err != nil {
			s.fail(w, "delete notification", err)
			return
		}
		removed += n
	}
	send(w, http.StatusOK, map[string]any{"removed": removed})
}

func (s *Server) setNotify(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.PathValue("id"))
	var body struct {
		On bool `json:"on"`
	}
	if id == 0 || !decode(w, r, &body) {
		if id == 0 {
			send(w, http.StatusBadRequest, map[string]any{"error": "a show is required"})
		}
		return
	}
	if err := s.store.SetNotify(r.Context(), id, body.On); err != nil {
		s.fail(w, "notify", err)
		return
	}
	if body.On {
		s.hydrateBriefly(id)
	}
	s.sendFollow(w, r, id, 0)
}

func (s *Server) wantEpisode(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.PathValue("id"))
	var body struct {
		Episode int `json:"episode"`
	}
	if id == 0 || !decode(w, r, &body) {
		if id == 0 {
			send(w, http.StatusBadRequest, map[string]any{"error": "a show is required"})
		}
		return
	}
	value, instead := "", 0
	if body.Episode > 0 {
		if was, err := s.store.FollowOf(r.Context(), id); err == nil && was.Wanted != body.Episode {
			instead = was.Wanted
		}
		value = strconv.Itoa(body.Episode)
		if err := s.store.EnsureAnime(r.Context(), id); err != nil {
			s.fail(w, "want episode", err)
			return
		}
		s.hydrateBriefly(id)
	}
	if err := s.store.SetAnimePref(r.Context(), id, "autodownload.want", value); err != nil {
		s.fail(w, "want episode", err)
		return
	}
	s.sendFollow(w, r, id, instead)
}

func (s *Server) sendFollow(w http.ResponseWriter, r *http.Request, id, instead int) {
	f, err := s.store.FollowOf(r.Context(), id)
	if err != nil {
		s.fail(w, "follow state", err)
		return
	}
	send(w, http.StatusOK, struct {
		store.FollowState
		Instead int `json:"instead,omitempty"`
	}{f, instead})
}

var hydrateWait = 2 * time.Second

func (s *Server) hydrateBriefly(id int) {
	done := make(chan struct{})
	go func() {
		defer close(done)
		ctx, cancel := detached(time.Minute)
		defer cancel()
		s.hydrate(ctx, []int{id})
	}()
	select {
	case <-done:
	case <-time.After(hydrateWait):
	}
}

func (s *Server) hydrate(ctx context.Context, ids []int) {
	if s.importer == nil {
		return
	}
	missing, err := s.store.Unhydrated(ctx, ids)
	if err != nil || len(missing) == 0 {
		return
	}
	if _, err := s.importer.Hydrate(ctx, missing); err != nil {
		s.log.Warn("hydrate anime", "count", len(missing), "err", err)
	}
}

func (s *Server) previewReleases(w http.ResponseWriter, r *http.Request) {
	if s.watcher == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "watcher unavailable"})
		return
	}
	rows, err := s.watcher.Preview(r.Context())
	if err != nil {
		s.fail(w, "preview auto-download", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"items": rows})
}

func (s *Server) releaseWaits(w http.ResponseWriter, r *http.Request) {
	waits, err := s.store.Waits(r.Context(), 0)
	if err != nil {
		s.fail(w, "release waits", err)
		return
	}
	type item struct {
		store.ReleaseWait
		Until int64  `json:"until"`
		Wants string `json:"wants"`
	}
	out := []item{}
	for _, x := range waits {
		prefs, err := s.store.Prefs(r.Context(), x.AnimeID)
		if err != nil {
			continue
		}
		hours := time.Duration(prefs.Int64("autodownload.wait_hours")) * time.Hour
		out = append(out, item{ReleaseWait: x, Until: x.FirstSeen.Add(hours).Unix(), Wants: score.Wanted(library.Preferences(prefs))})
	}
	send(w, http.StatusOK, map[string]any{"items": out})
}

func (s *Server) takeWaitingNow(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.PathValue("anime"))
	episode, _ := strconv.Atoi(r.PathValue("episode"))
	if animeID == 0 || episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "anime and episode are needed"})
		return
	}
	if _, err := s.store.Enqueue(r.Context(), animeID, 0, []int{episode}); err != nil {
		s.fail(w, "queue episode", err)
		return
	}
	if err := s.store.EndWait(r.Context(), animeID, episode); err != nil {
		s.fail(w, "end wait", err)
		return
	}
	s.downloader.Wake()
	send(w, http.StatusOK, map[string]any{"queued": true})
}
