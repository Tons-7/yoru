package transcode

import (
	"context"
	"fmt"
	"image/jpeg"
	"log/slog"
	"maps"
	"math"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"yoru/internal/proc"
)

type Thumbnails struct {
	ctx    context.Context
	ffmpeg *tool
	log    *slog.Logger

	mu       sync.Mutex
	running  map[string]struct{}
	failed   map[string]time.Time
	partials map[string]*partial
	flattens bool
}

func (t *Thumbnails) flatten(ctx context.Context) string {
	t.mu.Lock()
	known := t.flattens
	t.mu.Unlock()
	if !known && !canToneMap(ctx, t.ffmpeg.path(), "zscale") {
		return ""
	}
	t.mu.Lock()
	t.flattens = true
	t.mu.Unlock()
	return ",setparams=color_primaries=bt2020:colorspace=bt2020nc," + toneMaps["zscale"]
}

func NewThumbnails(ctx context.Context, ffmpeg string, log *slog.Logger) *Thumbnails {
	return &Thumbnails{
		ctx:      ctx,
		ffmpeg:   newTool(absolute(ffmpeg)),
		log:      log,
		running:  map[string]struct{}{},
		failed:   map[string]time.Time{},
		partials: map[string]*partial{},
	}
}

type Sheet struct {
	Ready    bool    `json:"ready"`
	Interval float64 `json:"interval"`
	Columns  int     `json:"columns"`
	Rows     int     `json:"rows"`
	Count    int     `json:"count"`
	Width    int     `json:"width"`
	Height   int     `json:"height"`
	Partial  bool    `json:"partial,omitempty"`
	Have     string  `json:"have,omitempty"`
	Version  int     `json:"version,omitempty"`
	Working  bool    `json:"working,omitempty"`

	toneMap string
}

const (
	thumbWidth    = 160
	thumbTarget   = 144
	thumbDeadline = 5 * time.Minute
	thumbRetry    = time.Hour
	seekWorkers   = 4
	seekBatch     = 8
	layOutEvery   = time.Second
)

func sheetPath(dir string) string { return filepath.Join(dir, "thumbs.jpg") }

func sheetArgs(source, filter, part string) []string {
	args := append([]string{"-hide_banner", "-loglevel", "error", "-y", "-skip_frame", "nokey"}, Input(source)...)
	return append(args, "-vf", filter, "-frames:v", "1", "-q:v", "6", part)
}

func tail(out string) string {
	const keep = 300
	out = strings.TrimSpace(out)
	if len(out) <= keep {
		return out
	}
	return out[len(out)-keep:]
}

func PlanSheet(duration float64) Sheet {
	if duration <= 0 {
		return Sheet{}
	}

	interval := math.Max(2, math.Round(duration/thumbTarget))
	count := max(1, int(math.Ceil((duration-1)/interval)))
	columns := int(math.Ceil(math.Sqrt(float64(count))))
	rows := int(math.Ceil(float64(count) / float64(columns)))

	return Sheet{
		Interval: interval,
		Columns:  columns,
		Rows:     rows,
		Count:    count,
		Width:    thumbWidth,
	}
}

func (t *Thumbnails) Read(dir string, duration float64, aspect float64) (Sheet, bool) {
	plan := PlanSheet(duration)
	if plan.Count == 0 {
		return Sheet{}, false
	}
	plan.Height = tileHeight(aspect)
	if otherGrid(sheetPath(dir), plan) {
		os.Remove(sheetPath(dir))
	}

	if _, err := os.Stat(sheetPath(dir)); err != nil {
		if have := readPartial(dir); len(have) == plan.Count {
			plan.Ready, plan.Partial, plan.Have, plan.Version = true, true, have, strings.Count(have, "1")
		}
		t.mu.Lock()
		_, whole := t.running[dir]
		_, part := t.running[dir+"#partial"]
		t.mu.Unlock()
		plan.Working = whole || part
		return plan, false
	}
	plan.Ready = true
	return plan, true
}

func otherGrid(path string, plan Sheet) bool {
	f, err := os.Open(path)
	if err != nil {
		return false
	}
	defer f.Close()
	size, err := jpeg.DecodeConfig(f)
	return err == nil && (size.Width != plan.Columns*thumbWidth || size.Height != plan.Rows*plan.Height)
}

func SheetFile(dir string) string {
	for _, path := range []string{sheetPath(dir), partialSheet(dir)} {
		if _, err := os.Stat(path); err == nil {
			return path
		}
	}
	return ""
}

func tileHeight(aspect float64) int {
	if aspect <= 0 {
		aspect = 16.0 / 9.0
	}
	h := int(math.Round(float64(thumbWidth) / min(max(aspect, 0.25), 8)))
	if h%2 != 0 {
		h++
	}
	return h
}

