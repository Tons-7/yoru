package player

import (
	"bufio"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"maps"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"yoru/internal/proc"
	"yoru/internal/sound"
)

type EventKind string

const (
	EventPosition EventKind = "position"
	EventPause    EventKind = "pause"
	EventEnd      EventKind = "end"
	EventExit     EventKind = "exit"
)

type Event struct {
	Kind     EventKind
	Position float64
	Duration float64
	Paused   bool
	Reason   string
}

type Options struct {
	URL            string
	Title          string
	StartAt        float64
	ChaptersFile   string
	SkipRanges     []SkipRange
	AutoSkip       bool
	Anime4K        bool
	Anime4KMode    string
	Anime4KSize    string
	Audio          string
	SubLanguages   []string
	SubTrack       int
	Follows        bool
	Sound          sound.Options
	SubLook        string
	SubRaise       bool
	SubDelay       float64
	SoftwareDecode bool
	Deband         bool
	Soften         bool
	GPUUpscale     bool
	GPUHDR         bool
	Extra          []string
}

func SubtitleLookArgs(look string, raise bool, takes func(option string) bool) []string {
	var out []string
	if raise {
		out = append(out, "--sub-pos=92")
	}
	if look != "" {
		out = append(out, "--sub-ass-override=force", "--sub-font-size=46")
	}
	if !takes("sub-border-style") {
		switch look {
		case "box":
			look = "outline"
		case "yellow-box":
			look = "yellow"
		}
	}
	edge := "border"
	if takes("sub-outline-color") {
		edge = "outline"
	}
	switch look {
	case "outline", "yellow":
		color := "#FFFFFF"
		if look == "yellow" {
			color = "#FFFF00"
		}
		return append(out, "--sub-color="+color, "--sub-"+edge+"-color=#000000", "--sub-"+edge+"-size=3", "--sub-shadow-offset=1")
	case "box", "yellow-box":
		color := "#FFFFFF"
		if look == "yellow-box" {
			color = "#FFFF00"
		}
		return append(out, "--sub-color="+color, "--sub-border-style=background-box", "--sub-back-color=#99000000")
	}
	return out
}

func AudioLanguages(pref string) string {
	switch pref {
	case "dub":
		return "eng,en,english"
	case "sub":
		return "jpn,ja,jp,japanese"
	}
	return ""
}

var languageTags = map[string][]string{
	"en": {"en", "eng", "english"},
	"es": {"es", "spa", "spanish", "es-419", "es-es"},
	"pt": {"pt", "por", "portuguese", "pt-br"},
	"fr": {"fr", "fre", "fra", "french"},
	"de": {"de", "ger", "deu", "german"},
	"it": {"it", "ita", "italian"},
	"ru": {"ru", "rus", "russian"},
	"ar": {"ar", "ara", "arabic"},
	"zh": {"zh", "chi", "zho", "chinese"},
	"ko": {"ko", "kor", "korean"},
	"id": {"id", "ind", "indonesian"},
	"vi": {"vi", "vie", "vietnamese"},
	"th": {"th", "tha", "thai"},
}

func SubtitleLanguages(codes []string) string {
	var out []string
	for _, c := range codes {
		if tags, ok := languageTags[strings.ToLower(c)]; ok {
			out = append(out, tags...)
		} else if c != "" {
			out = append(out, c)
		}
	}
	return strings.Join(out, ",")
}

type MPV struct {
	binary   func() string
	base     string
	socket   string
	launches atomic.Int64
	shaders  string
	log      *slog.Logger

	playMu sync.Mutex
	mu     sync.Mutex
	cmd    *exec.Cmd
	conn   net.Conn
	exited chan struct{}
	events chan Event
	reqID  atomic.Int64

	opts     Options
	lastSkip float64
	driver   driverState
	window   map[string]string
	desk     desk

	listMu            sync.Mutex
	listed            string
	options, profiles string
}

func (m *MPV) Warm() {
	go func() {
		m.takes("")
		m.profile()
	}()
}

func (m *MPV) takes(option string) bool {
	return strings.Contains(m.listing(&m.options, "--list-options"), "--"+option+" ")
}

