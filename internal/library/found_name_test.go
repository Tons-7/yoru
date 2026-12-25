package library

import (
	"testing"

	"yoru/internal/store"
)

func TestTheQueueNamesAReleaseThatWasFoundButSendsNothingYet(t *testing.T) {
	_, pref, _ := pipeline(t, newFakeEngine())
	d := NewDownloader(pref.store, pref, nil, discard())
	flight, ok := pref.beginFetch(1, 2)
	if !ok {
		t.Fatal("could not begin a fetch")
	}
	names := func() []string {
		items := []store.QueuedDownload{
			{AnimeID: 1, Episode: 2, EpKey: "2", State: "active"},
			{AnimeID: 1, Episode: 3, EpKey: "3", State: "active"},
			{AnimeID: 1, Episode: 2, EpKey: "2", State: "pending"},
		}
		d.NameFound(items)
		return []string{items[0].Found, items[1].Found, items[2].Found}
	}

	if got := names(); got[0] != "" {
		t.Fatalf("still searching, yet it names %q", got[0])
	}
	pref.setTorrent(flight, store.TorrentRecord{InfoHash: ep2Hash, AnimeID: 1, EpKey: "2",
		Title: "[Best] Sousou no Frieren - 02 [1080p]", Name: "Frieren 02.mkv"})
	if got := names(); got[0] != "[Best] Sousou no Frieren - 02 [1080p]" || got[1] != "" || got[2] != "" {
		t.Errorf("names = %q, want only the episode whose release was found", got)
	}
	if pref.takenOver(flight) {
		t.Error("looking at the queue took the download over, as pressing play does")
	}
	pref.endFetch(1, 2, flight)
	if got := names(); got[0] != "" {
		t.Errorf("the fetch ended, yet it names %q", got[0])
	}
}
