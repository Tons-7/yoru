package engine

import (
	"testing"
	"time"

	"yoru/internal/bt"
)

func TestAPackLeadsWithOneEpisodeAtATime(t *testing.T) {
	f := newFixture(t, slowSeed)
	c := ctx(t)
	in, err := f.client.Inspect(c, f.magnet)
	if err != nil {
		t.Fatal(err)
	}
	added, err := f.client.Add(c, f.magnet, in.Details.Files[2])
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.client.Add(c, f.magnet, in.Details.Files[0]); err != nil {
		t.Fatal(err)
	}
	en, err := f.engine.entryByID(added.ID)
	if err != nil {
		t.Fatal(err)
	}
	want := func(when string, prios ...bt.PiecePriority) {
		t.Helper()
		for i, p := range prios {
			if got := en.t.Files()[i].Priority(); got != p {
				t.Fatalf("%s: file %d priority %v, want %v", when, i, got, p)
			}
		}
	}
	age := func(file int) {
		f.engine.mu.Lock()
		en.streamed[file] = time.Now().Add(-streamLeads - time.Second)
		f.engine.mu.Unlock()
		f.engine.prioritize(en)
	}
	first, later := bt.PiecePriorityHigh, bt.PiecePriorityNormal
	want("two episodes wanted", first, bt.PiecePriorityNone, later)

	if err := f.client.WaitLive(c, added.ID, 20*time.Second); err != nil {
		t.Fatal(err)
	}
	if err := f.client.PrewarmHead(c, added.ID, 2, 1000); err != nil {
		t.Fatal(err)
	}
	want("Yoru loading the later one's start", first, bt.PiecePriorityNone, later)
	if stats, _ := f.client.Stats(c, added.ID); stats.Lead == nil || *stats.Lead != 0 {
		t.Fatalf("stats lead %v, want file 0", stats.Lead)
	}

	readRange(t, f.client.StreamURL(added.ID, 2), 0, 999)
	want("watching the later one", later, bt.PiecePriorityNone, first)

	f.engine.streaming(en, 2, true)
	age(2)
	want("still reading it after two minutes", later, bt.PiecePriorityNone, first)
	f.engine.streaming(en, 2, false)
	age(2)
	want("after watching stopped", first, bt.PiecePriorityNone, later)

	if err := f.client.FileFirst(c, added.ID, 2); err != nil {
		t.Fatal(err)
	}
	want("the later one asked for first", later, bt.PiecePriorityNone, first)
	if stats, _ := f.client.Stats(c, added.ID); stats.First == nil || *stats.First != 2 {
		t.Fatalf("stats first %v, want file 2", stats.First)
	}
	if err := f.client.NoFileFirst(c, added.ID); err != nil {
		t.Fatal(err)
	}
	want("no longer asked for first", first, bt.PiecePriorityNone, later)
	if stats, _ := f.client.Stats(c, added.ID); stats.First != nil {
		t.Fatalf("stats first %v after clearing it", *stats.First)
	}

	if err := f.client.IncludeFile(c, added.ID, 0, false); err != nil {
		t.Fatal(err)
	}
	want("one episode left", bt.PiecePriorityNone, bt.PiecePriorityNone, later)
}
