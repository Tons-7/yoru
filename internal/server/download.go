package server

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/config"
	"yoru/internal/disk"
	"yoru/internal/library"
	"yoru/internal/parse"
	"yoru/internal/store"
)

func detached(d time.Duration) (context.Context, context.CancelFunc) {
	return context.WithTimeout(context.Background(), d)
}

func (s *Server) download(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int `json:"animeId"`
		Episode int `json:"episode"`
		Season  int `json:"season"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 || body.Episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and episode are required"})
		return
	}
	if s.prefetch == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}

	if _, _, err := s.enqueueAsked(r.Context(), body.AnimeID, body.Season, []int{body.Episode}); err != nil {
		s.fail(w, "queue download", err)
		return
	}
	s.downloader.Wake()

	send(w, http.StatusAccepted, map[string]any{
		"queued": true, "animeId": body.AnimeID, "episode": body.Episode,
	})
}

func (s *Server) enqueueAsked(ctx context.Context, animeID, season int, episodes []int) (queued int, added []int, err error) {
	if added, err = s.store.EnqueueNew(ctx, animeID, season, episodes); err != nil {
		return 0, nil, err
	}
	queued = len(added)
	for _, episode := range episodes {
		resumed, err := s.downloader.PauseEpisode(ctx, animeID, strconv.Itoa(episode), false)
		if err != nil {
			return queued, added, err
		}
		if resumed {
			queued++
		}
	}
	return queued, added, nil
}

func (s *Server) downloadRelease(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID  int    `json:"animeId"`
		Episode  int    `json:"episode"`
		Season   int    `json:"season"`
		InfoHash string `json:"infoHash"`
		Title    string `json:"title"`
		InLine   bool   `json:"inLine"`
	}
	if !decode(w, r, &body) {
		return
	}
	hash := strings.ToLower(strings.TrimSpace(body.InfoHash))
	if body.AnimeID == 0 || body.Episode <= 0 || !releaseHash.MatchString(hash) {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId, episode and infoHash are required"})
		return
	}
	if s.prefetch == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}
	if s.streams != nil {
		if _, live := s.streams.Episode(sessionID(body.AnimeID, body.Episode)); live {
			send(w, http.StatusConflict, map[string]any{"error": "this episode is playing; choose its release from the player"})
			return
		}
	}

	ctx := r.Context()
	epKey := strconv.Itoa(body.Episode)
	if err := s.store.EnqueueRelease(ctx, body.AnimeID, body.Season, body.Episode, hash, strings.TrimSpace(body.Title)); err != nil {
		s.fail(w, "queue download", err)
		return
	}
	moved := body.InLine
	if !moved {
		var err error
		if moved, err = s.downloader.Restart(ctx, body.AnimeID, epKey); err != nil {
			s.fail(w, "restart download", err)
			return
		}
	}
	if !moved {
		if err := s.store.EnqueueRelease(ctx, body.AnimeID, body.Season, body.Episode, hash, strings.TrimSpace(body.Title)); err != nil {
			s.fail(w, "queue download", err)
			return
		}
	}
	s.downloader.Wake()
	send(w, http.StatusAccepted, map[string]any{"queued": true, "animeId": body.AnimeID, "episode": body.Episode, "infoHash": hash})
}

func (s *Server) downloadEpisodes(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID  int   `json:"animeId"`
		Season   int   `json:"season"`
		Episodes []int `json:"episodes"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 || len(body.Episodes) == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and episodes are required"})
		return
	}
	if s.prefetch == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}

	seen := map[int]bool{}
	episodes := make([]int, 0, len(body.Episodes))
	for _, e := range body.Episodes {
		if e > 0 && !seen[e] {
			seen[e] = true
			episodes = append(episodes, e)
		}
	}
	if len(episodes) == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "no valid episodes"})
		return
	}

	queued, added, err := s.enqueueAsked(r.Context(), body.AnimeID, body.Season, episodes)
	if err != nil {
		s.fail(w, "queue downloads", err)
		return
	}
	s.downloader.Wake()

	send(w, http.StatusAccepted, map[string]any{"queued": queued, "added": added, "animeId": body.AnimeID})
}

