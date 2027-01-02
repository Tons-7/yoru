package library

import (
	"context"
	"fmt"
	"log/slog"
	"sync"
	"time"

	"yoru/internal/discord"
	"yoru/internal/store"
)

type Presence struct {
	store *store.Store
	card  presenceCard

	mu         sync.Mutex
	everywhere bool
	showing    [2]int
	shownAt    time.Time
	shownPause bool
	show       struct {
		id int
		a  store.Anime
	}
}

const cardHeld = 45 * time.Second

type presenceCard interface {
	SetEnabled(bool)
	Show(discord.Watching)
	Clear()
}

func NewPresence(st *store.Store, log *slog.Logger) *Presence {
	return &Presence{store: st, card: discord.New(log)}
}

func (p *Presence) Apply(prefs store.Prefs) {
	p.card.SetEnabled(prefs.Bool("discord.enabled"))
	p.mu.Lock()
	p.everywhere = prefs.Bool("discord.everywhere")
	p.mu.Unlock()
}

func (p *Presence) Report(ctx context.Context, animeID, episode int, position, duration float64, paused, final, local bool) {
	p.ReportRoom(ctx, animeID, episode, 0, position, duration, paused, final, local)
}

func (p *Presence) ReportRoom(ctx context.Context, animeID, episode, friends int, position, duration float64, paused, final, local bool) {
	if p == nil {
		return
	}
	p.mu.Lock()
	everywhere := p.everywhere
	showing := local || p.showing == [2]int{animeID, episode}
	p.mu.Unlock()
	if !local && !everywhere {
		return
	}
	if final {
		if showing {
			p.forget()
			p.card.Clear()
		}
		return
	}
	a, title, ok := p.lookup(ctx, animeID)
	private, err := p.store.IsPrivate(ctx, animeID)
	if !ok || a.IsAdult || private || err != nil {
		if showing {
			p.forget()
			p.card.Clear()
		}
		return
	}
	p.mu.Lock()
	if !local && p.showing != [2]int{} && p.showing != [2]int{animeID, episode} && !p.shownPause && time.Since(p.shownAt) < cardHeld {
		p.mu.Unlock()
		return
	}
	p.showing, p.shownAt, p.shownPause = [2]int{animeID, episode}, time.Now(), paused
	p.mu.Unlock()
	line := fmt.Sprintf("Episode %d", episode)
	if a.Episodes != nil && *a.Episodes >= episode {
		line += fmt.Sprintf(" of %d", *a.Episodes)
	}
	if a.Format != nil && *a.Format == "MOVIE" && a.Episodes != nil && *a.Episodes == 1 {
		line = "Movie"
	}
	w := discord.Watching{Title: title, Episode: line, Position: position, Duration: duration, Paused: paused,
		Friends: min(max(friends, 0), 99)}
	if a.Cover != nil {
		w.Cover = *a.Cover
	}
	if animeID > 0 {
		w.Link = fmt.Sprintf("https://anilist.co/anime/%d", animeID)
	}
	p.card.Show(w)
}

func (p *Presence) Stop() {
	if p != nil {
		p.forget()
		p.card.Clear()
	}
}

func (p *Presence) forget() {
	p.mu.Lock()
	p.showing = [2]int{}
	p.mu.Unlock()
}

func (p *Presence) lookup(ctx context.Context, animeID int) (store.Anime, string, bool) {
	p.mu.Lock()
	if p.show.id == animeID && animeID != 0 {
		a := p.show.a
		p.mu.Unlock()
		return a, store.PickTitle(p.store.TitleMode(ctx, animeID), a.Romaji, a.English), true
	}
	p.mu.Unlock()
	a, _, ok, err := p.store.AnimeRecord(ctx, animeID)
	if err != nil || !ok {
		return store.Anime{}, "", false
	}
	p.mu.Lock()
	p.show.id, p.show.a = animeID, a
	p.mu.Unlock()
	return a, store.PickTitle(p.store.TitleMode(ctx, animeID), a.Romaji, a.English), true
}
