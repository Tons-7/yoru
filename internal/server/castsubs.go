package server

import (
	"bytes"
	"context"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/player"
	"yoru/internal/transcode"
)

func textTracks(session *transcode.Session) []transcode.Stream {
	var out []transcode.Stream
	for _, sub := range session.Info.Subtitles {
		if transcode.TextSubtitle(sub.Codec) {
			out = append(out, sub)
		}
	}
	for i, side := range sidecars(session.Source) {
		out = append(out, transcode.Stream{Index: sidecarOffset + i, Codec: side.codec, Language: side.language, Title: side.title})
	}
	return out
}

func pictureTracks(session *transcode.Session) []transcode.Stream {
	return slices.DeleteFunc(slices.Clone(session.Info.Subtitles), func(sub transcode.Stream) bool {
		return !transcode.PictureSubtitle(sub.Codec)
	})
}

const (
	unnamedLanguage = "und"
	languageAsSet   = "auto"
)

func spokenIn(session *transcode.Session) string {
	if i := session.AudioTrack(); i < len(session.Info.Audio) {
		return session.Info.Audio[i].Language
	}
	return ""
}

func trackIn(session *transcode.Session, tracks []transcode.Stream, lang, withDub string) (int, bool) {
	var named, unnamed, all []int
	for i, sub := range tracks {
		all = append(all, i)
		if sub.Language == "" || sub.Language == unnamedLanguage {
			unnamed = append(unnamed, i)
		} else if sameLanguage(sub.Language, lang) {
			named = append(named, i)
		}
	}
	among := named
	if len(among) == 0 {
		among = unnamed
	}
	if len(among) == 0 && lang == unnamedLanguage {
		among = all
	}
	if len(among) == 0 {
		return 0, false
	}
	signs := withDub == "signs" && sameLanguage(spokenIn(session), lang)
	return tracks[player.PickSubtitle(tracks, among, signs)].Index, true
}

func (s *Server) tvTrack(ctx context.Context, session *transcode.Session, tracks []transcode.Stream, animeID int, lang string) (int, bool) {
	pick := readTVPick(lang)
	if track, picked := pick.in(tracks); picked {
		return track, true
	}
	if lang = pick.Lang; lang == "" {
		return 0, false
	}
	prefs, _ := s.store.Prefs(ctx, animeID)
	withDub := prefs.String("subtitle.with_dub")
	if lang != languageAsSet {
		return trackIn(session, tracks, lang, withDub)
	}
	if len(tracks) == 0 {
		return 0, false
	}
	languages := s.preferences(ctx, animeID).SubLanguages
	switch n := player.ChooseSubtitle(tracks, languages, spokenIn(session), withDub); {
	case n == player.NoSubtitles:
		return 0, false
	case n > 0:
		return tracks[n-1].Index, true
	}
	for _, code := range languages {
		if slices.ContainsFunc(tracks, func(sub transcode.Stream) bool { return sameLanguage(sub.Language, code) }) {
			return trackIn(session, tracks, code, "same")
		}
	}
	return trackIn(session, tracks, unnamedLanguage, "same")
}

func (s *Server) decodedSidecar(path, dir string) (string, error) {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	out := filepath.Join(dir, "side"+strings.ToLower(filepath.Ext(path)))
	return out, s.buildOnce(out, func(part string) error {
		raw, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		return os.WriteFile(part, asUTF8(raw), 0o644)
	})
}

var (
	assBraces  = regexp.MustCompile(`\{[^}]*\}`)
	assDrawing = regexp.MustCompile(`\\p[1-9]`)
	assPlaced  = regexp.MustCompile(`\\(pos|move)\(`)
	assStyled  = regexp.MustCompile(`^[ibu]\d*$`)
	assBreaks  = regexp.MustCompile(`(?i)\\n`)
)

