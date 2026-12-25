package transcode

import (
	"bytes"
	"context"
	"image"
	"image/jpeg"
	"io"
	"log/slog"
	"math"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"
)

func TestPartialSheetFromThePartsOnDisk(t *testing.T) {
	ffmpeg, _ := binaries(t)
	dir := t.TempDir()
	clip := filepath.Join(dir, "clip.mkv")
	if b, err := exec.Command(ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
		"-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24:duration=120",
		"-c:v", "libx264", "-preset", "ultrafast", "-g", "48", "-sc_threshold", "0", clip).CombinedOutput(); err != nil {
		t.Fatalf("clip: %v: %s", err, b)
	}
	whole, err := os.ReadFile(clip)
	if err != nil {
		t.Fatal(err)
	}
	size := int64(len(whole))
	have := []Span{{0, 64 << 10}, {size * 40 / 100, size * 70 / 100}}
	holey := make([]byte, size)
	for _, s := range have {
		copy(holey[s.From:s.To], whole[s.From:s.To])
	}
	downloading := filepath.Join(dir, "downloading.mkv")
	if err := os.WriteFile(downloading, holey, 0o644); err != nil {
		t.Fatal(err)
	}

	const duration, aspect = 120.0, 16.0 / 9.0
	quiet := slog.New(slog.NewTextHandler(io.Discard, nil))
	partDir, wholeDir := filepath.Join(dir, "partial"), filepath.Join(dir, "whole")
	th := NewThumbnails(t.Context(), ffmpeg, quiet)
	plan, h := PlanSheet(duration), tileHeight(aspect)
	made, _, err := th.fill(context.Background(), &partial{failed: map[int]time.Time{}}, downloading, partDir, plan, h, have)
	if err != nil {
		t.Fatal(err)
	}
	if err := layOut(partDir, plan, h); err != nil {
		t.Fatal(err)
	}
	sheet, ready := th.Read(partDir, duration, aspect)
	if ready || !sheet.Ready || !sheet.Partial || sheet.Version != made {
		t.Fatalf("read = %+v, %v; want a partial sheet of the %d tiles made", sheet, ready, made)
	}
	for i := range plan.Count {
		at := float64(i) * plan.Interval / duration
		if sheet.Have[i] == '1' && (at < 0.35 || at > 0.75) {
			t.Errorf("tile %d at %.0f%% made from a hole", i, at*100)
		}
		if sheet.Have[i] == '0' && at > 0.45 && at < 0.65 {
			t.Errorf("tile %d at %.0f%% missing though on disk", i, at*100)
		}
	}

	th.Generate(clip, wholeDir, duration, aspect, false, false)
	if err := os.MkdirAll(wholeDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var full image.Image
	for deadline := time.Now().Add(time.Minute); full == nil && time.Now().Before(deadline); time.Sleep(100 * time.Millisecond) {
		full = decodeJPEG(sheetPath(wholeDir))
	}
	part := decodeJPEG(partialSheet(partDir))
	if full == nil || part == nil {
		t.Fatal("a sheet is missing")
	}
	for i := range plan.Count {
		if sheet.Have[i] != '1' {
			continue
		}
		x0, y0 := (i%plan.Columns)*thumbWidth, (i/plan.Columns)*h
		var diff, n float64
		for y := y0; y < y0+h; y += 4 {
			for x := x0; x < x0+thumbWidth; x += 4 {
				a, _, _, _ := full.At(x, y).RGBA()
				b, _, _, _ := part.At(x, y).RGBA()
				diff += math.Abs(float64(a)-float64(b)) / 257
				n++
			}
		}
		if diff/n > 12 {
			t.Errorf("tile %d differs from the whole file's (mean %.0f)", i, diff/n)
		}
	}
}

func decodeJPEG(path string) image.Image {
	f, err := os.Open(path)
	if err != nil {
		return nil
	}
	defer f.Close()
	img, err := jpeg.Decode(f)
	if err != nil {
		return nil
	}
	return img
}

func TestLeadingUpTakesTheLastCluster(t *testing.T) {
	clusters := []cluster{{at: 100, end: 200, time: 10}, {at: 200, end: 300, time: 15}}
	all := []Span{{0, 300}}
	if from, to, ok := leadingUp(clusters, all, all, 17, 300); !ok || from != 100 || to != 300 {
		t.Errorf("leadingUp at the end = %d, %d, %v; want 100, 300, true", from, to, ok)
	}
	if _, _, ok := leadingUp(clusters, all, all, 17, 1000); ok {
		t.Error("leadingUp with the bytes after the last cluster unknown went ahead")
	}
	if _, _, ok := leadingUp(clusters, []Span{{0, 400}}, all, 17, 1000); ok {
		t.Error("leadingUp went ahead over bytes on disk that no scan has read")
	}
	if from, to, ok := leadingUp(clusters, []Span{{150, 300}}, all, 17, 300); !ok || from != 200 || to != 300 {
		t.Errorf("leadingUp with half the cluster before missing = %d, %d, %v; want 200, 300, true", from, to, ok)
	}
}

func TestScanFindsAHeaderAcrossTheEdge(t *testing.T) {
	head := []byte{0x1F, 0x43, 0xB6, 0x75, 0x01, 0, 0, 0, 0, 0, 0x10, 0, 0xBF, 0x84, 1, 2, 3, 4, 0xE7, 0x82, 0x03, 0xE8, 0xA3}
	data := make([]byte, 8192)
	copy(data[1000:], head)
	got, reached := scanClusters(context.Background(), bytes.NewReader(data), Span{1020, 8192}, 1_000_000)
	if len(got) != 1 || got[0].at != 1000 || got[0].time != 1 || reached != 8192 {
		t.Errorf("clusters = %+v up to %d, want one at 1000, 1 s", got, reached)
	}
	data[1000+len(head)-1] = 0x42
	if got, _ := scanClusters(context.Background(), bytes.NewReader(data), Span{1020, 8192}, 1_000_000); len(got) != 0 {
		t.Errorf("a look-alike in frame data = %+v, want none", got)
	}
	stopped, cancel := context.WithCancel(context.Background())
	cancel()
	if got, reached := scanClusters(stopped, bytes.NewReader(data), Span{1020, 8192}, 1_000_000); len(got) != 0 || reached > 1020 {
		t.Errorf("stopped before it began: %+v up to %d", got, reached)
	}
}

func TestCovered(t *testing.T) {
	have := []Span{{0, 100}, {200, 300}}
	for _, c := range []struct {
		from, to int64
		want     bool
	}{{0, 100, true}, {10, 90, true}, {200, 300, true}, {50, 101, false}, {90, 210, false}, {100, 200, false}, {300, 310, false}, {250, 250, true}} {
		if got := covered(have, c.from, c.to); got != c.want {
			t.Errorf("%d-%d covered: %v", c.from, c.to, got)
		}
	}
	if covered(nil, 0, 1) {
		t.Error("nothing on disk covers something")
	}
}

func TestDroppingThePartialSheetKeepsTheWholeOne(t *testing.T) {
	dir := t.TempDir()
	th := NewThumbnails(t.Context(), "", slog.New(slog.NewTextHandler(io.Discard, nil)))
	th.partials[dir] = &partial{failed: map[int]time.Time{}}
	os.MkdirAll(filepath.Join(dir, "tiles"), 0o755)
	for _, p := range []string{tilePath(dir, 0), partialSheet(dir), partialIndex(dir), sheetPath(dir)} {
		if err := os.WriteFile(p, []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	th.dropPartial(dir)
	for _, gone := range []string{filepath.Join(dir, "tiles"), partialSheet(dir), partialIndex(dir)} {
		if _, err := os.Stat(gone); err == nil {
			t.Errorf("%s was left", gone)
		}
	}
	if _, err := os.Stat(sheetPath(dir)); err != nil {
		t.Error("the whole sheet went too")
	}
	if th.partials[dir] != nil {
		t.Error("the part-way state is still kept")
	}
}

func TestUnscannedAndMerge(t *testing.T) {
	done := mergeSpans([]Span{{50, 60}, {0, 10}, {8, 20}})
	if len(done) != 2 || done[0] != (Span{0, 20}) || done[1] != (Span{50, 60}) {
		t.Fatalf("merged = %v", done)
	}
	got := unscanned(Span{5, 70}, done)
	if len(got) != 2 || got[0] != (Span{20, 50}) || got[1] != (Span{60, 70}) {
		t.Errorf("unscanned = %v, want [20,50) and [60,70)", got)
	}
}