func (m *MPV) listing(kept *string, arg string) string {
	m.listMu.Lock()
	defer m.listMu.Unlock()
	binary := m.binary()
	if m.listed != "" && m.listed != binary {
		m.options, m.profiles = "", ""
	}
	m.listed = binary
	if *kept == "" {
		out, err := ask(binary, arg)
		if out == "" && err == nil {
			out = " "
		}
		*kept = out
	}
	return *kept
}

func (m *MPV) profile(names ...string) string {
	listed := strings.Fields(m.listing(&m.profiles, "--profile=help"))
	for _, name := range names {
		if slices.Contains(listed, name) {
			return name
		}
	}
	return ""
}

func ask(binary, arg string) (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	out, err := proc.Hide(exec.CommandContext(ctx, binary, "--no-config", arg)).Output()
	return string(out), err
}

func New(binary func() string, socket string, log *slog.Logger) *MPV {
	if socket == "" {
		socket = defaultSocket()
	}
	return &MPV{
		binary:  binary,
		base:    socket,
		socket:  socket,
		log:     log,
		events:  make(chan Event, eventBuffer),
		shaders: filepath.Join(filepath.Dir(binary()), "shaders"),
	}
}

func (m *MPV) WithShaders(dir string) *MPV {
	if dir != "" {
		m.shaders = dir
	}
	return m
}

const eventBuffer = 64

func (m *MPV) Events() <-chan Event {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.events
}

func errNotInstalled(name string) error {
	return fmt.Errorf("%s isn't installed. Install it in Settings › Playback, or choose another player there.", name)
}

func (m *MPV) Play(ctx context.Context, opts Options) error {
	m.playMu.Lock()
	defer m.playMu.Unlock()
	m.stop()

	events := make(chan Event, eventBuffer)
	exited := make(chan struct{})
	driver := m.driverFor(opts)
	m.mu.Lock()
	m.opts = opts
	m.lastSkip = -1
	m.driver = driver
	m.events = events
	m.exited = exited
	m.socket = uniqueSocket(m.base, m.launches.Add(1))
	if opts.Follows {
		opts.Extra = append(slices.Clone(opts.Extra), m.windowArgs()...)
	}
	m.window = map[string]string{}
	m.mu.Unlock()

	binary := m.binary()
	if _, err := os.Stat(binary); err != nil {
		m.log.Warn("mpv is missing", "path", binary, "err", err)
		return errNotInstalled("mpv")
	}

	cmd := exec.Command(binary, m.launchArgs(opts, driver)...)
	said := &tail{}
	cmd.Stdout, cmd.Stderr = said, said
	raise := m.desk.raiser(opts.Follows, time.Now())
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("start mpv: %w", err)
	}
	raise(cmd.Process.Pid)
	m.mu.Lock()
	m.cmd = cmd
	socket := m.socket
	m.mu.Unlock()

	go func() {
		cmd.Wait()
		dropSocket(socket)
		close(exited)
	}()

	conn, err := m.dial(ctx, socket, exited, 15*time.Second)
	if err != nil {
		m.stop()
		if last := said.String(); last != "" {
			err = fmt.Errorf("%w: %s", err, last)
		}
		m.log.Warn("mpv did not start", "err", err)
		if ctx.Err() != nil {
			return ctx.Err()
		}
		return errors.New("mpv didn't start. Try again.")
	}

	m.mu.Lock()
	current := m.cmd == cmd
	if current {
		m.conn = conn
	}
	m.mu.Unlock()
	if !current {
		conn.Close()
		return errors.New("mpv was stopped while it was starting")
	}

	go m.readLoop(conn, events)
	go m.reap(cmd, events, exited)

	props := []string{"time-pos", "duration", "pause", "fullscreen", "window-maximized", "mute", "volume", "speed"}
	if driver.mode != "" {
		props = append(props, "video-params", "video-target-params", "display-width", "display-height")
	}
	for i, prop := range props {
		m.send(map[string]any{"command": []any{"observe_property", i + 1, prop}})
	}
	return nil
}

