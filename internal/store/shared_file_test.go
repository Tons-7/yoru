package store

import (
	"context"
	"slices"
	"strconv"
	"testing"
)

const (
	twoParts   = "Season 8/Detective Conan - S08E19-E20 - Mushrooms, Bears, and the Detective Boys (Part One) + Mushrooms, Bears, and the Detective Boys (Part Two) SDTV-BG-DCF.avi"
	threeParts = "Season 9/Detective Conan - S09E03-E05 - And Then There Were No Mermaids (Part One - The Murder) + And Then There Were No Mermaids (Part Two - The Deduction) + And Then There Were No Mermaids (Part Three - The Solution) SDTV-Baaro.mkv"
)

func sharedShow(t *testing.T) (*Store, context.Context) {
	t.Helper()
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 235, "RELEASING", 1100)
	for _, e := range [][3]int{{211, 8, 18}, {212, 8, 19}, {213, 8, 20}, {214, 8, 21}, {221, 9, 2}, {222, 9, 3}, {223, 9, 4}, {224, 9, 5}, {225, 9, 6}} {
		if _, err := s.w.Exec(`INSERT INTO episode (anime_id, ep_key, number, absolute, season_number, tvdb_number) VALUES (235,?,?,?,?,?)`,
			strconv.Itoa(e[0]), e[0], e[0], e[1], e[2]); err != nil {
			t.Fatal(err)
		}
	}
	return s, ctx
}

