package library

import (
	"context"
	"encoding/json"
	"io/fs"
	"log/slog"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/match"
	"yoru/internal/parse"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

const (
	minEpisodeBytes = 20 << 20
	minShortBytes   = 4 << 20
)

var sampleFile = regexp.MustCompile(`(?i)(?:^|[^a-z])(?:sample|trailer|preview|nc(?:op|ed)|(?:op|ed|pv|cm|menu)[\s_.\-]*\d*(?:[^a-z0-9]|$))`)

func shortEpisode(path string) bool {
	name := strings.TrimSuffix(filepath.Base(path), filepath.Ext(path))
	if sampleFile.MatchString(name) {
		return false
	}
	rel := parse.Parse(name)
	_, numbered := bareEpisode(name)
	return !rel.Special && (rel.Episode > 0 || numbered)
}

var skipDir = map[string]bool{
	"extras": true, "specials.disabled": true, "sample": true,
	"samples": true, "trailers": true, "featurettes": true,
	"$recycle.bin": true, "system volume information": true,
	".git": true, "@eadir": true,
}

type Scanner struct {
	store    *store.Store
	log      *slog.Logger
	cacheDir string

	mu   sync.Mutex
	last *ScanReport
}

func (s *Scanner) WithCacheDir(dir string) *Scanner {
	if abs, err := filepath.Abs(dir); err == nil {
		s.cacheDir = abs
	}
	return s
}

func (s *Scanner) LastReport() *ScanReport {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.last
}

func NewScanner(s *store.Store, log *slog.Logger) *Scanner {
	return &Scanner{store: s, log: log}
}

type ScanReport struct {
	Roots     []string `json:"roots"`
	Seen      int      `json:"seen"`
	Video     int      `json:"video"`
	Matched   int      `json:"matched"`
	Unmatched int      `json:"unmatched"`
	Missing   int      `json:"missing"`
	Took      string   `json:"took"`
	Errors    []string `json:"errors,omitempty"`
}

func (s *Scanner) Roots(ctx context.Context) ([]string, error) { return libraryRoots(ctx, s.store) }

func libraryRoots(ctx context.Context, st *store.Store) ([]string, error) {
	raw, err := st.Setting(ctx, "library.paths")
	if err != nil || strings.TrimSpace(raw) == "" {
		return nil, err
	}

	var paths []string
	if err := json.Unmarshal([]byte(raw), &paths); err != nil {
		return nil, err
	}

	out := make([]string, 0, len(paths))
	for _, p := range paths {
		if p = strings.TrimSpace(p); p != "" {
			out = append(out, filepath.Clean(p))
		}
	}
	return out, nil
}

func rootAway(ctx context.Context, st *store.Store) bool {
	roots, err := libraryRoots(ctx, st)
	return err != nil || slices.ContainsFunc(roots, func(root string) bool {
		_, err := os.Stat(root)
		return err != nil
	})
}

func (s *Scanner) onlyEpisode(ctx context.Context, f store.LocalFile) bool {
	if f.AnimeID == 0 || f.Episode != 0 || parse.Parse(parse.BaseName(f.Path)).Special {
		return false
	}
	total, err := s.store.EpisodeCount(ctx, f.AnimeID)
	if err != nil || total > 1 {
		return false
	}
	format := s.store.Format(ctx, f.AnimeID)
	return total == 1 || format != nil && strings.EqualFold(*format, "MOVIE")
}

func (s *Scanner) ownNumber(ctx context.Context, f *store.LocalFile) bool {
	if f.Episode == 0 {
		return true
	}
	if parse.Parse(parse.BaseName(f.Path)).Special {
		if format := s.store.Format(ctx, f.AnimeID); format != nil && series(format) {
			f.AnimeID, f.Confidence = 0, 0
			return false
		}
		return true
	}
	if f.Season < 2 {
		return true
	}
	titles, err := s.store.SearchTitles(ctx, f.AnimeID)
	if err != nil || slices.ContainsFunc(titles, statesSeason) {
		return true
	}
	number, fromStart := s.store.NumberInEntry(ctx, f.AnimeID, f.Season, f.Episode)
	if !fromStart {
		return true
	}
	if number == 0 {
		f.AnimeID, f.Confidence = 0, 0
		return false
	}
	f.Episode = number
	return true
}

func statesSeason(title string) bool {
	n, _ := parse.NumeralSeason(title)
	return n > 0 || parse.SeasonOf(title) > 0
}

func (s *Scanner) Scan(ctx context.Context, ix *match.Index) (ScanReport, error) {
	start := time.Now()

	roots, err := s.Roots(ctx)
	if err != nil {
		return ScanReport{}, err
	}
	rep := ScanReport{Roots: roots}
	if len(roots) == 0 {
		rep.Missing, err = s.store.SweepOutside(ctx, nil)
		if err != nil {
			return rep, err
		}
		rep.Took = time.Since(start).Round(time.Millisecond).String()
		return rep, nil
	}

	boosts, err := s.store.MatchBoosts(ctx)
	if err != nil {
		s.log.Warn("match boosts", "err", err)
	}

	var found []store.LocalFile
	var walked, resolved, unread []string
	allReachable := true
	for _, root := range roots {
		if err := ctx.Err(); err != nil {
			return rep, err
		}
		real := root
		if r, err := filepath.EvalSymlinks(root); err == nil {
			real = r
		} else if _, err := os.Stat(root); err != nil {
			allReachable = false
		}
		resolved = append(resolved, real)
		files, seen, failed, err := s.walk(ctx, real)
		rep.Seen += seen
		if err != nil {
			rep.Errors = append(rep.Errors, root+": "+err.Error())
			continue
		}
		if holds, err := os.ReadDir(real); runtime.GOOS != "windows" && err == nil && len(holds) == 0 && s.store.HoldsLocal(ctx, real) {
			rep.Errors = append(rep.Errors, root+": empty now; its files were left as they were")
			continue
		}
		found = append(found, files...)
		for _, f := range failed {
			rep.Errors = append(rep.Errors, f+": not readable; its files were left as they were")
		}
		unread = append(unread, failed...)
		walked = append(walked, real)
	}
	rep.Video = len(found)

	for i := range found {
		if identify(&found[i], ix, boosts, resolved...) && s.ownNumber(ctx, &found[i]) {
			rep.Matched++
		} else {
			rep.Unmatched++
		}
		if s.onlyEpisode(ctx, found[i]) {
			found[i].Episode = 1
		}
	}

	stamp, err := s.store.NextScanStamp(ctx)
	if err != nil {
		return rep, err
	}
	failed := func(err error) (ScanReport, error) {
		rep.Errors = append(rep.Errors, "saving the scan: "+err.Error())
		rep.Took = time.Since(start).Round(time.Millisecond).String()
		published := rep
		s.mu.Lock()
		s.last = &published
		s.mu.Unlock()
		return rep, err
	}
	if _, err := s.store.SaveLocalFiles(ctx, stamp, found); err != nil {
		return failed(err)
	}
	if rep.Missing, err = s.store.SweepLocal(ctx, stamp, walked, unread...); err != nil {
		return failed(err)
	}
	if allReachable {
		outside, err := s.store.SweepOutside(ctx, resolved)
		if err != nil {
			return failed(err)
		}
		rep.Missing += outside
	}
	rep.Took = time.Since(start).Round(time.Millisecond).String()
	published := rep
	s.mu.Lock()
	s.last = &published
	s.mu.Unlock()

	s.log.Info("library scan", "roots", len(roots), "video", rep.Video,
		"matched", rep.Matched, "unmatched", rep.Unmatched,
		"missing", rep.Missing, "took", rep.Took)
	return rep, nil
}

func (s *Scanner) walk(ctx context.Context, root string) (out []store.LocalFile, seen int, failed []string, err error) {
	visited := map[string]bool{}
	var caches []string
	if s.cacheDir != "" {
		caches = append(caches, s.cacheDir)
		if real, err := filepath.EvalSymlinks(s.cacheDir); err == nil {
			caches = append(caches, real)
		}
	}
	err = s.walkInto(ctx, root, root, caches, visited, &out, &seen, &failed)
	return out, seen, failed, err
}

func (s *Scanner) walkInto(ctx context.Context, root, dir string, caches []string, visited map[string]bool, out *[]store.LocalFile, seen *int, failed *[]string) error {
	if visited[dir] {
		return nil
	}
	visited[dir] = true
	cached := func(path string) bool {
		return slices.ContainsFunc(caches, func(cache string) bool { return torrent.Within(cache, path) })
	}
	return filepath.WalkDir(dir, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			if path == root {
				return err
			}
			s.log.Debug("skip path", "path", path, "err", err)
			if d != nil && d.IsDir() {
				*failed = append(*failed, path)
				return fs.SkipDir
			}
			return nil
		}
		if ctx.Err() != nil {
			return ctx.Err()
		}

		if d.Type()&(fs.ModeSymlink|fs.ModeIrregular) != 0 {
			sep := string(filepath.Separator)
			if path == dir {
				if !strings.HasSuffix(dir, sep) {
					return s.walkInto(ctx, root, dir+sep, caches, visited, out, seen, failed)
				}
				return nil
			}
			target, err := filepath.EvalSymlinks(path)
			var info fs.FileInfo
			if err == nil {
				info, err = os.Stat(target)
			}
			switch {
			case err != nil:
				if s.store.HoldsLocal(ctx, path) {
					*failed = append(*failed, path)
				}
			case info.IsDir():
				if !visited["target:"+target] {
					visited["target:"+target] = true
					return s.walkInto(ctx, root, path+sep, caches, visited, out, seen, failed)
				}
			case d.Type()&fs.ModeSymlink != 0 && !cached(target):
				*seen++
				*out = appendVideo(*out, path, info)
			}
			return nil
		}
		if d.IsDir() {
			name := strings.ToLower(d.Name())
			if skipDir[name] && filepath.Clean(path) != filepath.Clean(root) ||
				strings.HasPrefix(name, ".") && !strings.HasPrefix(name, ".hack") && path != dir {
				return fs.SkipDir
			}
			if cached(path) {
				return fs.SkipDir
			}
			return nil
		}

		*seen++
		if info, err := d.Info(); err == nil {
			*out = appendVideo(*out, path, info)
		}
		return nil
	})
}