func (s *Server) cancelDownloadAll(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.PathValue("anime"))
	if animeID == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "anime id is required"})
		return
	}

	episodes := r.URL.Query()["episode"]
	if len(episodes) == 0 {
		episodes = []string{""}
	}
	ctx, removed := context.WithoutCancel(r.Context()), 0
	for _, epKey := range episodes {
		n, err := s.downloader.Cancel(ctx, animeID, epKey)
		if err != nil {
			s.fail(w, "cancel downloads", err)
			return
		}
		removed += n
	}
	send(w, http.StatusOK, map[string]any{"cancelled": removed})
}

func (s *Server) downloadQueue(w http.ResponseWriter, r *http.Request) {
	items, err := s.store.QueuedDownloads(r.Context())
	if err != nil {
		s.fail(w, "download queue", err)
		return
	}
	s.downloader.NameFound(items)

	waiting, inLine := map[int]int{}, false
	for _, q := range items {
		if q.State != "failed" {
			waiting[q.AnimeID]++
		}
		inLine = inLine || q.State == "pending"
	}
	later, err := s.store.LaterDownloads(r.Context())
	if err != nil {
		s.fail(w, "planned downloads", err)
		return
	}
	out := map[string]any{"items": items, "waiting": waiting, "later": later, "paused": s.downloader.Paused(),
		"watching": s.downloader.Watching(), "mobile": s.downloader.Metered()}
	if free, drive := s.downloader.Short(); free > 0 && inLine {
		out["short"] = map[string]any{"freeBytes": free, "drive": drive, "needBytes": library.MinFree}
	}
	send(w, http.StatusOK, out)
}

func (s *Server) downloadEpisodeFacts(w http.ResponseWriter, r *http.Request) {
	shows, err := s.store.DownloadEpisodes(r.Context())
	if err != nil {
		s.fail(w, "download episodes", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"shows": shows})
}

func (s *Server) proceedQueue(w http.ResponseWriter, r *http.Request) {
	s.downloader.Proceed()
	send(w, http.StatusOK, map[string]any{"watching": s.downloader.Watching()})
}

func (s *Server) setMobile(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Mobile bool `json:"mobile"`
	}
	if !decode(w, r, &body) {
		return
	}
	s.onMobile.Store(body.Mobile)
	s.applyMobile(context.WithoutCancel(r.Context()))
	send(w, http.StatusOK, map[string]any{"mobile": s.downloader.Metered()})
}

func (s *Server) applyMobile(ctx context.Context) {
	prefs, err := s.store.Prefs(ctx, 0)
	waits := err != nil || prefs.String("downloads.on_mobile_data") != "continue"
	s.downloader.SetMetered(ctx, waits && s.onMobile.Load())
}

func (s *Server) pauseQueue(w http.ResponseWriter, r *http.Request) { s.setQueuePaused(w, r, true) }

func (s *Server) resumeQueue(w http.ResponseWriter, r *http.Request) { s.setQueuePaused(w, r, false) }

func (s *Server) setQueuePaused(w http.ResponseWriter, r *http.Request, paused bool) {
	if err := s.downloader.SetPaused(r.Context(), paused); err != nil {
		s.fail(w, "pause download queue", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"paused": paused})
}

func (s *Server) prioritiseQueued(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int    `json:"animeId"`
		EpKey   string `json:"epKey"`
	}
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<16)).Decode(&body); err != nil || body.AnimeID == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and epKey are required"})
		return
	}

	moved, err := s.downloader.Now(r.Context(), body.AnimeID, body.EpKey)
	if err != nil {
		s.fail(w, "prioritise download", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"moved": moved})
}

