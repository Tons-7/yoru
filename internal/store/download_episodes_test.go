package store

import (
	"context"
	"fmt"
	"testing"

	"yoru/internal/metadata"
)

func TestDownloadEpisodesCarryTheirTitlePictureAndWatchedState(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 5)
	var eps []metadata.Episode
	for n := 1; n <= 5; n++ {
		eps = append(eps, metadata.Episode{Number: n, TitleEN: fmt.Sprintf("Title %d", n), Image: fmt.Sprintf("still-%d.jpg", n)})
	}
	if _, err := s.SaveEpisodes(ctx, 1, eps); err != nil {
		t.Fatal(err)
	}
	s.SetListStatus(ctx, 1, StatusCurrent, -1)
	if _, err := s.MarkWatched(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}

	const hash = "abababababababababababababababababababab"
	if err := s.TrackTorrent(ctx, hash, 2, "[G] Show (01-02)"); err != nil {
		t.Fatal(err)
	}
	for i, ep := range []string{"1", "2"} {
		if _, err := s.w.ExecContext(ctx, `
			INSERT INTO torrent_file (info_hash, file_index, path, size_bytes, anime_id, ep_key, selected) VALUES (?,?,?,100,1,?,1)`,
			hash, i, "Show - 0"+ep+".mkv", ep); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.Enqueue(ctx, 1, 0, []int{4}); err != nil {
		t.Fatal(err)
	}

	shows, err := s.DownloadEpisodes(ctx)
	if err != nil {
		t.Fatal(err)
	}
	show := shows[1]
	if !show.Stills || len(show.Episodes) != 3 {
		t.Fatalf("%+v; want episodes 1, 2 and 4 of a show with pictures", show)
	}
	if one := show.Episodes["1"]; !one.Watched || one.TitleEN == nil || *one.TitleEN != "Title 1" || one.Still == nil || *one.Still != "still-1.jpg" {
		t.Errorf("episode 1: %+v", one)
	}
	if show.Episodes["2"].Spoiler || !show.Episodes["4"].Spoiler {
		t.Errorf("2 is next, 4 comes after it: %+v %+v", show.Episodes["2"], show.Episodes["4"])
	}
}

func TestDownloadEpisodesOfAShowWithoutAnEpisodeList(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 3)
	if _, err := s.Enqueue(ctx, 1, 0, []int{2}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.WaitSince(ctx, 1, 3); err != nil {
		t.Fatal(err)
	}

	shows, err := s.DownloadEpisodes(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if held := shows[1].Episodes["3"]; held.Number != 3 {
		t.Errorf("an episode held for a better release: %+v", shows[1].Episodes)
	}
	show, ok := shows[1]
	if !ok || show.Stills || show.Episodes["2"].Number != 2 || show.Episodes["2"].TitleEN != nil {
		t.Errorf("%+v; want a bare episode 2 and no pictures", show)
	}
}