func (m *MPV) driverFor(opts Options) driverState {
	if !driverVideo || !opts.GPUUpscale && !opts.GPUHDR {
		return driverState{}
	}
	mode, adapter := mpvDriver(graphicsCards())
	upscale := opts.GPUUpscale
	if upscale && mode == "nvidia" {
		super, _ := rtxSwitches(adapter)
		upscale = !super.known || super.on
	}
	hdr := opts.GPUHDR && mode == "nvidia" && (upscale || displayHDR())
	if mode == "" || !upscale && !hdr {
		return driverState{}
	}
	return driverState{mode: mode, adapter: adapter, upscale: upscale, hdr: hdr}
}

func (m *MPV) args(opts Options) []string {
	return m.launchArgs(opts, m.driverFor(opts))
}

func (m *MPV) launchArgs(opts Options, driver driverState) []string {
	title := cmp.Or(opts.Title, "Yoru")
	args := []string{
		"--input-ipc-server=" + m.socket,
		"--force-window=immediate",
		"--keep-open=no",
		"--loop-file=no",
		"--loop-playlist=no",
		"--title=" + strings.ReplaceAll(title, "$", "$$"),
		"--force-media-title=" + title,
		"--cache=yes",
		"--demuxer-max-bytes=256MiB",
		"--demuxer-readahead-secs=30",
	}
	if opts.StartAt > 0 {
		args = append(args, fmt.Sprintf("--start=%.3f", opts.StartAt))
	}
	if opts.ChaptersFile != "" {
		args = append(args, "--chapters-file="+opts.ChaptersFile)
	}
	if alang := AudioLanguages(opts.Audio); alang != "" {
		args = append(args, "--alang="+alang)
	}
	if slang := SubtitleLanguages(opts.SubLanguages); slang != "" {
		args = append(args, "--slang="+slang)
	}
	switch {
	case opts.SubTrack == NoSubtitles:
		args = append(args, "--sid=no")
	case opts.SubTrack > 0:
		args = append(args, fmt.Sprintf("--sid=%d", opts.SubTrack))
	}
	if opts.SubDelay != 0 {
		args = append(args, fmt.Sprintf("--sub-delay=%.3f", opts.SubDelay))
	}
	args = append(args, sound.MPVArgs(opts.Sound)...)
	args = append(args, SubtitleLookArgs(opts.SubLook, opts.SubRaise, m.takes)...)
	switch {
	case opts.SoftwareDecode:
	case opts.Soften:
		args = append(args, "--hwdec=auto-copy-safe")
	default:
		args = append(args, "--hwdec=auto-safe")
	}
	if opts.Soften {
		args = append(args, "--vf=lavfi=[format=rgb24,photosensitivity]")
	}
	if opts.Deband {
		args = append(args, "--deband=yes")
	}
	next := driver.mode != ""
	if opts.Anime4K && !(next && driver.upscale) {
		if shaders := m.anime4kArgs(opts.Anime4KMode, opts.Anime4KSize); len(shaders) > 0 {
			if p := m.profile("high-quality", "gpu-hq"); p != "" {
				args = append(args, "--profile="+p)
			}
			next = true
			args = append(args, shaders...)
		}
	}
	if next {
		args = append(args, "--vo=gpu-next")
	}
	if driver.mode != "" {
		args = append(args, "--gpu-api=d3d11", "--d3d11-adapter="+driver.adapter)
	}
	args = append(args, opts.Extra...)
	return append(args, opts.URL)
}

func (m *MPV) dial(ctx context.Context, socket string, exited <-chan struct{}, timeout time.Duration) (net.Conn, error) {
	deadline := time.Now().Add(timeout)
	for {
		conn, err := dialIPC(ctx, socket)
		if err == nil {
			return conn, nil
		}
		if time.Now().After(deadline) {
			return nil, fmt.Errorf("mpv ipc %s: %w", socket, err)
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-exited:
			return nil, errors.New("mpv closed before it started playing")
		case <-time.After(100 * time.Millisecond):
		}
	}
}

type tail struct {
	mu  sync.Mutex
	buf []byte
}

func (t *tail) Write(p []byte) (int, error) {
	t.mu.Lock()
	t.buf = append(t.buf, p...)
	if over := len(t.buf) - 2048; over > 0 {
		t.buf = t.buf[over:]
	}
	t.mu.Unlock()
	return len(p), nil
}