func (s *Server) downloads(w http.ResponseWriter, r *http.Request) {
	if s.cache == nil {
		send(w, http.StatusOK, map[string]any{"items": []any{}})
		return
	}

	items, err := s.store.DownloadStatus(r.Context())
	if err != nil {
		s.fail(w, "downloads", err)
		return
	}
	for i := range items {
		rel := parse.Parse(items[i].Name)
		items[i].Group, items[i].Resolution, items[i].Codec = rel.Group, rel.Resolution, rel.Codec
	}
	parts, err := s.store.DownloadParts(r.Context())
	if err != nil {
		s.log.Warn("download parts", "err", err)
	}

	live, err := s.cache.Progress(r.Context())
	if err != nil {
		s.log.Warn("download progress", "err", err)
	} else {
		for i := range items {
			p, ok := live[strings.ToLower(items[i].InfoHash)]
			if !ok {
				continue
			}
			if items[i].Warning = p.Warning; p.Warning != "" {
				if free, drive, err := disk.Free(s.cfg.CacheDir); err == nil {
					items[i].FreeBytes, items[i].Drive = &free, drive
				}
			}
			items[i].OnDisk = p.Bytes
			items[i].Paused = p.Paused
			items[i].Checking = p.Checking
			items[i].Mbps = p.Mbps
			items[i].Peers = p.Peers
			if p.Total > 0 {
				items[i].TotalSize = p.Total
				items[i].Percent = float64(p.Bytes) / float64(p.Total) * 100
			}
			if p.Finished {
				items[i].Percent = 100
			}
		}
	}

	adapter := s.waitsFor()
	away := err != nil || adapter != ""

	out := make([]downloadItem, len(items))
	for i, d := range items {
		hash := strings.ToLower(d.InfoHash)
		waiting := false
		if away {
			if d.Whole {
				d.Percent = 100
			}
			if waiting = d.Percent < 100; waiting {
				d.Paused, d.Checking, d.Mbps, d.Peers = true, false, 0, 0
			}
		}
		out[i] = downloadItem{Download: d, BitDepth: parse.Parse(d.Name).BitDepth, Files: len(live[hash].Files), Waiting: waiting,
			Lead: live[hash].Lead, Parts: liveParts(parts[hash], live[hash].Files, live[hash].Included, d.Percent >= 100)}
	}
	answer := map[string]any{"items": out, "count": len(out)}
	if away {
		engine := map[string]string{}
		if adapter != "" {
			engine["adapter"] = adapter
		}
		answer["engine"] = engine
	}
	send(w, http.StatusOK, answer)
}

func (s *Server) pauseFile(w http.ResponseWriter, r *http.Request)  { s.setFilePaused(w, r, true) }
func (s *Server) resumeFile(w http.ResponseWriter, r *http.Request) { s.setFilePaused(w, r, false) }

