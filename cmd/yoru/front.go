package main

import (
	"context"
	"fmt"
	"log/slog"
	"strings"
	"sync"
	"sync/atomic"

	"yoru/internal/config"
	"yoru/internal/store"
	"yoru/internal/tray"
)

type nativeApp interface {
	Here() bool
	Open(ctx context.Context, args ...string) error
	Play(ctx context.Context, animeID, episode int) error
	Quit(forUpdate bool) (string, error)
}

type front struct {
	app         nativeApp
	showBrowser func(ctx context.Context)
	openBrowser func(ctx context.Context)
	log         *slog.Logger

	leaving atomic.Bool
	ended   sync.Once
}

func (f *front) native(ctx context.Context, open func(ctx context.Context) error) bool {
	if !f.app.Here() {
		return false
	}
	if ctx.Err() != nil || f.leaving.Load() {
		return true
	}
	config.AllowForeground()
	if err := open(ctx); err != nil {
		f.log.Warn("the app didn't open; opening the browser window instead", "err", err)
		return false
	}
	f.log.Info("opened the app")
	return true
}

func (f *front) opened(ctx context.Context) bool {
	return f.native(ctx, func(ctx context.Context) error { return f.app.Open(ctx) })
}

func (f *front) show(ctx context.Context) {
	if !f.opened(ctx) {
		f.showBrowser(ctx)
	}
}

func (f *front) open(ctx context.Context) {
	if !f.opened(ctx) {
		f.openBrowser(ctx)
	}
}

func (f *front) play(ctx context.Context, next upNext) {
	if !f.native(ctx, func(ctx context.Context) error { return f.app.Play(ctx, next.anime, next.episode) }) {
		f.showBrowser(ctx)
	}
}

func (f *front) close(forUpdate bool) {
	f.ended.Do(func() {
		f.leaving.Store(true)
		if !f.app.Here() {
			return
		}
		how, err := f.app.Quit(forUpdate)
		if err != nil {
			f.log.Warn("asking the app to close", "err", err)
			return
		}
		f.log.Info("asked the app to close", "update", forUpdate, "answer", how)
	})
}

func (f *front) stay() { f.ended.Do(func() {}) }

type upNext struct {
	title          string
	anime, episode int
	film           bool
}

func nextUp(ctx context.Context, st *store.Store) (upNext, bool) {
	if items, err := st.UpNextAfter(ctx, 0, 0); err == nil && len(items) > 0 {
		return upNext{items[0].Title, items[0].AnimeID, items[0].Episode, items[0].Film}, true
	}
	page, err := st.ContinueWatching(ctx, store.Paging{Page: 1, PerPage: 1})
	if err != nil || len(page.Items) == 0 {
		return upNext{}, false
	}
	it := page.Items[0]
	next := upNext{title: it.Title, anime: it.ID, episode: it.Progress + 1}
	if it.Resume != nil && it.Resume.Episode != nil && *it.Resume.Episode > 0 {
		next.episode = *it.Resume.Episode
	}
	next.film = it.Format != nil && *it.Format == "MOVIE" && (it.Episodes == nil || *it.Episodes <= 1)
	return next, true
}

const mostTitle = 40

func (n upNext) label() string {
	title := n.title
	if letters := []rune(title); len(letters) > mostTitle {
		title = strings.TrimSpace(string(letters[:mostTitle-1])) + "…"
	}
	if n.film {
		return "Play " + title
	}
	return fmt.Sprintf("Play %s Ep %d", title, n.episode)
}

func pauseItem(paused bool, set func(paused bool)) tray.Item {
	if paused {
		return tray.Item{Label: "Resume downloads", Do: func() { set(false) }}
	}
	return tray.Item{Label: "Pause all downloads", Do: func() { set(true) }}
}