func (s *Store) take(t *testing.T, hash, ep, path string, index int) {
	t.Helper()
	if err := s.RecordTorrent(t.Context(), TorrentRecord{InfoHash: hash, EngineID: 1, Name: hash, AnimeID: 235, EpKey: ep,
		FileIndex: index, FilePath: path, TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
}

func (s *Store) arrived(t *testing.T, hash string, index int) {
	t.Helper()
	if err := s.SetCacheBytes(t.Context(), hash, index, 100, true); err != nil {
		t.Fatal(err)
	}
}

func (s *Store) onDisk(t *testing.T) []int {
	t.Helper()
	eps, err := s.Episodes(t.Context(), 235)
	if err != nil {
		t.Fatal(err)
	}
	var out []int
	for _, e := range eps {
		if e.OnDisk {
			out = append(out, e.Number)
		}
	}
	return out
}

func TestAFileWithSeveralEpisodesCountsForEachOfThem(t *testing.T) {
	for _, order := range [][]string{{"212", "213"}, {"213", "212"}, {"213"}, {"212"}} {
		s, ctx := sharedShow(t)
		for _, ep := range order {
			s.take(t, "pack", ep, twoParts, 946)
		}
		s.arrived(t, "pack", 946)
		if got := s.onDisk(t); !slices.Equal(got, []int{212, 213}) {
			t.Fatalf("after %v on disk %v, want 212 and 213", order, got)
		}
		for _, ep := range []string{"212", "213"} {
			rec, ok, err := s.PlayableForEpisode(ctx, 235, ep)
			if err != nil || !ok || rec.FileIndex != 946 || rec.EpKey != ep {
				t.Fatalf("episode %s plays %+v %v %v, want the shared file", ep, rec, ok, err)
			}
			if added, err := s.Enqueue(ctx, 235, 1, []int{map[string]int{"212": 212, "213": 213}[ep]}); err != nil || added != 0 {
				t.Fatalf("episode %s was put in line again: %d %v", ep, added, err)
			}
		}
		parts, err := s.DownloadParts(ctx)
		if err != nil || len(parts["pack"]) != 1 || parts["pack"][0].EpKey != "212" || !slices.Equal(parts["pack"][0].Also, []string{"213"}) {
			t.Fatalf("parts %+v %v, want one file for 212 and 213", parts, err)
		}
		downloads, err := s.DownloadStatus(ctx)
		if err != nil || len(downloads) != 1 || downloads[0].Episode != "212, 213" || downloads[0].OnDisk != 100 {
			t.Fatalf("downloads %+v %v", downloads, err)
		}
	}
}

func TestThreeEpisodesInOneFile(t *testing.T) {
	s, _ := sharedShow(t)
	s.take(t, "pack", "222", threeParts, 953)
	if got := s.onDisk(t); !slices.Equal(got, []int{222, 223, 224}) {
		t.Fatalf("on disk %v, want 222 to 224", got)
	}
}

func TestSharedFilesFromBeforeAreFoundAtTheStart(t *testing.T) {
	s, ctx := sharedShow(t)
	s.take(t, "pack", "213", twoParts, 946)
	s.take(t, "pack", "222", threeParts, 953)
	if _, err := s.w.Exec(`DELETE FROM file_episode`); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if n, err := s.NoteSharedFiles(ctx); err != nil || n != 3 {
			t.Fatalf("noted %d %v, want 212, 223 and 224", n, err)
		}
	}
	if got := s.onDisk(t); !slices.Equal(got, []int{212, 213, 222, 223, 224}) {
		t.Fatalf("on disk %v", got)
	}
}

func TestDroppingAnUnfinishedSharedFileBringsBothOlderCopiesBack(t *testing.T) {
	s, ctx := sharedShow(t)
	for _, ep := range []string{"212", "213"} {
		s.take(t, "old"+ep, ep, "[Fine] Detective Conan - 0"+ep+".mkv", 0)
		s.arrived(t, "old"+ep, 0)
	}
	for _, ep := range []string{"212", "213"} {
		s.take(t, "pack", ep, twoParts, 946)
	}
	if err := s.DropTorrentCache(ctx, "pack"); err != nil {
		t.Fatal(err)
	}
	parts, err := s.DownloadParts(ctx)
	if err != nil || len(parts["old212"]) != 1 || len(parts["old213"]) != 1 {
		t.Errorf("parts %+v %v, want both older copies", parts, err)
	}
}

func TestOrdinaryFilesHoldOneEpisode(t *testing.T) {
	for _, path := range []string{"Detective Conan - S08E20 - Mushrooms.mkv", "[SanKyuu] Detective Conan - 0213.mkv",
		"Detective Conan - S08E01-E02 - Another.avi", "Detective Conan - 001-900.mkv", ""} {
		s, _ := sharedShow(t)
		s.take(t, "pack", "213", path, 3)
		if got := s.onDisk(t); !slices.Equal(got, []int{213}) {
			t.Errorf("%q: on disk %v, want only 213", path, got)
		}
	}
	s, _ := sharedShow(t)
	s.take(t, "pack", "213", "Detective Conan - 212-213.mkv", 3)
	if got := s.onDisk(t); !slices.Equal(got, []int{212, 213}) {
		t.Errorf("a file named by plain numbers: on disk %v", got)
	}
}

func TestASharedFileGoesOnlyWhenEveryEpisodeHasABetterCopy(t *testing.T) {
	s, ctx := sharedShow(t)
	s.take(t, "pack", "213", twoParts, 946)
	s.take(t, "pack", "222", threeParts, 953)
	s.arrived(t, "pack", 946)
	file := FileRef{"pack", 946}

	s.take(t, "fine213", "213", "[Fine] Detective Conan - 0213.mkv", 0)
	s.arrived(t, "fine213", 0)
	if files, err := s.SupersededFiles(ctx, 235, "213"); err != nil || len(files) != 0 {
		t.Fatalf("the file 212 still needs would be deleted: %v %v", files, err)
	}
	if ready, _ := s.SupersededFileReady(ctx, 235, "213", file); ready {
		t.Fatal("the file 212 still needs counts as replaced")
	}
	if rec, ok, _ := s.TorrentForEpisode(ctx, 235, "212"); !ok || rec.InfoHash != "pack" {
		t.Fatalf("212 is %+v", rec)
	}
	if listed, err := s.DownloadFiles(ctx, "pack"); err != nil || len(listed) != 2 {
		t.Fatalf("listed %+v %v; the shared file must stay in the list", listed, err)
	}

	s.take(t, "fine212", "212", "[Fine] Detective Conan - 0212.mkv", 0)
	if rec, ok, _ := s.TorrentForEpisode(ctx, 235, "212"); !ok || rec.InfoHash != "fine212" {
		t.Fatalf("212 is %+v, want its new copy", rec)
	}
	if rec, ok, _ := s.FinishedForEpisode(ctx, 235, "212"); !ok || rec.InfoHash != "pack" {
		t.Fatalf("until the new copy is here 212 plays %+v, want the shared file", rec)
	}
	if ready, _ := s.SupersededFileReady(ctx, 235, "213", file); ready {
		t.Fatal("the shared file goes before the new copy of 212 is here")
	}
	s.arrived(t, "fine212", 0)
	if files, err := s.SupersededFiles(ctx, 235, "213"); err != nil || !slices.Equal(files, []FileRef{file}) {
		t.Fatalf("superseded %v %v, want the shared file", files, err)
	}
	if ready, err := s.SupersededFileReady(ctx, 235, "213", file); err != nil || !ready {
		t.Fatalf("ready %v %v, want the shared file to go", ready, err)
	}

	if err := s.DropTorrentCache(ctx, "fine212"); err != nil {
		t.Fatal(err)
	}
	if rec, ok, _ := s.TorrentForEpisode(ctx, 235, "212"); !ok || rec.InfoHash != "pack" {
		t.Fatalf("212 is %+v; without its own copy it is back on the shared file", rec)
	}
}

func TestASharedFileReplacedByAnotherSharedFileGoes(t *testing.T) {
	s, ctx := sharedShow(t)
	episodeFrom := func(ep, want string) {
		t.Helper()
		if rec, ok, err := s.TorrentForEpisode(ctx, 235, ep); err != nil || !ok || rec.InfoHash != want {
			t.Fatalf("episode %s is %+v %v %v, want %s", ep, rec, ok, err, want)
		}
	}
	goes := func(hash, ep string, want bool) {
		t.Helper()
		hashes, err := s.Superseded(ctx, 235, ep)
		if err != nil || !slices.Equal(hashes, []string{hash}) {
			t.Fatalf("superseded %v %v, want %s", hashes, err, hash)
		}
		if ready, err := s.SupersededReady(ctx, 235, ep, hash); err != nil || ready != want {
			t.Fatalf("%s goes is %v %v, want %v", hash, ready, err, want)
		}
	}
	listed := func(want ...string) {
		t.Helper()
		downloads, err := s.DownloadStatus(ctx)
		if err != nil || len(downloads) != len(want) {
			t.Fatalf("downloads %+v %v, want %v", downloads, err, want)
		}
		parts, err := s.DownloadParts(ctx)
		if err != nil || len(parts) != len(want) {
			t.Fatalf("parts %+v %v, want %v", parts, err, want)
		}
		for _, hash := range want {
			if len(parts[hash]) != 1 || !slices.Equal(parts[hash][0].Also, []string{"213"}) {
				t.Fatalf("parts %+v, want 212 and 213 in %s", parts, hash)
			}
		}
	}

	s.take(t, "first", "212", twoParts, 3)
	s.take(t, "second", "212", twoParts, 0)
	goes("first", "212", true)
	s.arrived(t, "first", 3)
	if _, err := s.w.Exec(`UPDATE torrent_file SET picked = 1 WHERE info_hash = 'second'`); err != nil {
		t.Fatal(err)
	}
	listed("second")
	episodeFrom("213", "second")
	goes("first", "212", false)
	s.arrived(t, "second", 0)
	goes("first", "212", true)

	s.take(t, "second", "213", twoParts, 0)
	goes("first", "212", true)
	s.take(t, "second", "212", twoParts, 0)

	s.take(t, "first", "212", twoParts, 3)
	episodeFrom("212", "first")
	episodeFrom("213", "first")
	listed("first")
	goes("second", "212", true)
}

func TestASharedFileInAPackReplacedByAnotherSharedFileGoes(t *testing.T) {
	s, ctx := sharedShow(t)
	file := FileRef{"pack", 946}
	s.take(t, "pack", "212", twoParts, 946)
	s.take(t, "pack", "222", threeParts, 953)
	s.arrived(t, "pack", 946)
	s.take(t, "new", "212", twoParts, 0)
	if files, err := s.SupersededFiles(ctx, 235, "212"); err != nil || !slices.Equal(files, []FileRef{file}) {
		t.Fatalf("superseded %v %v, want the shared file", files, err)
	}
	if ready, err := s.SupersededFileReady(ctx, 235, "212", file); err != nil || ready {
		t.Fatalf("ready %v %v before the new copy is here", ready, err)
	}
	s.arrived(t, "new", 0)
	if ready, err := s.SupersededFileReady(ctx, 235, "212", file); err != nil || !ready {
		t.Fatalf("ready %v %v, want the shared file to go", ready, err)
	}
}

func TestOfTwoOverlappingVideosOnlyOneHoldsTheEpisodeBetween(t *testing.T) {
	s, ctx := sharedShow(t)
	s.take(t, "pack", "211", "Detective Conan - 211-213.mkv", 1)
	s.take(t, "later", "214", "Detective Conan - 213-214.mkv", 0)
	if _, err := s.w.Exec(`UPDATE torrent SET added_at = added_at + 60 WHERE info_hash = 'later'`); err != nil {
		t.Fatal(err)
	}
	if n := count(t, s, `SELECT count(*) FROM episode_file WHERE ep_key = '213' AND selected = 1`); n != 1 {
		t.Fatalf("episode 213 counts in %d files, want 1", n)
	}
	if rec, ok, _ := s.TorrentForEpisode(ctx, 235, "213"); !ok || rec.InfoHash != "later" {
		t.Fatalf("213 is %+v, want the newer release", rec)
	}
	if parts, err := s.DownloadParts(ctx); err != nil || !slices.Equal(parts["pack"][0].Also, []string{"212"}) {
		t.Fatalf("parts %+v %v, want 211 and 212 in the older release", parts, err)
	}
}

func TestRemovingASharedFileFreesAllItsEpisodes(t *testing.T) {
	s, ctx := sharedShow(t)
	s.take(t, "pack", "213", twoParts, 946)
	s.arrived(t, "pack", 946)
	eps, err := s.ReleaseEpisodes(ctx, "pack", 946)
	if err != nil || len(eps) != 2 {
		t.Fatalf("episodes %v %v", eps, err)
	}
	if err := s.DropTorrentFile(ctx, "pack", 946); err != nil {
		t.Fatal(err)
	}
	if got := s.onDisk(t); len(got) != 0 {
		t.Fatalf("on disk %v after the file went", got)
	}
	if n := count(t, s, `SELECT count(*) FROM file_episode`); n != 0 {
		t.Fatalf("%d episodes still point at the file", n)
	}
}

func TestASharedFileIsWantedAgainUntilEveryEpisodeWasSeen(t *testing.T) {
	s, ctx := sharedShow(t)
	if _, err := s.w.Exec(`INSERT INTO list_entry (anime_id, status, progress, local_updated_at) VALUES (235, 'CURRENT', 900, 1)`); err != nil {
		t.Fatal(err)
	}
	s.take(t, "pack", "213", twoParts, 946)
	s.arrived(t, "pack", 946)
	again := func() bool {
		entries, err := s.CacheEntries(ctx)
		if err != nil || len(entries) != 1 || !slices.Contains(entries[0].Also, "212") {
			t.Fatalf("entries %+v %v", entries, err)
		}
		return entries[0].Rewatch
	}
	if !again() {
		t.Fatal("a file for episodes already on the list is not known to be watched again")
	}
	for i, ep := range []int{212, 213} {
		if _, err := s.SavePlayback(ctx, PlaybackState{AnimeID: 235, EpKey: strconv.Itoa(ep), Position: 2700, Duration: 2705}); err != nil {
			t.Fatal(err)
		}
		if _, err := s.MarkWatched(ctx, 235, ep); err != nil {
			t.Fatal(err)
		}
		if got, want := again(), i == 0; got != want {
			t.Fatalf("after %d wanted again is %v, want %v", ep, got, want)
		}
	}
}

func (s *Store) sharedVideo(t *testing.T, eps ...string) {
	t.Helper()
	if _, err := s.w.Exec(`UPDATE episode SET runtime = 25 WHERE anime_id = 235`); err != nil {
		t.Fatal(err)
	}
	for _, ep := range eps {
		s.take(t, "pack", ep, twoParts, 946)
	}
	s.arrived(t, "pack", 946)
}

func (s *Store) watchTo(t *testing.T, ep string, position, length float64) bool {
	t.Helper()
	_, newly, err := s.SavePlaybackFinished(t.Context(), PlaybackState{AnimeID: 235, EpKey: ep, Position: position, Duration: length,
		Played: position, Catchup: true})
	if err != nil {
		t.Fatal(err)
	}
	return newly
}

func (s *Store) seenOf(t *testing.T) []string {
	t.Helper()
	played, err := s.playbackByEpisode(t.Context(), 235)
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for key, p := range played {
		if p.watched {
			out = append(out, key)
		}
	}
	return inOrder(out)
}

func TestFinishingASharedVideoFinishesAllItsEpisodes(t *testing.T) {
	for _, ep := range []string{"212", "213"} {
		s, ctx := sharedShow(t)
		s.sharedVideo(t, "212")
		if _, err := s.AddUpNext(ctx, 235, 213); err != nil {
			t.Fatal(err)
		}
		s.watchTo(t, ep, 1500, 3000)
		if got := s.seenOf(t); len(got) != 0 {
			t.Fatalf("half of the video from %s finished %v", ep, got)
		}
		if !s.watchTo(t, ep, 2980, 3000) {
			t.Fatalf("the end of the video from %s is not new", ep)
		}
		if got := s.seenOf(t); !slices.Equal(got, []string{"212", "213"}) {
			t.Fatalf("the end of the video from %s finished %v, want both", ep, got)
		}
		number, _ := strconv.Atoi(ep)
		if got, err := s.SeenInVideo(ctx, 235, number); err != nil || !slices.Equal(got, []int{212, 213}) {
			t.Fatalf("seen with %s: %v %v, want both", ep, got, err)
		}
		if left, err := s.UpNext(ctx); err != nil || len(left) != 0 {
			t.Fatalf("up next still holds %+v %v", left, err)
		}
		if s.watchTo(t, ep, 2990, 3000) {
			t.Fatalf("a second report at the end of %s counts again", ep)
		}
	}
}

func TestTheSecondHalfIsCountedWhenTheFirstWasSeenBefore(t *testing.T) {
	s, ctx := sharedShow(t)
	s.sharedVideo(t, "212")
	if _, err := s.MarkWatched(ctx, 235, 212); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.Exec(`INSERT INTO playback (anime_id, ep_key, watched, last_played_at) VALUES (235, '212', 1, 1)`); err != nil {
		t.Fatal(err)
	}
	if !s.watchTo(t, "212", 2980, 3000) {
		t.Fatal("the video brought the list nothing new, want episode 213")
	}
}

func TestASeparateCopyFinishesOnlyItself(t *testing.T) {
	cases := map[string]func(*testing.T, *Store) float64{
		"a short copy": func(t *testing.T, s *Store) float64 { return 1500 },
		"a file of the user": func(t *testing.T, s *Store) float64 {
			if _, err := s.w.Exec(`INSERT INTO local_file (path, size, modified, anime_id, episode, scanned_at) VALUES ('212.mkv', 1, 1, 235, 212, 1)`); err != nil {
				t.Fatal(err)
			}
			return 3000
		},
		"another release": func(t *testing.T, s *Store) float64 {
			s.take(t, "single", "212", "Detective Conan - 212.mkv", 0)
			return 3000
		},
	}
	for name, set := range cases {
		s, ctx := sharedShow(t)
		s.sharedVideo(t, "213")
		length := set(t, s)
		s.watchTo(t, "212", length-10, length)
		if got := s.seenOf(t); !slices.Equal(got, []string{"212"}) {
			t.Fatalf("%s finished %v, want 212 alone", name, got)
		}
		if got, err := s.SeenInVideo(ctx, 235, 212); err != nil || !slices.Equal(got, []int{212}) {
			t.Fatalf("%s was seen with %v %v", name, got, err)
		}
	}
}

func TestTheNextVideoFollowsASharedOne(t *testing.T) {
	s, ctx := sharedShow(t)
	s.sharedVideo(t, "212")
	next := func(from int) []Pick {
		picks, _, err := s.PlayOrder(ctx, 235, from, 2)
		if err != nil {
			t.Fatal(err)
		}
		return picks
	}
	for _, from := range []int{212, 213} {
		if got := next(from); len(got) != 2 || got[0].Episode != 214 || got[1].Episode != 215 {
			t.Fatalf("after %d comes %+v, want 214 and 215", from, got)
		}
	}
	if got := next(211); len(got) != 2 || got[0].Episode != 212 || got[1].Episode != 214 {
		t.Fatalf("after 211 comes %+v, want 212 and then 214", got)
	}
	if _, err := s.AddUpNext(ctx, 235, 213); err != nil {
		t.Fatal(err)
	}
	if got := next(212); got[0].Episode != 214 {
		t.Fatalf("213 on the list is played again after 212: %+v", got)
	}
}