func (s *Server) setFilePaused(w http.ResponseWriter, r *http.Request, paused bool) {
	hash := strings.ToLower(r.PathValue("hash"))
	index, err := strconv.Atoi(r.PathValue("index"))
	if hash == "" || err != nil {
		send(w, http.StatusBadRequest, map[string]any{"error": "info hash and file index are required"})
		return
	}
	if s.cache == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}
	ctx := r.Context()
	key := library.FileKey(hash, index)
	if paused {
		if err := s.cache.PauseFile(ctx, hash, index, true); err != nil {
			s.removeFailed(w, "pause episode", err)
			return
		}
		s.downloader.SetUserPaused(key, true)
		if _, err := s.store.SetReleaseQueuedPaused(ctx, hash, index, true); err != nil {
			s.log.Warn("keep a paused episode in line", "err", err)
		}
		episodes, _ := s.store.ReleaseEpisodes(ctx, hash, index)
		for _, e := range episodes {
			s.downloader.StopEpisode(e.AnimeID, e.EpKey)
		}
		send(w, http.StatusOK, map[string]any{"infoHash": hash, "fileIndex": index, "paused": true})
		return
	}

	if s.downloader.PausedByHand(hash) {
		parts, _ := s.store.DownloadParts(ctx)
		for _, p := range parts[hash] {
			if p.FileIndex == index || p.Complete {
				continue
			}
			if err := s.cache.PauseFile(ctx, hash, p.FileIndex, true); err != nil {
				s.log.Warn("pause the rest of a pack", "err", err)
			}
			s.downloader.SetUserPaused(library.FileKey(hash, p.FileIndex), true)
		}
		s.downloader.SetUserPaused(hash, false)
	}
	s.holdRest(ctx, hash, index)
	s.downloader.SetUserPaused(key, false)
	inLine, err := s.store.SetReleaseQueuedPaused(ctx, hash, index, false)
	if err != nil {
		s.fail(w, "resume episode", err)
		return
	}
	if inLine == 0 {
		if err := s.cache.PauseFile(ctx, hash, index, false); err != nil {
			s.removeFailed(w, "resume episode", err)
			return
		}
		if err := s.store.SetHandResumed(ctx, hash, true); err != nil {
			s.log.Debug("remember a hand resume", "err", err)
		}
		if err := s.cache.Resume(ctx, hash); err != nil {
			s.log.Warn("resume the pack", "err", err)
		}
	}
	s.keepReadied(ctx, hash, index)
	s.downloader.Wake()
	send(w, http.StatusOK, map[string]any{"infoHash": hash, "fileIndex": index, "paused": false, "inLine": inLine})
}

func (s *Server) holdRest(ctx context.Context, hash string, index int) {
	live, err := s.cache.Progress(ctx)
	if err != nil || !live[hash].Paused {
		return
	}
	queue, err := s.store.QueuedDownloads(ctx)
	if err != nil {
		s.log.Warn("hold the rest of a stopped pack", "err", err)
		return
	}
	parts, err := s.store.DownloadParts(ctx)
	if err != nil {
		s.log.Warn("hold the rest of a stopped pack", "err", err)
		return
	}
	for _, p := range parts[hash] {
		starting := slices.ContainsFunc(queue, func(q store.QueuedDownload) bool {
			return q.State == "active" && p.Holds(q.AnimeID, q.EpKey)
		})
		if p.FileIndex < 0 || p.FileIndex == index || p.Complete || p.Pinned || starting {
			continue
		}
		if err := s.cache.PauseFile(ctx, hash, p.FileIndex, true); err != nil {
			s.log.Warn("hold the rest of a stopped pack", "err", err)
		}
	}
}

func (s *Server) removeFile(w http.ResponseWriter, r *http.Request) {
	hash := strings.ToLower(r.PathValue("hash"))
	index, err := strconv.Atoi(r.PathValue("index"))
	if hash == "" || err != nil {
		send(w, http.StatusBadRequest, map[string]any{"error": "info hash and file index are required"})
		return
	}
	if s.cache == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}
	if s.cache.FilePlaying(r.Context(), hash, index) {
		send(w, http.StatusConflict, map[string]any{"error": "That episode is playing right now."})
		return
	}
	ctx := context.WithoutCancel(r.Context())
	episodes, _ := s.store.ReleaseEpisodes(ctx, hash, index)
	freed, err := s.cache.RemoveFile(ctx, hash, index)
	if err != nil {
		s.removeFailed(w, "remove episode", err)
		return
	}
	s.downloader.Forget(ctx, hash, index, episodes)
	s.downloader.PruneHandPaused(ctx)
	send(w, http.StatusOK, map[string]any{"removed": hash, "fileIndex": index, "freedBytes": freed})
}

func (s *Server) removeFailed(w http.ResponseWriter, op string, err error) {
	switch {
	case errors.Is(err, library.ErrGone), errors.Is(err, library.ErrNotHeld):
		send(w, http.StatusNotFound, map[string]any{"error": err.Error()})
	case errors.Is(err, library.ErrPlaying):
		send(w, http.StatusConflict, map[string]any{"error": err.Error()})
	case s.cache.Away():
		send(w, http.StatusServiceUnavailable, map[string]any{"error": episodesAway})
	default:
		s.fail(w, op, err)
	}
}