func (t *tail) String() string {
	t.mu.Lock()
	defer t.mu.Unlock()
	return strings.TrimSpace(string(t.buf))
}

type ipcMessage struct {
	Event     string          `json:"event"`
	Name      string          `json:"name"`
	Data      json.RawMessage `json:"data"`
	Rsn       string          `json:"reason"`
	FileError string          `json:"file_error"`
	Answers   int64           `json:"request_id"`
	Error     string          `json:"error"`
}

func (m *MPV) readLoop(conn net.Conn, events chan Event) {
	scan := bufio.NewScanner(conn)
	scan.Buffer(make([]byte, 0, 8192), 1<<20)

	var duration, at float64
	ended := false
	for scan.Scan() {
		var msg ipcMessage
		if err := json.Unmarshal(scan.Bytes(), &msg); err != nil {
			continue
		}

		switch msg.Event {
		case "":
			m.filterAnswered(msg.Answers, msg.Error)
		case "property-change":
			switch msg.Name {
			case "duration":
				json.Unmarshal(msg.Data, &duration)
			case "time-pos":
				var pos float64
				if json.Unmarshal(msg.Data, &pos) == nil && !ended {
					at = m.onPosition(events, pos, duration)
				}
			case "pause":
				var paused bool
				json.Unmarshal(msg.Data, &paused)
				emit(events, Event{Kind: EventPause, Paused: paused, Duration: duration})
			case "video-params", "video-target-params", "display-width", "display-height":
				if len(msg.Data) > 0 && string(msg.Data) != "null" {
					m.screenChanged(msg.Name, msg.Data)
				}
			case "fullscreen", "window-maximized", "mute", "volume", "speed":
				m.keepWindow(msg.Name, msg.Data)
			}
		case "end-file":
			if msg.Rsn == "error" {
				m.log.Warn("mpv could not play the episode", "err", msg.FileError)
			}
			ended = true
			deliver(events, Event{Kind: EventEnd, Position: at, Duration: duration, Reason: msg.Rsn})
		}
	}
}

func (m *MPV) onPosition(events chan Event, pos, duration float64) float64 {
	emit(events, Event{Kind: EventPosition, Position: pos, Duration: duration})

	m.mu.Lock()
	opts, last, cmd := m.opts, m.lastSkip, m.cmd
	m.mu.Unlock()
	if cmd != nil && cmd.Process != nil {
		m.desk.note(cmd.Process.Pid, time.Now())
	}

	if !opts.AutoSkip {
		return pos
	}
	if r, ok := skipTarget(opts.SkipRanges, pos, last); ok {
		m.mu.Lock()
		m.lastSkip = r.End
		m.mu.Unlock()
		m.log.Info("auto-skip", "kind", r.Kind, "to", r.End)
		m.Seek(r.End)
		return r.End
	}
	return pos
}

func (m *MPV) SetSkipRanges(ranges []SkipRange) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.opts.SkipRanges, m.opts.AutoSkip = ranges, len(ranges) > 0
}

func (m *MPV) WithDesktop(d Desktop) *MPV {
	m.desk.Desktop = d
	return m
}

