package server

import (
	"bytes"
	"cmp"
	"context"
	"errors"
	"fmt"
	"image"
	"image/draw"
	"image/jpeg"
	_ "image/png"
	"io"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/sync/singleflight"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

const (
	artMost       = 12 << 20
	artPixels     = 40_000_000
	artOffered    = 4000
	artRefused    = 10 * time.Minute
	artUnanswered = 5 * time.Second
	artWait       = 40 * time.Second
	artSweepEvery = 64
)

var (
	artWidths       = []int{320, 640, 960, 1280, 1920}
	artRoom   int64 = 300 << 20
	artClean        = 10 * time.Minute
)

var artSlots = make(chan struct{}, 2)

var artLoads = map[string]chan struct{}{
	store.ArtKey:    make(chan struct{}, 6),
	store.ArtBanner: make(chan struct{}, 6),
	store.ArtCover:  make(chan struct{}, 6),
}

var artClient = &http.Client{
	Timeout: artWait,
	CheckRedirect: func(req *http.Request, via []*http.Request) error {
		if len(via) >= 3 || !store.ArtHost(req.URL.String()) {
			return http.ErrUseLastResponse
		}
		return nil
	},
}

type artCache struct {
	flight  singleflight.Group
	mu      sync.Mutex
	offered map[int][]store.ArtSource
	paused  map[string]time.Time
	written int
}

var errNoArt = errors.New("no picture")

func (a *artCache) offer(id int, sources []store.ArtSource) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.offered == nil || len(a.offered) >= artOffered {
		a.offered = map[int][]store.ArtSource{}
	}
	a.offered[id] = sources
}

func (a *artCache) offeredFor(id int) []store.ArtSource {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.offered[id]
}

func (a *artCache) justFailed(link string) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	return time.Now().Before(a.paused[link])
}

func (a *artCache) fail(link string, why error) {
	pause := artUnanswered
	if errors.Is(why, errNoArt) {
		pause = artRefused
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.paused == nil || len(a.paused) >= artOffered {
		a.paused = map[string]time.Time{}
	}
	a.paused[link] = time.Now().Add(pause)
}

func (s *Server) keyArts(ctx context.Context, media []anilist.Media) map[int]string {
	ids := make([]int, len(media))
	for i, m := range media {
		ids[i] = m.ID
	}
	keys, err := s.store.KeyArts(ctx, ids)
	if err != nil {
		s.log.Warn("key art", "err", err)
	}
	return keys
}

func (s *Server) artOf(m anilist.Media, key string) *store.Art {
	cover := cmp.Or(m.CoverImage.ExtraLarge, m.CoverImage.Large)
	s.arts.offer(m.ID, store.ArtSources(&key, m.BannerImage, cover))
	return store.ArtFor(m.ID, &key, m.BannerImage, cover)
}

func (s *Server) savedArt(ctx context.Context, id int) *store.Art {
	sources, err := s.store.ArtOf(ctx, id)
	if err != nil || len(sources) == 0 {
		return nil
	}
	return &store.Art{URL: fmt.Sprintf("/api/art/%d?v=%s", id, store.ArtVersion(sources[0].URL)), Kind: sources[0].Kind}
}

func artWidth(asked string) (int, bool) {
	if asked == "" {
		return artWidths[len(artWidths)-1], true
	}
	n, err := strconv.Atoi(asked)
	if err != nil || n <= 0 {
		return 0, false
	}
	for _, w := range artWidths {
		if n <= w {
			return w, true
		}
	}
	return artWidths[len(artWidths)-1], true
}

func (s *Server) art(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.PathValue("id"))
	width, ok := artWidth(r.URL.Query().Get("w"))
	if id == 0 || !ok {
		send(w, http.StatusBadRequest, map[string]any{"error": "id and w are numbers"})
		return
	}
	sources, err := s.store.ArtOf(r.Context(), id)
	if err != nil {
		s.fail(w, "art", err)
		return
	}
	for _, offered := range s.arts.offeredFor(id) {
		if !slices.Contains(sources, offered) {
			sources = append(sources, offered)
		}
	}
	promised := slices.IndexFunc(sources, func(a store.ArtSource) bool {
		return store.ArtVersion(a.URL) == r.URL.Query().Get("v")
	})
	if promised > 0 {
		sources[0], sources[promised] = sources[promised], sources[0]
	}
	for _, source := range sources {
		path, err := s.artFile(source, width)
		if err != nil {
			s.log.Debug("art", "anime", id, "kind", source.Kind, "err", err)
			continue
		}
		if s.sendArt(w, r, path, source) {
			return
		}
	}
	if len(sources) == 0 {
		send(w, http.StatusNotFound, map[string]any{"error": "There's no picture for this show."})
		return
	}
	send(w, http.StatusBadGateway, map[string]any{"error": "Couldn't load the picture. Try again later."})
}

