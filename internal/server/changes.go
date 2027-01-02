package server

import (
	"context"
	"fmt"
	"maps"
	"net/http"
	"slices"
	"strings"
	"sync"
	"time"

	"yoru/internal/library"
	"yoru/internal/store"
)

var (
	changesWait = 25 * time.Second
	changesTick = 2 * time.Second
	changesIdle = 15 * time.Second
)

const changesSettle = 100 * time.Millisecond

type changeWatch struct {
	mu      sync.Mutex
	at      time.Time
	next    <-chan struct{}
	engine  uint64
	settled bool
	read    time.Time
	seen    changeView
}

func (c *changeWatch) wrote() bool {
	select {
	case <-c.next:
		return true
	default:
		return false
	}
}

func (c *changeWatch) fresh() bool {
	return !c.wrote() && time.Since(c.at) < changesTick/2
}

type changeView struct {
	storedView
	torrentsView
	marks    map[string]string
	checking bool
}

type storedView struct {
	stamps  map[string]string
	devices string
	unread  int
	last    int64
}

type torrentsView struct {
	paused, finished int
	moving, busy     bool
}

func (s *Server) storedNow(ctx context.Context) storedView {
	st := s.store
	view := storedView{last: st.NewestNotification(ctx), devices: st.DevicesStamp(ctx)}
	view.unread, _ = st.UnreadCount(ctx)
	view.stamps = map[string]string{
		"releases":  st.ReleasesStamp(ctx) + "/" + st.ReadyStamp(ctx),
		"list":      s.listMark(ctx),
		"files":     st.FilesStamp(ctx),
		"alerts":    st.AlertsStamp(ctx),
		"upNext":    st.UpNextStamp(ctx),
		"downloads": st.DownloadsStamp(ctx),
		"settings":  st.PrefsStamp(ctx),
		"accounts":  s.accountsMark(ctx),
		"notes":     fmt.Sprintf("%d-%d", view.last, view.unread),
	}
	return view
}

func (s *Server) torrentsNow(ctx context.Context) torrentsView {
	progress, err := s.cache.Progress(ctx)
	view := torrentsView{busy: err != nil}
	for _, p := range progress {
		switch {
		case p.Finished:
			view.finished++
		case p.Paused:
			view.paused++
		default:
			view.busy = true
			view.moving = view.moving || p.Mbps > 0
		}
	}
	return view
}

func (s *Server) changeNow(ctx context.Context) changeView {
	c := &s.changing
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.fresh() {
		return c.seen
	}
	next, engine := s.store.NextWrite(), s.cache.EngineChanges()
	still := c.next != nil && !c.wrote() && engine == c.engine
	view, read, settled := c.seen, c.read, c.settled
	if !still || !settled || time.Since(read) >= changesIdle {
		read, settled = time.Now(), still
		view.storedView, view.torrentsView = s.storedNow(ctx), s.torrentsNow(ctx)
	} else if view.busy {
		view.torrentsView = s.torrentsNow(ctx)
	}
	view.checking = s.jobs != nil && s.jobs.Busy("release-watch", "airing-refresh")
	view.marks = maps.Clone(view.stamps)
	view.marks["downloads"] += fmt.Sprintf("/%d-%d-%t-%t-%t", view.paused, view.finished,
		s.downloader.Paused(), s.downloader.Watching(), s.downloader.Metered())
	view.marks["update"] = s.updateMark()
	if ctx.Err() == nil {
		c.at, c.next, c.engine, c.seen, c.read, c.settled = time.Now(), next, engine, view, read, settled
	}
	return view
}

func (s *Server) listMark(ctx context.Context) string {
	return s.store.ListStamp(ctx) + "/" + s.store.DetailsStamp(ctx)
}

var (
	accountFacts  = []string{"anilist.user_name", "mal.user_name", nameSetting, nameFrom, avatarSetting, "anilist.avatar", "mal.avatar"}
	accountStates = []string{"anilist.token", "mal.token", library.AuthErrorSetting, library.MALAuthErrorSetting}
)

func (s *Server) accountsMark(ctx context.Context) string {
	var all strings.Builder
	for _, key := range accountFacts {
		value, _ := s.store.Setting(ctx, key)
		all.WriteString(value + "\n")
	}
	for _, key := range accountStates {
		value, _ := s.store.Setting(ctx, key)
		fmt.Fprintf(&all, "%t\n", value != "")
	}
	return store.ArtVersion(all.String())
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
			marks["devices"] = view.devices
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