const episodesAway = "The episodes folder isn't there right now. Connect its drive and try again. If you deleted or moved the folder, restart Yoru."

type downloadItem struct {
	store.Download
	BitDepth int                  `json:"bitDepth,omitempty"`
	Files    int                  `json:"files,omitempty"`
	Waiting  bool                 `json:"waiting,omitempty"`
	Lead     *int                 `json:"lead,omitempty"`
	Parts    []store.DownloadPart `json:"parts"`
}

func liveParts(parts []store.DownloadPart, files []int64, included []bool, finished bool) []store.DownloadPart {
	out := make([]store.DownloadPart, len(parts))
	for i, p := range parts {
		p.Paused = p.FileIndex >= 0 && p.FileIndex < len(included) && !included[p.FileIndex]
		switch {
		case p.Complete || (finished && !p.Paused):
			p.Done, p.Complete = p.Size, true
		case p.FileIndex >= 0 && p.FileIndex < len(files):
			p.Done = min(files[p.FileIndex], p.Size)
			p.Complete = p.Size > 0 && p.Done >= p.Size
		}
		p.Paused = p.Paused && !p.Complete
		out[i] = p
	}
	return out
}

func (s *Server) packScope(ctx context.Context, animeID int) library.PackView {
	if s.finder == nil {
		return library.PackView{}
	}
	return s.finder.PackView(ctx, animeID)
}

func (s *Server) betterCopies(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.URL.Query().Get("anime"))
	offers, err := library.BetterCopies(r.Context(), s.store, s.packScope, animeID)
	if err != nil {
		s.fail(w, "better copies", err)
		return
	}
	if offers == nil {
		offers = []library.BetterCopy{}
	}
	send(w, http.StatusOK, map[string]any{"items": offers})
}

func (s *Server) replaceWithBetter(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.PathValue("anime"))
	var body struct {
		InfoHash string   `json:"infoHash"`
		Episodes []string `json:"episodes"`
	}
	if !decode(w, r, &body) {
		return
	}
	episodes, err := library.ReplaceWithBetter(r.Context(), s.store, s.packScope, animeID, body.InfoHash, body.Episodes...)
	if err != nil {
		send(w, http.StatusConflict, map[string]any{"error": err.Error()})
		return
	}
	s.downloader.Switch(r.Context(), animeID, episodes, func(key string) bool {
		n, _ := strconv.Atoi(key)
		if s.streams == nil {
			return false
		}
		_, live := s.streams.Episode(sessionID(animeID, n))
		return live
	})
	send(w, http.StatusOK, map[string]any{"queued": len(episodes)})
}

func (s *Server) dismissBetter(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.PathValue("anime"))
	var body struct {
		InfoHash string `json:"infoHash"`
	}
	if !decode(w, r, &body) {
		return
	}
	if err := library.DismissBetter(r.Context(), s.store, s.packScope, animeID, body.InfoHash); err != nil {
		s.fail(w, "dismiss better copy", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"dismissed": true})
}

func (s *Server) removeDownload(w http.ResponseWriter, r *http.Request) {
	hash := strings.ToLower(r.PathValue("hash"))
	if hash == "" {
		send(w, http.StatusBadRequest, map[string]any{"error": "info hash is required"})
		return
	}
	if s.cache == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}

	ctx := context.WithoutCancel(r.Context())
	episodes, _ := s.store.ReleaseEpisodes(ctx, hash, -1)
	_ = s.store.SetHandResumed(ctx, hash, false)
	freed, err := s.cache.Remove(ctx, hash)
	if err != nil {
		if errors.Is(err, library.ErrNotDeleted) {
			s.downloader.Forget(ctx, hash, -1, episodes)
		}
		s.removeFailed(w, "remove download", err)
		return
	}
	s.downloader.Forget(ctx, hash, -1, episodes)
	send(w, http.StatusOK, map[string]any{"removed": hash, "freedBytes": freed})
}