func (t *Thumbnails) Generate(source, dir string, duration, aspect float64, hdr, lean bool) (working bool) {
	plan := PlanSheet(duration)
	if t == nil || plan.Count == 0 || source == "" {
		return false
	}
	if _, err := os.Stat(sheetPath(dir)); err == nil {
		return false
	}

	t.mu.Lock()
	_, filling := t.running[dir+"#partial"]
	if _, busy := t.running[dir]; busy || filling || time.Since(t.failed[dir]) < thumbRetry {
		t.mu.Unlock()
		return busy || filling
	}
	t.running[dir] = struct{}{}
	t.mu.Unlock()

	go func() {
		defer func() {
			t.mu.Lock()
			delete(t.running, dir)
			t.mu.Unlock()
		}()

		seeking, stop := context.WithTimeout(t.ctx, thumbDeadline)
		started := time.Now()
		if hdr {
			plan.toneMap = t.flatten(seeking)
		}
		workers := seekWorkers
		if lean {
			workers = 1
		}
		seeked := t.seekTiles(seeking, source, dir, plan, tileHeight(aspect), workers)
		stop()
		if seeked {
			t.log.Info("scrub previews ready", "frames", plan.Count, "took", time.Since(started).Round(100*time.Millisecond))
			return
		}
		if !strings.Contains(readPartial(dir), "1") {
			t.dropPartial(dir)
		}

		if t.ctx.Err() != nil {
			return
		}
		ctx, cancel := context.WithTimeout(t.ctx, thumbDeadline)
		defer cancel()

		part := filepath.Join(dir, "thumbs.part.jpg")
		filter := fmt.Sprintf("tpad=stop_mode=clone:stop_duration=%g,fps=1/%g,scale=%d:%d%s,tile=%dx%d",
			duration, plan.Interval, thumbWidth, tileHeight(aspect), plan.toneMap, plan.Columns, plan.Rows)

		out, err := proc.Background(exec.CommandContext(ctx, t.ffmpeg.path(), sheetArgs(source, filter, part)...)).CombinedOutput()
		if err != nil {
			t.log.Warn("scrub previews", "err", err, "detail", tail(string(out)))
			os.Remove(part)
			t.mu.Lock()
			maps.DeleteFunc(t.failed, func(_ string, at time.Time) bool { return time.Since(at) >= thumbRetry })
			t.failed[dir] = time.Now()
			t.mu.Unlock()
			return
		}

		if err := renameSoon(part, sheetPath(dir)); err != nil {
			t.log.Warn("scrub previews", "err", err)
			return
		}
		t.dropPartial(dir)
		t.log.Info("scrub previews ready",
			"frames", plan.Count, "took", time.Since(started).Round(time.Second))
	}()
	return true
}

func (t *Thumbnails) seekTiles(ctx context.Context, source, dir string, plan Sheet, height, workerCount int) bool {
	if err := os.MkdirAll(filepath.Join(dir, "tiles"), 0o755); err != nil {
		return false
	}
	var failed atomic.Bool
	todo := make(chan []int)
	var workers sync.WaitGroup
	for range workerCount {
		workers.Go(func() {
			for batch := range todo {
				if failed.Load() || ctx.Err() != nil {
					continue
				}
				if t.seekBatchTiles(ctx, source, dir, plan, height, batch) == nil {
					continue
				}
				for _, i := range batch {
					if err := t.seekBatchTiles(ctx, source, dir, plan, height, []int{i}); err != nil {
						t.log.Debug("scrub preview by seeking", "tile", i, "err", err)
						failed.Store(true)
						break
					}
				}
			}
		})
	}
	done := make(chan struct{})
	var painter sync.WaitGroup
	painter.Go(func() {
		tick := time.NewTicker(layOutEvery)
		defer tick.Stop()
		for {
			select {
			case <-done:
				return
			case <-tick.C:
				if err := layOut(dir, plan, height); err != nil {
					t.log.Debug("scrub previews so far", "err", err)
				}
			}
		}
	})
	var batch []int
	for i := range plan.Count {
		if _, err := os.Stat(tilePath(dir, i)); err == nil {
			continue
		}
		if batch = append(batch, i); len(batch) == seekBatch {
			todo <- batch
			batch = nil
		}
	}
	if len(batch) > 0 {
		todo <- batch
	}
	close(todo)
	workers.Wait()
	close(done)
	painter.Wait()

	if err := layOut(dir, plan, height); err != nil || failed.Load() || ctx.Err() != nil {
		return false
	}
	if strings.Contains(readPartial(dir), "0") {
		return false
	}
	if err := renameSoon(partialSheet(dir), sheetPath(dir)); err != nil {
		t.log.Warn("scrub previews", "err", err)
		return false
	}
	t.dropPartial(dir)
	return true
}

func (t *Thumbnails) seekBatchTiles(ctx context.Context, source, dir string, plan Sheet, height int, batch []int) error {
	args := []string{"-hide_banner", "-loglevel", "error", "-y"}
	for _, i := range batch {
		args = append(args, "-threads", "2", "-skip_frame", "nokey", "-ss", fmt.Sprintf("%.3f", float64(i)*plan.Interval), "-noaccurate_seek")
		args = append(args, Input(source)...)
	}
	scale := fmt.Sprintf("scale=%d:%d%s", thumbWidth, height, plan.toneMap)
	for n, i := range batch {
		args = append(args, "-map", fmt.Sprintf("%d:V:0", n), "-frames:v", "1", "-vf", scale, "-q:v", "6",
			strings.TrimSuffix(tilePath(dir, i), ".jpg")+".part.jpg")
	}
	said, err := proc.Background(exec.CommandContext(ctx, t.ffmpeg.path(), args...)).CombinedOutput()
	for _, i := range batch {
		part := strings.TrimSuffix(tilePath(dir, i), ".jpg") + ".part.jpg"
		if st, statErr := os.Stat(part); err != nil || statErr != nil || st.Size() == 0 {
			os.Remove(part)
			if err == nil {
				err = fmt.Errorf("tile %d came out empty", i)
			}
			continue
		}
		if renameErr := renameSoon(part, tilePath(dir, i)); renameErr != nil && err == nil {
			err = renameErr
		}
	}
	if err != nil {
		return fmt.Errorf("no picture: %v: %s", err, tail(string(said)))
	}
	return nil
}
