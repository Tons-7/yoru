package server

import (
	"context"
	"fmt"
	"log/slog"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"golang.org/x/text/encoding/charmap"
	"golang.org/x/text/encoding/japanese"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/player"
	"yoru/internal/store"
	"yoru/internal/transcode"
)

const assHead = `[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, Bold
Style: Default,Arial,48,&H00FFFFFF,0

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
`

func TestTVSubtitlesAreOnlyWhatIsSaid(t *testing.T) {
	ffmpeg, _ := ffmpegBinaries(t)
	h := newHarness(t, config.Config{BinDir: filepath.Dir(ffmpeg)}, nil)
	convert := func(events string) string {
		t.Helper()
		vtt, err := h.server.castVTT(t.Context(), []byte(assHead+strings.ReplaceAll(events, "Default,", "Default,,0,0,0,,")))
		if err != nil {
			t.Fatal(err)
		}
		return string(vtt)
	}

	sign := `Dialogue: 0,0:00:09.00,0:00:10.00,Default,{\pos(10,10)}Town hall` + "\n"
	vtt := convert(`Dialogue: 0,0:00:01.00,0:00:02.00,Default,{\p1}m 0 0 l 100 0 100 40{\p0}
Dialogue: 0,0:00:02.00,0:00:03.00,Default,{TN: a pun}Well,\hyes, {\i1\blur3}really{\i0}
Dialogue: 0,0:00:03.00,0:00:04.00,Default,{only a note}
Dialogue: 0,0:00:04.00,0:00:05.00,Default,\Nraised
Dialogue: 0,0:00:05.00,0:00:06.00,Default,above\N\Nbelow
Dialogue: 0,0:00:06.00,0:00:07.00,Default,left\N{\i1}\N{\i0}right
` + sign)
	for _, gone := range []string{"m 0 0", "TN:", "only a note", `\h`, "blur", "Town hall"} {
		if strings.Contains(vtt, gone) {
			t.Errorf("%q reached the TV:\n%s", gone, vtt)
		}
	}
	if !strings.Contains(vtt, "Well, yes, <i>really</i>") {
		t.Errorf("the spoken line changed:\n%s", vtt)
	}
	cues := strings.Split(strings.TrimSpace(vtt), "\n\n")
	if len(cues) != 5 {
		t.Fatalf("%d blocks, want the heading and four lines:\n%s", len(cues), vtt)
	}
	for i, words := range map[int][]string{2: {"raised"}, 3: {"above", "below"}, 4: {"left", "right"}} {
		for _, word := range words {
			if !strings.Contains(cues[i], word) {
				t.Errorf("line %d lost %q: %q", i, word, cues[i])
			}
		}
	}
	if only := convert(sign); !strings.Contains(only, "Town hall") {
		t.Errorf("a track with nothing but signs came out empty:\n%s", only)
	}
}

func TestCastingSendsTheFilesBesideTheVideo(t *testing.T) {
	h, source := streamHarness(t)
	ffmpeg, _ := ffmpegBinaries(t)
	h.server.cfg.BinDir = filepath.Dir(ffmpeg)
	video, err := h.store.LocalEpisode(t.Context(), 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	const line = "C’est déjà l’été"
	raw, err := charmap.Windows1252.NewEncoder().String("1\n00:00:01,000 --> 00:00:03,000\n" + line + "\n")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(strings.TrimSuffix(video.Path, ".mkv")+".fre.srt", []byte(raw), 0o644); err != nil {
		t.Fatal(err)
	}
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, opened)
	}
	if code, _, ass := h.fetch(t, "GET", fmt.Sprintf("/api/stream/%v/subtitle/%d", opened["id"], sidecarOffset)); code != http.StatusOK ||
		!strings.Contains(string(ass), line) {
		t.Errorf("the page got %d: %s", code, ass)
	}
	code, link := h.call(t, "POST", "/api/stream/"+opened["id"].(string)+"/cast", "")
	tracks, _ := link["subtitles"].([]any)
	if code != http.StatusOK || len(tracks) != 2 || tracks[1].(map[string]any)["language"] != "fre" {
		t.Fatalf("cast link: %d %v, want the file beside the video too", code, tracks)
	}
	side, _ := url.Parse(tracks[1].(map[string]any)["url"].(string))
	if code, _, vtt := h.fetch(t, "GET", side.Path); code != http.StatusOK || !strings.Contains(string(vtt), line) {
		t.Errorf("the TV got %d: %s", code, vtt)
	}
	session, _ := h.server.streams.Get(opened["id"].(string))
	if master := airplayMaster(session, "1000"); !strings.Contains(master, `LANGUAGE="fre",DEFAULT=YES,AUTOSELECT=YES,URI="subs-1000.m3u8"`) {
		t.Errorf("AirPlay's list:\n%s", master)
	}
	if track, ok := trackIn(session, textTracks(session), "fr", "signs"); !ok || track != sidecarOffset {
		t.Errorf("the next episode's French track = %d, %v", track, ok)
	}
}

func TestTheTVsNextEpisodeGetsTheRightKindOfSubtitles(t *testing.T) {
	episode := func(audio string) *transcode.Session {
		return &transcode.Session{Info: &transcode.MediaInfo{
			Audio: []transcode.Stream{{Language: audio}},
			Subtitles: []transcode.Stream{
				{Index: 2, Codec: "ass", Language: "eng", Title: "Signs & Songs", Default: true},
				{Index: 3, Codec: "ass", Language: "eng", Title: "Full"},
			},
		}}
	}
	for _, c := range []struct {
		audio, dub string
		want       int
	}{{"jpn", "signs", 3}, {"eng", "signs", 2}, {"eng", "same", 3}} {
		session := episode(c.audio)
		if got, ok := trackIn(session, textTracks(session), "en", c.dub); !ok || got != c.want {
			t.Errorf("%s audio, %s: track %d, want %d", c.audio, c.dub, got, c.want)
		}
	}
}

