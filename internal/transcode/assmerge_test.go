package transcode

import (
	"strings"
	"testing"
)

const mergeHead = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"

func TestMergeASSUnionsInTimeOrder(t *testing.T) {
	start := mergeHead +
		"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n" +
		"Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,two\n"
	window := mergeHead +
		"Dialogue: 0,0:04:00.00,0:04:02.00,Default,,0,0,0,,late\n" +
		"Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,two\n" +
		"Dialogue: 0,0:03:59.00,0:04:00.00,Default,,0,0,0,,before late\n"

	got := mergeASS(start, window)
	_, events := splitASS(got)
	want := []string{"one", "two", "before late", "late"}
	if len(events) != len(want) {
		t.Fatalf("events = %q", events)
	}
	for i, w := range want {
		if !strings.HasSuffix(events[i], ","+w) {
			t.Errorf("event %d = %q, want %q", i, events[i], w)
		}
	}
	if !strings.HasPrefix(got, "[Script Info]") || strings.Count(got, "[Events]") != 1 {
		t.Errorf("header mangled:\n%s", got)
	}
	if again := mergeASS(got, window); again != got {
		t.Error("merging a read already included changed the track")
	}
}

func TestMergeASSKeepsOneOfEachIdenticalLine(t *testing.T) {
	sign := `Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{\blur2}sign` + "\n"
	glow := `Dialogue: 1,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{\blur2}sign` + "\n"
	_, events := splitASS(mergeASS(mergeHead+sign+sign+glow, mergeHead+sign))
	if len(events) != 2 || !strings.HasPrefix(events[0], "Dialogue: 0,") || !strings.HasPrefix(events[1], "Dialogue: 1,") {
		t.Errorf("events = %q, want each distinct layer once", events)
	}
}

func TestMergeASSIntoNothingIsTheRead(t *testing.T) {
	if got := mergeASS("", mergeHead); got != mergeHead {
		t.Errorf("got %q", got)
	}
}

func TestEventStartSortsHours(t *testing.T) {
	a := eventStart("Dialogue: 0,9:59:59.00,x")
	b := eventStart("Dialogue: 0,10:00:00.00,x")
	if a >= b {
		t.Errorf("%q !< %q", a, b)
	}
}
