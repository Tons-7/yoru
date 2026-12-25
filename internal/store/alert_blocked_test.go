package store

import (
	"context"
	"testing"
)

func TestAFollowedShowSaysWhyItStaysQuiet(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	want := map[int]FollowState{
		1: {Because: "dropped"},
		2: {Because: "completed"},
		3: {On: true, Because: "followed", Tracked: true},
	}
	for id, status := range map[int]string{1: "DROPPED", 2: "COMPLETED", 3: "PAUSED"} {
		if _, err := s.ImportList(ctx, []Anime{{ID: id, Romaji: "Show"}}, []Entry{{ID: id, AnimeID: id, Status: &status}}, ImportMerge); err != nil {
			t.Fatal(err)
		}
		if err := s.SetNotify(ctx, id, true); err != nil {
			t.Fatal(err)
		}
		if got, err := s.FollowOf(ctx, id); err != nil || got != want[id] {
			t.Errorf("%s: %+v %v, want %+v", status, got, err, want[id])
		}
	}
	if err := s.SetNotify(ctx, 1, false); err != nil {
		t.Fatal(err)
	}
	if got, _ := s.FollowOf(ctx, 1); got != (FollowState{}) {
		t.Errorf("turned off by hand: %+v, want no reason", got)
	}
}
