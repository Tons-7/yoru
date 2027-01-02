package library

import (
	"context"
	"path/filepath"
	"strings"

	"yoru/internal/parse"
	"yoru/internal/store"
)

type FolderMatch struct {
	Folder string `json:"folder"`
	Files  int    `json:"files"`
	First  int    `json:"first"`
	Last   int    `json:"last"`
	Left   int    `json:"left"`

	Before   []MatchBefore `json:"before"`
	Episodes map[int]int   `json:"-"`
}

type MatchBefore struct {
	ID         int     `json:"id"`
	AnimeID    int     `json:"animeId"`
	Episode    int     `json:"episode"`
	Confidence float64 `json:"confidence"`
}

func MatchFolder(ctx context.Context, st *store.Store, id, animeID, episode int) (FolderMatch, error) {
	picked, err := st.LocalFile(ctx, id)
	if err != nil || picked.ID == 0 || picked.Missing {
		return FolderMatch{}, err
	}
	near, err := st.LocalNeighbours(ctx, picked)
	if err != nil {
		return FolderMatch{}, err
	}

	shift := 0
	if n := statedEpisode(picked); n > 0 {
		shift = episode - n
	}
	last := st.LastEpisode(ctx, animeID)
	out := FolderMatch{Folder: filepath.Base(filepath.Dir(picked.Path)), Before: []MatchBefore{}, Episodes: map[int]int{}}
	for _, f := range near {
		n := episode
		if f.ID != picked.ID {
			stated := statedEpisode(f)
			n = stated + shift
			if stated == 0 || n < 1 || last > 0 && n > last || !sameRun(picked, f) {
				out.Left++
				continue
			}
		}
		out.Before = append(out.Before, MatchBefore{ID: f.ID, AnimeID: f.AnimeID, Episode: f.Episode, Confidence: f.Confidence})
		out.Episodes[f.ID] = n
		if out.First == 0 || n < out.First {
			out.First = n
		}
		out.Last = max(out.Last, n)
	}
	out.Files = len(out.Episodes)
	return out, nil
}

func statedEpisode(f store.LocalFile) int {
	if f.Episode > 0 {
		return f.Episode
	}
	name := parse.BaseName(f.Path)
	n, _ := numberBeforeTitle(name, parse.Parse(name))
	return n
}

func sameRun(a, b store.LocalFile) bool {
	left, right := parse.BaseName(a.Path), parse.BaseName(b.Path)
	first, second := parse.Parse(left), parse.Parse(right)
	if a.Season != b.Season || first.Special != second.Special || sampleFile.MatchString(right) && !sampleFile.MatchString(left) {
		return false
	}
	if strings.EqualFold(a.Title, b.Title) {
		return true
	}
	_, one := numberBeforeTitle(left, first)
	_, two := numberBeforeTitle(right, second)
	return one && two
}
