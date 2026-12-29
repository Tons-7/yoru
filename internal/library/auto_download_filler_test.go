package library

import (
	"context"
	"slices"
	"testing"
	"time"

	"yoru/internal/metadata"
	"yoru/internal/store"
)

func fillerShow(t *testing.T, st *store.Store, next, progress int, rows ...metadata.Filler) {
	t.Helper()
	mal := 900
	show := dated(12, next, time.Now().Add(-time.Minute))
	show.MalID = &mal
	watchedAnime(t, st, show, progress)
	for i := range rows {
		rows[i].MalID = mal
	}
	if _, err := st.SaveFillers(context.Background(), rows); err != nil {
		t.Fatal(err)
	}
}

func TestAutoDownloadSkipsFillerWhenAskedTo(t *testing.T) {
	ctx := context.Background()
	for _, c := range []struct {
		name string
		kind string
		skip string
		want []int
	}{
		{"filler with the setting on", "filler", "true", nil},
		{"filler with the setting off", "filler", "false", []int{5}},
		{"part filler with the setting on", "mixed", "true", []int{5}},
		{"canon with the setting on", "manga-canon", "true", []int{5}},
	} {
		t.Run(c.name, func(t *testing.T) {
			st := prefetchStore(t)
			fillerShow(t, st, 5, 4, metadata.Filler{Episode: 5, Kind: c.kind})
			st.SetSetting(ctx, "playback.skip_filler", c.skip)
			w := autoWatcher(t, st, fixedIndexer{results: releasesOf(5, 5)})
			if _, err := w.Poll(ctx); err != nil {
				t.Fatal(err)
			}
			if got := episodesQueued(t, st); !slices.Equal(got, c.want) {
				t.Errorf("queued %v, want %v", got, c.want)
			}
			if got := notifications(t, st); len(got) != 1 || episodeOf(got[0]) != 5 {
				t.Errorf("notifications %+v, want episode 5 announced either way", got)
			}
		})
	}
}

func TestOneShowCanStillDownloadItsFiller(t *testing.T) {
	st, ctx := prefetchStore(t), context.Background()
	fillerShow(t, st, 5, 4, metadata.Filler{Episode: 5, Kind: "filler"})
	st.SetSetting(ctx, "playback.skip_filler", "true")
	st.SetAnimePref(ctx, 1, "playback.skip_filler", "false")
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(5, 5)})
	w.Poll(ctx)
	if got := episodesQueued(t, st); !slices.Equal(got, []int{5}) {
		t.Errorf("queued %v, want the show's own choice to win", got)
	}
}

func TestCatchingUpStepsOverFiller(t *testing.T) {
	st, ctx := prefetchStore(t), context.Background()
	fillerShow(t, st, 3, 0, metadata.Filler{Episode: 2, Kind: "filler"})
	st.SetSetting(ctx, "playback.skip_filler", "true")
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(1, 3)})
	w.Poll(ctx)
	if got := episodesQueued(t, st); !slices.Equal(got, []int{1, 3}) {
		t.Errorf("queued %v, want 1 and 3 without the filler between them", got)
	}
	c := w.Coverage(ctx)[1]
	if w.LooksFor(ctx, 1, 2, c) || !w.LooksFor(ctx, 1, 3, c) {
		t.Error("the list should call episode 3 looked for, and not the filler")
	}
}

func TestAFillerEpisodeAskedForIsDownloaded(t *testing.T) {
	st, ctx := prefetchStore(t), context.Background()
	fillerShow(t, st, 5, 4, metadata.Filler{Episode: 5, Kind: "filler"})
	st.SetSetting(ctx, "playback.skip_filler", "true")
	st.SetAnimePref(ctx, 1, "autodownload.want", "5")
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(5, 5)})
	w.Poll(ctx)
	if got := episodesQueued(t, st); !slices.Equal(got, []int{5}) {
		t.Errorf("queued %v, want the filler that was asked for", got)
	}
}

func TestThePreviewSaysFillerIsSkipped(t *testing.T) {
	st, ctx := prefetchStore(t), context.Background()
	fillerShow(t, st, 5, 4, metadata.Filler{Episode: 5, Kind: "filler"})
	st.SetSetting(ctx, "playback.skip_filler", "true")
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(5, 5)})
	if row := previewRow(t, w); row.State != "skipped" || row.Episode != 5 {
		t.Errorf("row %+v, want episode 5 skipped", row)
	}
}

func TestAWaitEndsWhenItsEpisodeTurnsOutToBeFiller(t *testing.T) {
	st, ctx := prefetchStore(t), context.Background()
	fillerShow(t, st, 5, 4, metadata.Filler{Episode: 5, Kind: "filler"})
	if _, err := st.WaitSince(ctx, 1, 5); err != nil {
		t.Fatal(err)
	}
	st.SetSetting(ctx, "playback.skip_filler", "true")
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(5, 5)})
	w.Poll(ctx)
	if waits, err := st.Waits(ctx, 1); err != nil || len(waits) != 0 {
		t.Errorf("waits %+v, %v; want none left", waits, err)
	}
	if got := episodesQueued(t, st); len(got) != 0 {
		t.Errorf("queued %v, want nothing", got)
	}
}