func (s *Server) pauseDownload(w http.ResponseWriter, r *http.Request) {
	s.setDownloadRunning(w, r, false)
}

func (s *Server) resumeDownload(w http.ResponseWriter, r *http.Request) {
	s.setDownloadRunning(w, r, true)
}

func (s *Server) setDownloadRunning(w http.ResponseWriter, r *http.Request, run bool) {
	hash := strings.ToLower(r.PathValue("hash"))
	if hash == "" {
		send(w, http.StatusBadRequest, map[string]any{"error": "info hash is required"})
		return
	}
	if s.cache == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}

	ctx := r.Context()
	if !run {
		s.log.Info("download paused from the downloads list", "hash", hash)
		s.downloader.SetUserPaused(hash, true)
		if err := s.cache.Pause(ctx, hash); err != nil {
			s.downloader.SetUserPaused(hash, false)
			s.removeFailed(w, "pause download", err)
			return
		}
		if _, err := s.store.SetReleaseQueuedPaused(ctx, hash, -1, true); err != nil {
			s.log.Warn("keep paused episodes in line", "err", err)
		}
		episodes, _ := s.store.ReleaseEpisodes(ctx, hash, -1)
		for _, e := range episodes {
			if rec, ok, err := s.store.TorrentForEpisode(ctx, e.AnimeID, e.EpKey); err == nil && ok && strings.EqualFold(rec.InfoHash, hash) {
				s.downloader.StopEpisode(e.AnimeID, e.EpKey)
			}
		}
		send(w, http.StatusOK, map[string]any{"paused": true})
		return
	}
	s.downloader.SetUserPaused(hash, false)
	inLine, err := s.store.SetReleaseQueuedPaused(ctx, hash, -1, false)
	if err != nil {
		s.fail(w, "resume download", err)
		return
	}
	if inLine == 0 {
		if err := s.store.SetHandResumed(ctx, hash, true); err != nil {
			s.log.Debug("remember a hand resume", "err", err)
		}
		if err := s.cache.Resume(ctx, hash); err != nil {
			s.removeFailed(w, "resume download", err)
			return
		}
	}
	s.keepReadied(ctx, hash, -1)
	s.downloader.Wake()
	send(w, http.StatusOK, map[string]any{"paused": false, "inLine": inLine})
}

func (s *Server) keepReadied(ctx context.Context, hash string, index int) {
	if err := errors.Join(s.store.ClearReadied(ctx, hash), s.store.ClearFileReadied(ctx, hash, index)); err != nil {
		s.log.Warn("keep a download that was readied ahead", "hash", hash, "err", err)
	}
}