func appendVideo(out []store.LocalFile, path string, info fs.FileInfo) []store.LocalFile {
	if !parse.VideoExt(strings.ToLower(filepath.Ext(path))) || info.Size() < minShortBytes ||
		info.Size() < minEpisodeBytes && !shortEpisode(path) {
		return out
	}
	return append(out, store.LocalFile{Path: path, Size: info.Size(), Modified: info.ModTime().Unix()})
}

func bareEpisode(name string) (int, bool) {
	trimmed := strings.TrimSpace(name)
	if trimmed == "" || len(trimmed) > 4 {
		return 0, false
	}
	for _, r := range trimmed {
		if r < '0' || r > '9' {
			return 0, false
		}
	}
	n, err := strconv.Atoi(trimmed)
	return n, err == nil && n > 0
}

var numberFirst = regexp.MustCompile(`(?i)^(?:\[[^\]]*\]\s*)*(?:S\d{1,2}E(\d{1,4})(?:v\d)?[\s._-]+|(\d{1,3})(?:v\d)?(?:\s+-\s+|\.\s+))\S`)

func numberBeforeTitle(name string, rel parse.Release) (int, bool) {
	m := numberFirst.FindStringSubmatch(name)
	if m == nil {
		return 0, false
	}
	n, _ := strconv.Atoi(m[1] + m[2])
	return n, n > 0 && (rel.Episode == 0 || rel.Episode == n)
}