func (s *Server) sendArt(w http.ResponseWriter, r *http.Request, path string, source store.ArtSource) bool {
	f, err := os.Open(path)
	if err != nil {
		return false
	}
	defer f.Close()
	head := make([]byte, 512)
	n, _ := io.ReadFull(f, head)
	if _, err := f.Seek(0, io.SeekStart); err != nil {
		return false
	}
	w.Header().Set("Content-Type", http.DetectContentType(head[:n]))
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("X-Yoru-Art", source.Kind)
	w.Header().Set("ETag", `"`+strings.TrimSuffix(filepath.Base(path), ".img")+`"`)
	if r.URL.Query().Get("v") == store.ArtVersion(source.URL) {
		w.Header().Set("Cache-Control", "private, max-age=2592000, immutable")
	} else {
		w.Header().Set("Cache-Control", "private, max-age=300")
	}
	http.ServeContent(w, r, "", time.Time{}, f)
	return true
}

func (s *Server) artFile(source store.ArtSource, width int) (string, error) {
	dir := filepath.Join(s.cfg.CacheDir, "thumbs", "art")
	link, name := source.URL, hashed(source.URL)
	sized := filepath.Join(dir, fmt.Sprintf("%s-%d.img", name, width))
	if touched(sized) {
		return sized, nil
	}
	whole := filepath.Join(dir, name+".img")
	if s.arts.justFailed(link) {
		return "", errors.New("failed a moment ago")
	}
	_, err, _ := s.arts.flight.Do(name, func() (any, error) {
		if touched(whole) {
			return nil, nil
		}
		ctx, cancel := detached(artWait)
		defer cancel()
		loads := artLoads[source.Kind]
		select {
		case loads <- struct{}{}:
			defer func() { <-loads }()
		case <-ctx.Done():
			return nil, ctx.Err()
		}
		body, err := loadArt(ctx, link)
		if err == nil {
			err = s.keepArt(dir, whole, body)
		}
		if err != nil {
			s.arts.fail(link, err)
		}
		return nil, err
	})
	if err != nil {
		return "", err
	}
	made, err, _ := s.arts.flight.Do(filepath.Base(sized), func() (any, error) {
		if touched(sized) {
			return sized, nil
		}
		artSlots <- struct{}{}
		defer func() { <-artSlots }()
		body, err := os.ReadFile(whole)
		if err != nil {
			return "", err
		}
		small, ok := shrink(body, width)
		if !ok {
			return whole, nil
		}
		return sized, s.keepArt(dir, sized, small)
	})
	if err != nil {
		return "", err
	}
	path, _ := made.(string)
	return path, nil
}

func hashed(link string) string { return deviceID(link) }

func touched(path string) bool {
	info, err := os.Stat(path)
	if err != nil || info.Size() == 0 {
		return false
	}
	if now := time.Now(); now.Sub(info.ModTime()) > time.Hour {
		os.Chtimes(path, now, now)
	}
	return true
}