func castText(ass []byte) []byte {
	lines := strings.Split(strings.ReplaceAll(string(ass), "\r\n", "\n"), "\n")
	spoken := make([]string, 0, len(lines))
	var signs []string
	columns, events := 0, false
	for _, line := range lines {
		if strings.HasPrefix(line, "[") {
			events = strings.EqualFold(strings.TrimSpace(line), "[events]")
		}
		if format, ok := strings.CutPrefix(line, "Format:"); ok && events {
			columns = strings.Count(format, ",") + 1
		}
		fields := strings.SplitN(line, ",", max(columns, 1))
		if !events || columns < 2 || !strings.HasPrefix(line, "Dialogue:") || len(fields) < columns {
			spoken = append(spoken, line)
			continue
		}
		text := fields[columns-1]
		if assDrawing.MatchString(text) {
			continue
		}
		fields[columns-1] = castLine(text)
		if strings.TrimSpace(assBreaks.ReplaceAllString(assBraces.ReplaceAllString(fields[columns-1], ""), "")) == "" {
			continue
		}
		if line = strings.Join(fields, ","); assPlaced.MatchString(text) {
			signs = append(signs, line)
		} else {
			spoken = append(spoken, line)
		}
	}
	out := strings.Join(spoken, "\n")
	if !strings.Contains(out, "\nDialogue:") && len(signs) > 0 {
		out = strings.TrimRight(out, "\n") + "\n" + strings.Join(signs, "\n")
	}
	return []byte(strings.TrimRight(out, "\n") + "\n")
}

func castLine(text string) string {
	text = assBraces.ReplaceAllStringFunc(text, func(block string) string {
		kept := ""
		for tag := range strings.SplitSeq(strings.Trim(block, "{}"), `\`) {
			if assStyled.MatchString(tag) {
				kept += `\` + tag
			}
		}
		if kept == "" {
			return ""
		}
		return "{" + kept + "}"
	})
	return strings.ReplaceAll(text, `\h`, " ")
}

func joinCues(vtt []byte) []byte {
	var b, cue bytes.Buffer
	seen := map[string]bool{}
	put := func() {
		if !seen[cue.String()] {
			seen[cue.String()] = true
			b.Write(cue.Bytes())
		}
		cue.Reset()
	}
	for line := range bytes.SplitSeq(bytes.ReplaceAll(vtt, []byte("\r\n"), []byte("\n")), []byte("\n")) {
		if len(bytes.TrimSpace(line)) == 0 {
			continue
		}
		if bytes.Contains(line, []byte("-->")) {
			put()
			cue.WriteByte('\n')
		}
		cue.Write(line)
		cue.WriteByte('\n')
	}
	put()
	return b.Bytes()
}

var (
	pieceWait = 10 * time.Second
	pieceLook = 500 * time.Millisecond
)

func awaitCue(ctx context.Context, after float64, read func() (path string, reading bool)) {
	limit := time.After(pieceWait)
	for {
		path, reading := read()
		if !reading {
			return
		}
		if text, err := os.ReadFile(path); err == nil && lastCue(string(text)) >= after {
			return
		}
		select {
		case <-ctx.Done():
			return
		case <-limit:
			return
		case <-time.After(pieceLook):
		}
	}
}

func lastCue(ass string) float64 {
	last, column := -1.0, 1
	for line := range strings.SplitSeq(ass, "\n") {
		if format, ok := strings.CutPrefix(line, "Format:"); ok {
			for i, name := range strings.Split(format, ",") {
				if strings.EqualFold(strings.TrimSpace(name), "start") {
					column = i
				}
			}
			continue
		}
		fields := strings.Split(strings.TrimPrefix(line, "Dialogue:"), ",")
		if !strings.HasPrefix(line, "Dialogue:") || column >= len(fields) {
			continue
		}
		if at, ok := vttSeconds(strings.TrimSpace(fields[column])); ok {
			last = max(last, at)
		}
	}
	return last
}

func (s *Server) awaitPiece(r *http.Request, session *transcode.Session, piece int) {
	if s.subtitles == nil || s.sourceComplete(r.Context(), session) {
		return
	}
	track, err := strconv.Atoi(r.PathValue("track"))
	codec := session.Info.SubtitleCodec(track)
	if err != nil || codec == "" {
		return
	}
	at := max(1, float64(piece)*airplayPiece)
	q := r.URL.Query()
	q.Set("at", strconv.FormatFloat(at, 'f', 0, 64))
	r.URL.RawQuery = q.Encode()
	awaitCue(r.Context(), float64(piece+1)*airplayPiece-cueDelay(r), func() (string, bool) {
		start, live := session.LiveSubtitles()
		if !live || !transcode.LiveCovers(start, at) {
			return "", false
		}
		path, _ := s.subtitles.MergeLive(session.Dir(), track, codec)
		return path, true
	})
}
