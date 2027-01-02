package main

import (
	"context"
	"log/slog"
	"strings"
	"sync/atomic"

	"yoru/internal/tray"
)

type leaving struct {
	stops  func() []string
	ask    func(ctx context.Context, title, text, yes, no string) (chose, asked bool)
	exit   func()
	log    *slog.Logger
	asking atomic.Bool
	left   atomic.Bool
}

func (l *leaving) leave(ctx context.Context, how string) { l.leaveBy(ctx, how, l.exit) }

func (l *leaving) leaveBy(ctx context.Context, how string, exit func()) {
	if ctx.Err() != nil || l.left.Load() {
		return
	}
	if stops := l.stops(); len(stops) > 0 {
		if !l.asking.CompareAndSwap(false, true) {
			return
		}
		defer l.asking.Store(false)
		keep := "Keep it running"
		if tray.Shown() {
			keep += " in the tray"
		}
		text := "These stop until you open Yoru again:\n\n• " + strings.Join(stops, "\n• ")
		if yes, asked := l.ask(ctx, "Exit Yoru?", text, "Exit Yoru", keep); asked && !yes {
			l.log.Info(how+"; Yoru keeps running, as answered", "playing", len(stops))
			return
		}
	}
	if !l.left.CompareAndSwap(false, true) {
		return
	}
	l.log.Info(how + "; exiting")
	exit()
}