func TestOldSubtitleFilesAreRead(t *testing.T) {
	western := "It’s the café’s “best” – isn’t it?"
	japan := "今日はいい天気ですね"
	short := "1\n00:00:01,000 --> 00:00:02,000\n全員集合！\n"
	encode := func(out string, err error) string {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		return out
	}
	for name, c := range map[string][2]string{
		"Windows-1252": {encode(charmap.Windows1252.NewEncoder().String(western)), western},
		"apostrophes":  {encode(charmap.Windows1252.NewEncoder().String("It’s fine, isn’t it")), "It’s fine, isn’t it"},
		"Shift-JIS":    {encode(japanese.ShiftJIS.NewEncoder().String(japan)), japan},
		"EUC-JP":       {encode(japanese.EUCJP.NewEncoder().String(japan)), japan},
		"short EUC-JP": {encode(japanese.EUCJP.NewEncoder().String(short)), short},
		"two kanji":    {encode(japanese.EUCJP.NewEncoder().String("了解")), "了解"},
		"accent pairs": {encode(charmap.Windows1252.NewEncoder().String("créée CRÉÉE «À")), "créée CRÉÉE «À"},
		"UTF-8":        {western + japan, western + japan},
		"cut UTF-8":    {japan + "\xe3\x81\n" + western, japan + "\uFFFD\n" + western},
	} {
		if got := string(asUTF8([]byte(c[0]))); got != c[1] {
			t.Errorf("%s: %q, want %q", name, got, c[1])
		}
	}
}

func TestAPieceWaitsForItsSubtitles(t *testing.T) {
	wait, look := pieceWait, pieceLook
	pieceWait, pieceLook = 300*time.Millisecond, 5*time.Millisecond
	t.Cleanup(func() { pieceWait, pieceLook = wait, look })
	path := filepath.Join(t.TempDir(), "sub-3.ass")
	write := func(start string) {
		if err := os.WriteFile(path, []byte(assHead+"Dialogue: 0,"+start+",0:59:00.00,Default,a line\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	reads := 0
	awaitCue(t.Context(), 120, func() (string, bool) {
		if reads++; reads == 1 {
			write("0:01:10.00")
		} else if reads == 4 {
			write("0:02:01.00")
		}
		return path, true
	})
	if reads != 4 {
		t.Errorf("answered after %d looks, want 4: when a line past the piece was read", reads)
	}
	began := time.Now()
	awaitCue(t.Context(), 9999, func() (string, bool) { return path, true })
	if took := time.Since(began); took < pieceWait || took > 5*time.Second {
		t.Errorf("gave up after %v, want %v", took, pieceWait)
	}
	reads = 0
	awaitCue(t.Context(), 9999, func() (string, bool) { reads++; return path, false })
	if reads != 1 {
		t.Errorf("waited on a pass that had ended: %d looks", reads)
	}
}

type endingPlayer struct{ plays chan player.Options }

func (e endingPlayer) Play(_ context.Context, o player.Options) error { e.plays <- o; return nil }
func (e endingPlayer) Stop()                                          {}
func (e endingPlayer) Events() <-chan player.Event {
	events := make(chan player.Event, 1)
	events <- player.Event{Kind: player.EventEnd, Reason: "eof"}
	close(events)
	return events
}

func TestThePageHearsTheStillWatchingQuestion(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx, dir := t.Context(), t.TempDir()
	if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 9, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: new(12)}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	var files []store.LocalFile
	for ep := 1; ep <= 5; ep++ {
		path := filepath.Join(dir, fmt.Sprintf("Show - %02d.mkv", ep))
		if err := os.WriteFile(path, make([]byte, 1024), 0o644); err != nil {
			t.Fatal(err)
		}
		files = append(files, store.LocalFile{Path: path, Size: 1024, AnimeID: 9, Episode: ep, Season: 1, Confidence: 1})
	}
	if _, err := h.store.SaveLocalFiles(ctx, 9, files); err != nil {
		t.Fatal(err)
	}
	h.store.SetSettings(ctx, map[string]string{"playback.autonext": "true", "playback.still_watching": "2"})
	mpv := endingPlayer{plays: make(chan player.Options, 10)}
	h.server.playback = library.NewPlayback(h.store, nil, nil, mpv, dir, slog.New(slog.DiscardHandler))
	if code, out := h.call(t, "POST", "/api/play", `{"animeId":9,"episode":1,"external":true}`); code != http.StatusOK {
		t.Fatalf("play answered %d: %v", code, out)
	}
	var out map[string]any
	for end := time.Now().Add(10 * time.Second); (out["stillWatching"] == nil || out["failed"] == nil) && time.Now().Before(end); time.Sleep(20 * time.Millisecond) {
		_, out = h.call(t, "GET", "/api/player/external", "")
	}
	asking, _ := out["stillWatching"].(map[string]any)
	said, _ := out["failed"].(string)
	if len(mpv.plays) != 3 || out["running"] != false || !strings.Contains(said, "Press Episode 4") || asking["episode"] != 4.0 || asking["title"] != "Show" {
		t.Fatalf("%d plays, then %v; want episode 1, two by themselves, and the question about 4 in words", len(mpv.plays), out)
	}
}
