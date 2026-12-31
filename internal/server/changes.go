package server

import (
	"context"
	"fmt"
	"maps"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/store"
)

const maxStatesAsked = 300

var (
	changesWait = 25 * time.Second
	changesTick = 2 * time.Second
)

const changesSettle = 100 * time.Millisecond

type changeWatch struct {
	mu   sync.Mutex
	at   time.Time
	next <-chan struct{}
	seen changeView
}

func (c *changeWatch) fresh() bool {
	select {
	case <-c.next:
		return false
	default:
		return time.Since(c.at) < changesTick/2
	}
}

type changeView struct {
	marks    map[string]string
	unread   int
	last     int64
	checking bool
	moving   bool
}

func (s *Server) changeNow(ctx context.Context) changeView {
	c := &s.changing
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.fresh() {
		return c.seen
	}
	st := s.store
	next := st.NextWrite()
	paused, finished := 0, 0
	view := changeView{last: st.NewestNotification(ctx)}
	view.checking = s.jobs != nil && s.jobs.Busy("release-watch", "airing-refresh")
	view.unread, _ = st.UnreadCount(ctx)
	if s.cache != nil {
		progress, _ := s.cache.Progress(ctx)
		for _, p := range progress {
			if p.Finished {
				finished++
			} else if p.Paused {
				paused++
			} else if p.Mbps > 0 {
				view.moving = true
			}
		}
	}
	downloads := fmt.Sprintf("%s/%d-%d-%t-%t-%t", st.DownloadsStamp(ctx), paused, finished,
		s.downloader.Paused(), s.downloader.Watching(), s.downloader.Metered())
	view.marks = map[string]string{
		"releases":  st.ReleasesStamp(ctx) + "/" + st.ReadyStamp(ctx),
		"list":      s.listMark(ctx),
		"files":     st.FilesStamp(ctx),
		"alerts":    st.AlertsStamp(ctx),
		"upNext":    st.UpNextStamp(ctx),
		"downloads": downloads,
		"settings":  st.PrefsStamp(ctx),
		"notes":     fmt.Sprintf("%d-%d", view.last, view.unread),
		"update":    s.updateMark(),
	}
	if ctx.Err() == nil {
		c.at, c.next, c.seen = time.Now(), next, view
	}
	return view
}

func (s *Server) listMark(ctx context.Context) string {
	return s.store.ListStamp(ctx) + "/" + s.store.DetailsStamp(ctx)
}

func (s *Server) updateMark() string {
	if s.updater == nil {
		return ""
	}
	st := s.updater.Status()
	latest := ""
	if st.Latest != nil {
		latest = st.Latest.Version
	}
	return fmt.Sprintf("%t-%s-%s-%s-%s", st.Available, latest, st.Stage, st.Staged, store.ArtVersion(st.Error))
}

func markOf(marks map[string]string) string {
	var all strings.Builder
	for _, name := range slices.Sorted(maps.Keys(marks)) {
		all.WriteString(name + "=" + marks[name] + "\n")
	}
	return deviceID(all.String())
}

func (s *Server) changes(w http.ResponseWriter, r *http.Request) {
	ctx, since, host := r.Context(), r.URL.Query().Get("since"), fromHost(r)
	late := time.NewTimer(changesWait)
	defer late.Stop()
	tick := time.NewTicker(changesTick)
	defer tick.Stop()
	for waiting := since != ""; ; {
		wrote := s.store.NextWrite()
		view := s.changeNow(ctx)
		if ctx.Err() != nil {
			send(w, http.StatusServiceUnavailable, map[string]any{"error": "Yoru is closing."})
			return
		}
		marks := maps.Clone(view.marks)
		if host {
			marks["devices"] = s.store.DevicesStamp(ctx)
		}
		mark := markOf(marks)
		if !waiting || mark != since {
			send(w, http.StatusOK, map[string]any{"mark": mark, "marks": marks, "unread": view.unread, "last": view.last,
				"checking": view.checking, "moving": view.moving})
			return
		}
		select {
		case <-ctx.Done():
		case <-late.C:
			waiting = false
		case <-tick.C:
		case <-wrote:
			select {
			case <-ctx.Done():
			case <-time.After(changesSettle):
			}
		}
	}
}

func (s *Server) wholeLibrary(w http.ResponseWriter, r *http.Request) {
	items, err := s.store.WholeLibrary(r.Context())
	if err != nil {
		s.fail(w, "whole library", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"items": items, "total": len(items)})
}

func (s *Server) episodeStates(w http.ResponseWriter, r *http.Request) {
	asked := csv(r.URL.Query().Get("of"))
	if len(asked) == 0 || len(asked) > maxStatesAsked {
		send(w, http.StatusBadRequest, map[string]any{"error": "of is a list of show:episode", "max": maxStatesAsked})
		return
	}
	refs := make([][2]int, len(asked))
	for i, one := range asked {
		show, episode, _ := strings.Cut(one, ":")
		id, err := strconv.Atoi(show)
		number, errNumber := strconv.Atoi(episode)
		if err != nil || errNumber != nil || id == 0 || number <= 0 {
			send(w, http.StatusBadRequest, map[string]any{"error": "of is a list of show:episode", "max": maxStatesAsked})
			return
		}
		refs[i] = [2]int{id, number}
	}
	states, err := s.store.EpisodeStates(r.Context(), refs)
	if err != nil {
		s.fail(w, "episode states", err)
		return
	}
	out := make(map[string]string, len(refs))
	for ref, state := range states {
		out[fmt.Sprintf("%d:%d", ref[0], ref[1])] = state
	}
	send(w, http.StatusOK, map[string]any{"states": out})
}

func (s *Server) markStates(ctx context.Context, id int, eps []store.EpisodeRow) error {
	refs := make([][2]int, len(eps))
	for i, e := range eps {
		refs[i] = [2]int{id, e.Number}
	}
	states, err := s.store.EpisodeStates(ctx, refs)
	if err != nil {
		return err
	}
	for i := range eps {
		eps[i].State = states[refs[i]]
	}
	return nil
}
