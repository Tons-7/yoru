package store

import (
	"context"
	"fmt"
	"strings"
	"testing"
	"time"

	"yoru/internal/metadata"
)

func TestAfterABreakTheEpisodeAfterNextKeepsItsDistance(t *testing.T) {
	ctx := context.Background()
	const day = 24 * 3600
	now := time.Now().Unix()
	for _, c := range []struct {
		name        string
		at          int64
		next, after int64
		want        int64
	}{
		{"moved back and out now", now - 3600, now - 15*day, now - 8*day, now - 3600 + 7*day},
		{"moved back and still to come", now + day, now - 13*day, now - 6*day, now + 8*day},
		{"both out the same day", now - 3600, now - 7200, now - 7200, now - 3600},
		{"after its own new date", now - 3600, now - 3600, now + 6*day, now + 6*day},
	} {
		st := airingAnime(t, 10, c.at)
		if _, err := st.SaveEpisodes(ctx, 7, []metadata.Episode{
			{Number: 9, AirDate: now - 22*day}, {Number: 10, AirDate: c.next}, {Number: 11, AirDate: c.after},
		}); err != nil {
			t.Fatal(err)
		}
		eps, err := st.Episodes(ctx, 7)
		if err != nil {
			t.Fatal(err)
		}
		if len(eps) != 3 || eps[1].AirDate == nil || *eps[1].AirDate != c.at || eps[2].AirDate == nil {
			t.Fatalf("%s: episodes %+v", c.name, eps)
		}
		if got := *eps[2].AirDate; got != c.want {
			t.Errorf("%s: episode 11 airs %d s from now, want %d", c.name, got-now, c.want-now)
		}
	}
}

func TestANewEpisodeWithoutAReleaseIsLookedForAgainInAnHour(t *testing.T) {
	ctx := context.Background()
	now := time.Now()
	for _, c := range []struct {
		name   string
		at     time.Time
		listed []int
		ago    time.Duration
		want   bool
	}{
		{"out since yesterday", now.Add(-24 * time.Hour), []int{1, 2, 3}, 2 * time.Hour, false},
		{"asked a moment ago", now.Add(-24 * time.Hour), []int{1, 2, 3}, 30 * time.Minute, true},
		{"its release was found", now.Add(-24 * time.Hour), []int{1, 2, 3, 4}, 2 * time.Hour, true},
		{"out for three days", now.Add(-72 * time.Hour), []int{1, 2, 3}, 2 * time.Hour, true},
	} {
		s := airingAnime(t, 4, c.at.Unix())
		if _, err := s.SaveDerivedEpisodes(ctx, 7, c.listed); err != nil {
			t.Fatal(err)
		}
		if _, err := s.w.Exec(`UPDATE corpus_source SET refreshed_at = ?`, now.Add(-c.ago).Unix()); err != nil {
			t.Fatal(err)
		}
		if got := s.EpisodesDerived(ctx, 7); got != c.want {
			t.Errorf("%s: settled %v, want %v", c.name, got, c.want)
		}
	}
}

func TestFlagsAreReadAgainOnceAnEpisodeAired(t *testing.T) {
	ctx := context.Background()
	now := time.Now()
	for _, c := range []struct {
		name  string
		next  int
		aired time.Duration
		read  time.Duration
		final bool
		want  bool
	}{
		{"aired since", 4, 24 * time.Hour, 3 * 24 * time.Hour, false, false},
		{"aired before", 4, 4 * 24 * time.Hour, 3 * 24 * time.Hour, false, true},
		{"read this morning", 4, 2 * time.Hour, 5 * time.Hour, false, true},
		{"a week old", 4, 10 * 24 * time.Hour, 8 * 24 * time.Hour, false, false},
		{"final", 4, 24 * time.Hour, 3 * 24 * time.Hour, true, true},
		{"nothing out yet", 1, -6 * 24 * time.Hour, 3 * 24 * time.Hour, false, true},
	} {
		s := airingAnime(t, c.next, now.Add(-c.aired).Unix())
		if err := s.MarkFlagsFetched(ctx, 900, c.final); err != nil {
			t.Fatal(err)
		}
		if _, err := s.w.Exec(`UPDATE corpus_source SET refreshed_at = ?`, now.Add(-c.read).Unix()); err != nil {
			t.Fatal(err)
		}
		if got := s.FlagsFetched(ctx, 7, 900); got != c.want {
			t.Errorf("%s: fetched %v, want %v", c.name, got, c.want)
		}
	}
}

