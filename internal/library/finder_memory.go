package library

import (
	"maps"
	"slices"
	"strings"
	"time"

	"yoru/internal/score"
)

type foundKey struct{ animeID, episode, season int }

type foundMemo struct {
	results []score.Result
	at      time.Time
}

const (
	foundKept = time.Hour
	foundMost = 40
)

func (f *Finder) remember(key foundKey, results []score.Result) {
	if len(results) == 0 {
		return
	}
	now := time.Now()
	f.foundMu.Lock()
	defer f.foundMu.Unlock()
	if f.found == nil {
		f.found = map[foundKey]foundMemo{}
	}
	maps.DeleteFunc(f.found, func(_ foundKey, m foundMemo) bool { return now.Sub(m.at) > foundKept })
	delete(f.found, key)
	if len(f.found) >= foundMost {
		delete(f.found, slices.MinFunc(slices.Collect(maps.Keys(f.found)), func(a, b foundKey) int {
			return f.found[a].at.Compare(f.found[b].at)
		}))
	}
	f.found[key] = foundMemo{results: results, at: now}
}

func (f *Finder) noteNone(animeID, episode int, none bool) {
	key, now := [2]int{animeID, episode}, time.Now()
	f.foundMu.Lock()
	defer f.foundMu.Unlock()
	if f.none == nil {
		f.none = map[[2]int]time.Time{}
	}
	maps.DeleteFunc(f.none, func(_ [2]int, at time.Time) bool { return now.Sub(at) > foundKept })
	delete(f.none, key)
	if none {
		f.none[key] = now
	}
}

func (f *Finder) foundNone(animeID, episode int) bool {
	f.foundMu.Lock()
	defer f.foundMu.Unlock()
	at, ok := f.none[[2]int{animeID, episode}]
	return ok && time.Since(at) <= foundKept
}

func (f *Finder) forgetNone() {
	if f == nil {
		return
	}
	f.foundMu.Lock()
	defer f.foundMu.Unlock()
	clear(f.none)
}

func (f *Finder) lastOnes(key foundKey, prefs score.Preferences, tried []string) []score.Result {
	f.foundMu.Lock()
	results := slices.Clone(f.found[key].results)
	f.foundMu.Unlock()
	results = slices.DeleteFunc(results, func(r score.Result) bool { return score.Unwanted(r.Candidate, prefs) })
	left := 0
	for _, r := range results {
		if r.AutoPick && !slices.Contains(tried, strings.ToLower(r.Torrent.InfoHash)) {
			left = max(left, lines(r.Release.Resolution))
		}
	}
	last := slices.DeleteFunc(score.Fallbacks(results), func(r score.Result) bool { return lines(r.Release.Resolution) < left })
	return last[:min(len(last), maxAttempts)]
}

func (f *Finder) remembered(key foundKey, hash string) (score.Result, bool) {
	f.foundMu.Lock()
	defer f.foundMu.Unlock()
	m := f.found[key]
	if time.Since(m.at) > foundKept {
		return score.Result{}, false
	}
	i := slices.IndexFunc(m.results, func(r score.Result) bool { return strings.EqualFold(r.Torrent.InfoHash, hash) })
	if i < 0 {
		return score.Result{}, false
	}
	return m.results[i], true
}