func (s *Server) arrangeQueued(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int    `json:"animeId"`
		EpKey   string `json:"epKey"`
		Action  string `json:"action"`
		Target  struct {
			AnimeID int    `json:"animeId"`
			EpKey   string `json:"epKey"`
		} `json:"target"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 || body.EpKey == "" {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and epKey are required"})
		return
	}
	var done bool
	var err error
	switch body.Action {
	case "up", "down", "top", "bottom":
		done, err = s.downloader.Move(r.Context(), body.AnimeID, body.EpKey, body.Action)
	case "before", "after":
		if body.Target.AnimeID == 0 || body.Target.EpKey == "" {
			send(w, http.StatusBadRequest, map[string]any{"error": "a target episode is required"})
			return
		}
		done, err = s.downloader.MoveNear(r.Context(), body.AnimeID, body.EpKey, body.Target.AnimeID, body.Target.EpKey, body.Action == "after")
	case "pause", "resume":
		done, err = s.downloader.PauseEpisode(r.Context(), body.AnimeID, body.EpKey, body.Action == "pause")
	default:
		send(w, http.StatusBadRequest, map[string]any{"error": "action is up, down, top, bottom, before, after, pause or resume"})
		return
	}
	if err != nil {
		s.fail(w, "arrange queue", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"done": done})
}

func (s *Server) keepDownload(w http.ResponseWriter, r *http.Request) {
	s.setDownloadKept(w, r, true)
}

func (s *Server) unkeepDownload(w http.ResponseWriter, r *http.Request) {
	s.setDownloadKept(w, r, false)
}

func (s *Server) setDownloadKept(w http.ResponseWriter, r *http.Request, kept bool) {
	hash := strings.ToLower(r.PathValue("hash"))
	if hash == "" {
		send(w, http.StatusBadRequest, map[string]any{"error": "info hash is required"})
		return
	}
	if s.cache == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}
	if err := s.cache.Keep(r.Context(), hash, kept); err != nil {
		s.removeFailed(w, "keep download", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"infoHash": hash, "kept": kept})
}

func (s *Server) downloadFiles(w http.ResponseWriter, r *http.Request) {
	hash := strings.ToLower(r.PathValue("hash"))
	files, err := s.store.DownloadFiles(r.Context(), hash)
	if err != nil {
		s.fail(w, "download files", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"items": files})
}

func (s *Server) keepFile(w http.ResponseWriter, r *http.Request) { s.setFileKept(w, r, true) }

func (s *Server) unkeepFile(w http.ResponseWriter, r *http.Request) { s.setFileKept(w, r, false) }

func (s *Server) setFileKept(w http.ResponseWriter, r *http.Request, kept bool) {
	hash := strings.ToLower(r.PathValue("hash"))
	index, err := strconv.Atoi(r.PathValue("index"))
	if hash == "" || err != nil {
		send(w, http.StatusBadRequest, map[string]any{"error": "info hash and file index are required"})
		return
	}
	found, err := s.store.KeepFile(r.Context(), hash, index, kept)
	if err != nil {
		s.fail(w, "keep file", err)
		return
	}
	if !found {
		send(w, http.StatusNotFound, map[string]any{"error": library.ErrGone.Error()})
		return
	}
	send(w, http.StatusOK, map[string]any{"infoHash": hash, "fileIndex": index, "kept": kept})
}

func (s *Server) clearDownloads(w http.ResponseWriter, r *http.Request) {
	if s.cache == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}

	ctx, cancel := detached(15 * time.Minute)
	defer cancel()
	removed, freed, failed, err := s.cache.Clear(ctx, r.URL.Query().Get("scope") == "completed")
	if err != nil {
		s.removeFailed(w, "clear downloads", err)
		return
	}
	s.downloader.PruneHandPaused(ctx)
	if removed == 0 && failed > 0 {
		send(w, http.StatusBadGateway, map[string]any{"error": s.nothingCleared(), "failed": failed})
		return
	}
	out := map[string]any{"removed": removed, "freedBytes": freed}
	if failed > 0 {
		out["failed"] = failed
	}
	send(w, http.StatusOK, out)
}

func (s *Server) nothingCleared() string {
	if adapter := s.waitsFor(); adapter != "" {
		return "Nothing was deleted, because torrents are waiting for " + adapter + ". Connect it, then try again."
	}
	return "Nothing was deleted, because the torrent engine didn't answer. Try again in a minute."
}

func (s *Server) waitsFor() string {
	if s.engine == nil {
		return ""
	}
	if n := s.engine.Network(); n.Waiting {
		return n.Adapter
	}
	return ""
}

func (s *Server) revealDownload(w http.ResponseWriter, r *http.Request) {
	if s.cache == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "downloads aren't available"})
		return
	}
	path, ok, err := s.cache.Locate(r.Context(), strings.ToLower(r.PathValue("hash")))
	if err != nil {
		s.fail(w, "find download", err)
		return
	}
	if !ok {
		send(w, http.StatusNotFound, map[string]any{"error": "The files aren't on this " + config.Machine() + " any more."})
		return
	}
	if err := config.Reveal(path); err != nil {
		s.fail(w, "show in folder", err)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}