func TestTheBestCopyOfAnEpisodePlays(t *testing.T) {
	ctx := context.Background()
	for _, c := range []struct {
		name  string
		files []LocalFile
		want  string
	}{
		{"a big file without a quality beats a small 480p one", []LocalFile{
			{Path: "Show - 05 [480p].mkv", Size: 300, Resolution: "480p"}, {Path: "Show - 05.mkv", Size: 4000}},
			"Show - 05.mkv, Show - 05 [480p].mkv"},
		{"a small one does not", []LocalFile{
			{Path: "Show - 05.mkv", Size: 100}, {Path: "Show - 05 [480p].mkv", Size: 300, Resolution: "480p"}},
			"Show - 05 [480p].mkv, Show - 05.mkv"},
		{"a stated 720p wins over none", []LocalFile{
			{Path: "Show - 05.mkv", Size: 4000}, {Path: "Show - 05 [720p].mkv", Size: 700, Resolution: "720p"}},
			"Show - 05 [720p].mkv, Show - 05.mkv"},
		{"the fixed file of a group", []LocalFile{
			{Path: "[Grp] Show - 05 [1080p].mkv", Size: 1400, Resolution: "1080p", Group: "Grp"},
			{Path: "[Other] Show - 05 [1080p].mkv", Size: 1350, Resolution: "1080p", Group: "Other"},
			{Path: "[Grp] Show - 05v2 [1080p].mkv", Size: 1300, Resolution: "1080p", Group: "Grp"}},
			"[Grp] Show - 05v2 [1080p].mkv, [Grp] Show - 05 [1080p].mkv, [Other] Show - 05 [1080p].mkv"},
		{"another group's fix says nothing", []LocalFile{
			{Path: "[Grp] Show - 05 [1080p].mkv", Size: 1400, Resolution: "1080p", Group: "Grp"},
			{Path: "[Other] Show - 05v2 [1080p].mkv", Size: 1300, Resolution: "1080p", Group: "Other"}},
			"[Grp] Show - 05 [1080p].mkv, [Other] Show - 05v2 [1080p].mkv"},
		{"a match made by hand stays first", []LocalFile{
			{Path: "Show - 05 [480p].mkv", Size: 300, Resolution: "480p", Confidence: 1},
			{Path: "Show - 05v2 [1080p].mkv", Size: 1400, Resolution: "1080p"}},
			"Show - 05 [480p].mkv, Show - 05v2 [1080p].mkv"},
	} {
		s := newTestStore(t)
		for i := range c.files {
			c.files[i].AnimeID, c.files[i].Episode = 1, 5
			c.files[i].Confidence = max(c.files[i].Confidence, 0.9)
		}
		if _, err := s.SaveLocalFiles(ctx, 1, c.files); err != nil {
			t.Fatal(err)
		}
		copies, err := s.LocalCopies(ctx, 1, 5)
		if err != nil {
			t.Fatal(err)
		}
		var got []string
		for _, f := range copies {
			got = append(got, f.Path)
		}
		if strings.Join(got, ", ") != c.want {
			t.Errorf("%s: %v, want %s", c.name, got, c.want)
		}
	}
}

func TestLocalFilesSayWhichCopyPlayOpens(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if _, err := s.SaveLocalFiles(ctx, 1, []LocalFile{
		{Path: "a 720", Size: 700, Resolution: "720p", AnimeID: 1, Episode: 5, Confidence: 0.9},
		{Path: "b 1080", Size: 1400, Resolution: "1080p", AnimeID: 1, Episode: 5, Confidence: 0.9},
		{Path: "c other episode", Size: 300, Resolution: "480p", AnimeID: 1, Episode: 6, Confidence: 0.9},
		{Path: "d unmatched", Size: 300}, {Path: "e unmatched", Size: 300},
		{Path: "f no number", Size: 300, AnimeID: 1, Confidence: 0.9}, {Path: "g no number", Size: 300, AnimeID: 1, Confidence: 0.9},
	}); err != nil {
		t.Fatal(err)
	}
	outranked := func(missing bool) string {
		t.Helper()
		page, err := s.LocalFilesView(ctx, 0, false, missing, Paging{Page: 1, PerPage: 50})
		if err != nil {
			t.Fatal(err)
		}
		var out []string
		for _, f := range page.Items {
			if f.Outranked {
				out = append(out, f.Path)
			}
		}
		return fmt.Sprint(out)
	}
	if got := outranked(false); got != "[a 720]" {
		t.Errorf("outranked %s, want only the 720p copy", got)
	}
	better, err := s.LocalEpisode(ctx, 1, 5)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.MarkLocalMissing(ctx, better.ID); err != nil {
		t.Fatal(err)
	}
	if here, gone := outranked(false), outranked(true); here != "[]" || gone != "[]" {
		t.Errorf("outranked %s here and %s missing, want none with one copy left", here, gone)
	}
}