func showFolder(path string, roots []string) parse.Release {
	folder := filepath.Dir(path)
	rel := parse.Parse(filepath.Base(folder))
	if rel.Title == "" && parse.SeasonOf(filepath.Base(folder)) > 0 && !slices.Contains(roots, folder) {
		rel.Title = parse.Parse(filepath.Base(filepath.Dir(folder))).Title
	}
	return rel
}

func identify(f *store.LocalFile, ix *match.Index, boosts map[int]float64, roots ...string) bool {
	name := strings.TrimSuffix(filepath.Base(f.Path), filepath.Ext(f.Path))
	rel := parse.Parse(name)

	f.Title = rel.Title
	f.Episode = rel.Episode
	f.Season = rel.Season
	f.Resolution = rel.Resolution
	f.Group = rel.Group

	if n, ok := bareEpisode(name); ok {
		f.Title, f.Episode = "", n
	}

	parent := showFolder(f.Path, roots)
	if f.Title == "" && parent.Title != "" {
		f.Title = parent.Title
		if f.Episode == 0 {
			f.Episode = parent.Episode
		}
	}
	if f.Season == 0 {
		f.Season = parent.Season
	}
	if n, ok := numberBeforeTitle(name, rel); ok && f.Title != "" && parent.Title != "" {
		named := *f
		named.Title, named.Episode = parent.Title, n
		if place(&named, ix, boosts) {
			*f = named
			return true
		}
	}
	return place(f, ix, boosts)
}

func place(f *store.LocalFile, ix *match.Index, boosts map[int]float64) bool {
	if ix == nil || f.Title == "" {
		return false
	}

	query := match.Query{
		Title:   f.Title,
		Season:  f.Season,
		Episode: f.Episode,
		Boost:   boosts,
	}
	res, ok := ix.Match(query)
	if query.Year = yearOf(f.Path); query.Year > 0 && f.Season <= 1 {
		if dated, found := ix.Match(query); found && !dated.Ambiguous() && slices.Contains(dated.Reasons, "year matches") {
			res, ok = dated, true
		}
	}
	if ok && f.Season > 1 && !slices.Contains(res.Reasons, "season matches") {
		query.Year, query.Boost = 0, nil
		if named, found := ix.Match(query); found && !named.Ambiguous() && slices.Contains(named.Reasons, "season matches") {
			res = named
		}
	}
	if n, _ := parse.NumeralSeason(f.Title); n > 1 && f.Season == 0 {
		query.Season, query.Year, query.Boost = n, 0, nil
		if named, found := ix.Match(query); found && !named.Ambiguous() && slices.Contains(named.Reasons, "season matches") {
			res, ok = named, true
		}
	}
	if !ok || res.Ambiguous() {
		return false
	}

	f.AnimeID = res.MediaID
	f.Confidence = scanConfidence(res.Score)
	return true
}

func yearOf(path string) int {
	folder := filepath.Dir(path)
	names := []string{filepath.Base(path), filepath.Base(folder)}
	if parse.SeasonOf(filepath.Base(folder)) > 0 {
		names = append(names, filepath.Base(filepath.Dir(folder)))
	}
	for _, name := range names {
		if from, to := yearsStated(name); from > 0 {
			if from == to {
				return from
			}
			return 0
		}
	}
	return 0
}

func scanConfidence(score float64) float64 {
	return min(score/40, 0.99)
}