func (m *MPV) keepWindow(name string, data json.RawMessage) {
	var value any
	if json.Unmarshal(data, &value) != nil {
		return
	}
	said := ""
	switch v := value.(type) {
	case bool:
		said = "no"
		if v {
			said = "yes"
		}
	case float64:
		said = strconv.FormatFloat(v, 'f', -1, 64)
	default:
		return
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	m.window[name] = said
}

func (m *MPV) windowArgs() []string {
	var out []string
	for _, name := range slices.Sorted(maps.Keys(m.window)) {
		out = append(out, "--"+name+"="+m.window[name])
	}
	return out
}

func (m *MPV) screenChanged(name string, data json.RawMessage) {
	switch name {
	case "video-params":
		var v struct {
			W, H  int
			Gamma string
		}
		json.Unmarshal(data, &v)
		m.retune(func(d *driverState) { d.videoW, d.videoH, d.gamma = v.W, v.H, v.Gamma })
	case "video-target-params":
		var v struct {
			Peak float64 `json:"max-luma"`
		}
		json.Unmarshal(data, &v)
		m.retune(func(d *driverState) { d.peak = v.Peak })
	case "display-width", "display-height":
		var n int
		json.Unmarshal(data, &n)
		m.retune(func(d *driverState) {
			if name == "display-width" {
				d.screenW = n
			} else {
				d.screenH = n
			}
		})
	}
}

func (m *MPV) retune(change func(*driverState)) {
	m.mu.Lock()
	if m.driver.mode == "" {
		m.mu.Unlock()
		return
	}
	change(&m.driver)
	want := m.driver.filter()
	if want == m.driver.applied {
		m.mu.Unlock()
		return
	}
	m.driver.applied = want
	m.mu.Unlock()

	cmd := []any{"vf", "add", driverLabel + ":" + want}
	if want == "" {
		cmd = []any{"vf", "remove", driverLabel}
	}
	id, err := m.request(map[string]any{"command": cmd})
	if err != nil {
		m.log.Warn("graphics card video", "err", err)
		return
	}
	m.mu.Lock()
	m.driver.asked = id
	m.mu.Unlock()
}

func (m *MPV) filterAnswered(id int64, answer string) {
	m.mu.Lock()
	if id == 0 || id != m.driver.asked {
		m.mu.Unlock()
		return
	}
	filter := m.driver.applied
	refused := answer != "success" && filter != ""
	again := refused && m.driver.hdr && strings.Contains(filter, trueHDR)
	if again {
		m.driver.hdr = false
	}
	m.mu.Unlock()
	if !refused {
		m.log.Info("graphics card video", "filter", filter)
		return
	}
	m.log.Warn("mpv refused the graphics card filter", "filter", filter, "err", answer)
	if again {
		m.retune(func(*driverState) {})
	}
}

func skipTarget(ranges []SkipRange, pos, last float64) (SkipRange, bool) {
	for _, r := range ranges {
		if r.Contains(pos) && last != r.End {
			return r, true
		}
	}
	return SkipRange{}, false
}

func (m *MPV) Seek(seconds float64) error {
	return m.send(map[string]any{"command": []any{"seek", seconds, "absolute"}})
}

func (m *MPV) send(cmd map[string]any) error {
	_, err := m.request(cmd)
	return err
}

func (m *MPV) request(cmd map[string]any) (int64, error) {
	m.mu.Lock()
	conn := m.conn
	m.mu.Unlock()

	if conn == nil {
		return 0, fmt.Errorf("mpv not running")
	}
	id := m.reqID.Add(1)
	cmd["request_id"] = id

	payload, err := json.Marshal(cmd)
	if err != nil {
		return 0, err
	}
	_, err = conn.Write(append(payload, '\n'))
	return id, err
}

func (m *MPV) reap(cmd *exec.Cmd, events chan Event, exited chan struct{}) {
	<-exited
	m.mu.Lock()
	var conn net.Conn
	if m.cmd == cmd {
		conn, m.cmd, m.conn = m.conn, nil, nil
	}
	m.mu.Unlock()
	if conn != nil {
		conn.Close()
	}
	deliver(events, Event{Kind: EventExit})
}

func (m *MPV) Running() bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.cmd != nil
}

func (m *MPV) Stop() {
	m.playMu.Lock()
	defer m.playMu.Unlock()
	m.stop()
}

func (m *MPV) stop() {
	m.mu.Lock()
	cmd, conn, exited := m.cmd, m.conn, m.exited
	m.cmd, m.conn, m.exited = nil, nil, nil
	m.mu.Unlock()

	if conn != nil {
		conn.Close()
	}
	if cmd != nil && cmd.Process != nil {
		cmd.Process.Kill()
		if exited != nil {
			select {
			case <-exited:
			case <-time.After(2 * time.Second):
			}
		}
	}
}

func uniqueSocket(base string, n int64) string {
	ext := filepath.Ext(base)
	if ext != ".sock" {
		ext = ""
	}
	return fmt.Sprintf("%s-%d-%d%s", strings.TrimSuffix(base, ext), os.Getpid(), n, ext)
}

func emit(events chan Event, e Event) {
	select {
	case events <- e:
	default:
	}
}

func deliver(events chan Event, e Event) {
	select {
	case events <- e:
	case <-time.After(30 * time.Second):
	}
}
