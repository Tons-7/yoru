package store

import (
	"context"
	"testing"
)

func TestQueueingAnEpisodeEndsItsWaitForABetterRelease(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 100, "RELEASING", 12)
	for ep := 7; ep <= 9; ep++ {
		if _, err := s.WaitSince(ctx, 100, ep); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.Enqueue(ctx, 100, 1, []int{7}); err != nil {
		t.Fatal(err)
	}
	if err := s.EnqueueRelease(ctx, 100, 1, 8, "abc", "Show - 08"); err != nil {
		t.Fatal(err)
	}
	waits, err := s.Waits(ctx, 0)
	if err != nil || len(waits) != 1 || waits[0].Episode != 9 {
		t.Fatalf("waits %+v, %v; want only episode 9 still held", waits, err)
	}
}