func loadArt(ctx context.Context, link string) ([]byte, error) {
	if !store.ArtHost(link) {
		return nil, fmt.Errorf("%w: not a known host", errNoArt)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, link, nil)
	if err != nil {
		return nil, err
	}
	res, err := artClient.Do(req)
	if err != nil {
		return nil, err
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("%w: HTTP %d", errNoArt, res.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(res.Body, artMost+1))
	if err != nil {
		return nil, err
	}
	kind := http.DetectContentType(body)
	if len(body) > artMost || !strings.HasPrefix(kind, "image/") {
		return nil, fmt.Errorf("%w: %s, %d bytes", errNoArt, kind, len(body))
	}
	return body, nil
}

func (s *Server) keepArt(dir, path string, body []byte) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(dir, "new-*")
	if err != nil {
		return err
	}
	defer os.Remove(tmp.Name())
	_, err = tmp.Write(body)
	if err := errors.Join(err, tmp.Close()); err != nil {
		return err
	}
	if err := os.Rename(tmp.Name(), path); err != nil && !touched(path) {
		return err
	}
	s.arts.mu.Lock()
	s.arts.written++
	sweep := s.arts.written%artSweepEvery == 1
	s.arts.mu.Unlock()
	if sweep {
		go sweepArt(dir, artRoom)
	}
	return nil
}

func sweepArt(dir string, room int64) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	var files []fs.FileInfo
	var total int64
	for _, e := range entries {
		info, err := e.Info()
		if err != nil || !info.Mode().IsRegular() {
			continue
		}
		files = append(files, info)
		total += info.Size()
	}
	slices.SortFunc(files, func(a, b fs.FileInfo) int { return a.ModTime().Compare(b.ModTime()) })
	for _, info := range files {
		if total <= room || time.Since(info.ModTime()) < artClean {
			return
		}
		if os.Remove(filepath.Join(dir, info.Name())) == nil {
			total -= info.Size()
		}
	}
}

func shrink(body []byte, width int) ([]byte, bool) {
	size, _, err := image.DecodeConfig(bytes.NewReader(body))
	if err != nil || size.Width <= width || size.Width*size.Height > artPixels {
		return nil, false
	}
	whole, _, err := image.Decode(bytes.NewReader(body))
	if err != nil {
		return nil, false
	}
	bounds := whole.Bounds()
	from := image.NewRGBA(image.Rect(0, 0, bounds.Dx(), bounds.Dy()))
	draw.Draw(from, from.Bounds(), whole, bounds.Min, draw.Src)
	var out bytes.Buffer
	if err := jpeg.Encode(&out, averaged(from, width), &jpeg.Options{Quality: 88}); err != nil {
		return nil, false
	}
	return out.Bytes(), true
}

type span struct {
	first  int
	shares []float32
}

func spans(from, to int) []span {
	out := make([]span, to)
	step := float64(from) / float64(to)
	for i := range out {
		start, end := float64(i)*step, min(float64(i+1)*step, float64(from))
		first := int(start)
		out[i].first = first
		for at := first; at < from && float64(at) < end; at++ {
			part := min(end, float64(at+1)) - max(start, float64(at))
			out[i].shares = append(out[i].shares, float32(part/(end-start)))
		}
	}
	return out
}

func averaged(from *image.RGBA, width int) *image.RGBA {
	wide, high := from.Rect.Dx(), from.Rect.Dy()
	height := max((high*width+wide/2)/wide, 1)
	columns, rows := spans(wide, width), spans(high, height)
	narrow := make([]float32, width*high*3)
	for y := range high {
		line, row := from.Pix[y*from.Stride:], narrow[y*width*3:]
		for x, c := range columns {
			for i, share := range c.shares {
				at := (c.first + i) * 4
				row[x*3] += float32(line[at]) * share
				row[x*3+1] += float32(line[at+1]) * share
				row[x*3+2] += float32(line[at+2]) * share
			}
		}
	}
	out := image.NewRGBA(image.Rect(0, 0, width, height))
	sums := make([]float32, width*3)
	for y, r := range rows {
		clear(sums)
		for i, share := range r.shares {
			for x, v := range narrow[(r.first+i)*width*3 : (r.first+i+1)*width*3] {
				sums[x] += v * share
			}
		}
		line := out.Pix[y*out.Stride:]
		for x := range width {
			for c := range 3 {
				line[x*4+c] = uint8(min(sums[x*3+c]+0.5, 255))
			}
			line[x*4+3] = 255
		}
	}
	return out
}
