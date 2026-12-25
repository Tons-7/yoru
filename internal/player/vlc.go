package player

import (
	"cmp"
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"log/slog"
	"math"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"sync"
	"time"
	"yoru/internal/sound"
)

type VLC struct {
	binary func() string
	log    *slog.Logger
	http   *http.Client

	playMu sync.Mutex
	mu     sync.Mutex
	cmd    *exec.Cmd
	events chan Event
	skips  []SkipRange
	window []string
	desk   desk
}

type control struct {
	port     int
	password string
}

func NewVLC(binary func() string, log *slog.Logger) *VLC {
	return &VLC{
		binary: binary,
		log:    log,
		http:   &http.Client{Timeout: 2 * time.Second},
		events: make(chan Event),
	}
}

func ResolveVLC(configured string) string {
	if configured == "" {
		return FindVLC()
	}
	if info, err := os.Stat(configured); err == nil && info.IsDir() {
		configured = insideInstall(configured)
	}
	if _, err := os.Stat(configured); err != nil {
		return ""
	}
	return configured
}

func insideInstall(dir string) string {
	if runtime.GOOS == "darwin" {
		return filepath.Join(dir, "Contents", "MacOS", "VLC")
	}
	name := "vlc"
	if runtime.GOOS == "windows" {
		name = "vlc.exe"
	}
	return filepath.Join(dir, name)
}

func FindVLC() string {
	if p, err := exec.LookPath("vlc"); err == nil {
		return p
	}
	var candidates []string
	switch runtime.GOOS {
	case "windows":
		for _, env := range []string{"ProgramFiles", "ProgramFiles(x86)"} {
			if dir := os.Getenv(env); dir != "" {
				candidates = append(candidates, filepath.Join(dir, "VideoLAN", "VLC", "vlc.exe"))
			}
		}
	case "darwin":
		candidates = append(candidates, "/Applications/VLC.app/Contents/MacOS/VLC")
	}
	for _, c := range candidates {
		if _, err := os.Stat(c); err == nil {
			return c
		}
	}
	return ""
}

var hostOS = runtime.GOOS

const vlcNoTrack = 999

func (v *VLC) args(opts Options, ctl control) []string {
	args := []string{
		"--no-loop",
		"--no-repeat",
		"--no-play-and-exit",
		"--extraintf=http",
		"--http-host=127.0.0.1",
		fmt.Sprintf("--http-port=%d", ctl.port),
		"--http-password=" + ctl.password,
		"--meta-title=" + cmp.Or(opts.Title, "Yoru"),
	}
	if hostOS != "darwin" {
		args = append([]string{"--no-one-instance"}, args...)
	}
	if opts.StartAt > 0 {
		args = append(args, fmt.Sprintf("--start-time=%.3f", opts.StartAt))
	}
	if alang := AudioLanguages(opts.Audio); alang != "" {
		args = append(args, "--audio-language="+alang)
	}
	if slang := SubtitleLanguages(opts.SubLanguages); slang != "" {
		args = append(args, "--sub-language="+slang)
	}
	switch {
	case opts.SubTrack == NoSubtitles:
		args = append(args, fmt.Sprintf("--sub-track=%d", vlcNoTrack))
	case opts.SubTrack > 0:
		args = append(args, fmt.Sprintf("--sub-track=%d", opts.SubTrack-1))
	}
	args = append(args, sound.VLCArgs(opts.Sound)...)
	args = append(args, v.driverArgs(opts)...)
	args = append(args, opts.Extra...)
	return append(args, opts.URL)
}

var (
	vlcUpscaleSince = [3]int{3, 0, 19}
	vlcHDRSince     = [3]int{3, 0, 21}
	vlcVersion      = fileVersion
)

func VLCDriverVideo(path string) (upscale, hdr bool) {
	if !driverVideo || path == "" {
		return false, false
	}
	have, ok := vlcVersion(path)
	return ok && atLeast(have, vlcUpscaleSince), ok && atLeast(have, vlcHDRSince)
}

func (v *VLC) driverArgs(opts Options) []string {
	if !opts.GPUUpscale && !opts.GPUHDR {
		return nil
	}
	upscale, hdr := VLCDriverVideo(v.binary())
	var out []string
	if opts.GPUUpscale && upscale {
		out = append(out, "--d3d11-upscale-mode=super")
	}
	if opts.GPUHDR && hdr && slices.ContainsFunc(graphicsCards(), isRTX) && displayHDR() {
		out = append(out, "--d3d11-hdr-mode=generate")
	}
	return out
}

func newControl() (control, error) {
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return control{}, err
	}
	port := l.Addr().(*net.TCPAddr).Port
	l.Close()

	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		return control{}, err
	}
	return control{port: port, password: hex.EncodeToString(b[:])}, nil
}

func (v *VLC) Play(_ context.Context, opts Options) error {
	v.playMu.Lock()
	defer v.playMu.Unlock()
	v.stop()
	binary := v.binary()
	if binary == "" {
		return errNotInstalled("VLC")
	}
	if _, err := os.Stat(binary); err != nil {
		v.log.Warn("VLC is missing", "path", binary, "err", err)
		return errNotInstalled("VLC")
	}
	ctl, err := newControl()
	if err != nil {
		return err
	}

	v.mu.Lock()
	if opts.Follows {
		opts.Extra = append(slices.Clone(opts.Extra), v.window...)
	}
	v.mu.Unlock()
	cmd := exec.Command(binary, v.args(opts, ctl)...)
	cmd.Stderr, cmd.WaitDelay = &tail{}, 2*time.Second
	raise := v.desk.raiser(opts.Follows, time.Now())
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("start VLC: %w", err)
	}
	raise(cmd.Process.Pid)
	events := make(chan Event, 8)
	v.mu.Lock()
	v.cmd, v.events, v.skips, v.window = cmd, events, nil, nil
	v.mu.Unlock()
	v.log.Info("playing in VLC", "title", opts.Title, "port", ctl.port)

	go v.watch(cmd, ctl, opts, events)
	return nil
}

type vlcStatus struct {
	State       string          `json:"state"`
	Time        float64         `json:"time"`
	Length      float64         `json:"length"`
	Position    float64         `json:"position"`
	Rate        float64         `json:"rate"`
	Fullscreen  json.RawMessage `json:"fullscreen,omitempty"`
	Information json.RawMessage `json:"information,omitempty"`
}

func (st vlcStatus) file() string {
	var info struct {
		Category struct {
			Meta struct{ Filename string }
		}
	}
	json.Unmarshal(st.Information, &info)
	return info.Category.Meta.Filename
}

var vlcOpens = 15

func (v *VLC) SetSkipRanges(ranges []SkipRange) {
	v.mu.Lock()
	defer v.mu.Unlock()
	v.skips = ranges
}

func (v *VLC) skipsFor(cmd *exec.Cmd, opts Options) []SkipRange {
	v.mu.Lock()
	defer v.mu.Unlock()
	if v.cmd == cmd && v.skips != nil {
		return v.skips
	}
	if !opts.AutoSkip {
		return nil
	}
	return opts.SkipRanges
}

func (v *VLC) keepWindow(cmd *exec.Cmd, st vlcStatus) {
	var out []string
	if string(st.Fullscreen) == "true" {
		out = append(out, "--fullscreen")
	}
	if st.Rate > 0 && st.Rate != 1 {
		out = append(out, fmt.Sprintf("--rate=%.3f", st.Rate))
	}
	v.mu.Lock()
	defer v.mu.Unlock()
	if v.cmd == cmd {
		v.window = out
	}
}

func (v *VLC) WithDesktop(d Desktop) *VLC {
	v.desk.Desktop = d
	return v
}

func (v *VLC) watch(cmd *exec.Cmd, ctl control, opts Options, events chan Event) {
	defer close(events)
	exited := make(chan struct{})
	go func() { cmd.Wait(); close(exited) }()

	emit := func(e Event) {
		select {
		case events <- e:
		default:
		}
	}
	var started, opened, paused, ended, reached bool
	delayed := opts.SubDelay == 0
	var failures, idle int
	const unreachableAfter = 30
	var lastPos, lastLen float64
	lastSkip := -1.0
	file := ""
	tick := time.NewTicker(time.Second)
	defer tick.Stop()

	for {
		select {
		case <-exited:
			v.mu.Lock()
			closed := v.cmd == cmd
			if closed {
				v.cmd = nil
			}
			v.mu.Unlock()
			if !ended {
				reason := "vlc"
				if closed && !reached && cmd.ProcessState != nil && !cmd.ProcessState.Success() {
					reason = "error"
					said := ""
					if t, ok := cmd.Stderr.(*tail); ok {
						said = t.String()
					}
					v.log.Warn("VLC closed before it played", "exit", cmd.ProcessState.String(), "said", said)
				}
				deliver(events, Event{Kind: EventExit, Position: lastPos, Duration: lastLen, Reason: reason})
			}
			return
		case <-tick.C:
		}
		if ended {
			continue
		}
		if cmd.Process != nil {
			v.desk.note(cmd.Process.Pid, time.Now())
		}
		st, err := v.status(ctl)
		if err != nil {
			if failures++; failures == unreachableAfter && !reached {
				v.log.Warn("VLC control interface unreachable; this episode will not be tracked",
					"port", ctl.port, "err", err)
			}
			continue
		}
		reached = true
		switch st.State {
		case "playing", "paused":
			if name := st.file(); name != "" && file != "" && name != file {
				ended = true
				v.log.Info("another video was opened in VLC", "title", opts.Title)
				deliver(events, Event{Kind: EventEnd, Position: lastPos, Duration: lastLen, Reason: "stop"})
				continue
			} else if name != "" {
				file = name
			}
			started = true
			opened = opened || st.Length > 0 || st.Time > 0
			v.keepWindow(cmd, st)
			if opened && !delayed {
				if err := v.command(ctl, fmt.Sprintf("subdelay&val=%.3f", opts.SubDelay)); err != nil {
					v.log.Debug("VLC subtitle delay", "err", err)
				} else {
					delayed = true
				}
			}
			pos := st.Time
			if st.Length > 0 && st.Position > 0 {
				pos = st.Position * st.Length
			}
			if p := st.State == "paused"; p != paused {
				paused = p
				emit(Event{Kind: EventPause, Paused: p, Duration: st.Length})
			}
			if pos <= 0 && lastPos == 0 {
				continue
			}
			if pos != lastPos || st.Length != lastLen {
				lastPos, lastLen = pos, st.Length
				emit(Event{Kind: EventPosition, Position: pos, Duration: st.Length})
			}

			if r, ok := skipTarget(v.skipsFor(cmd, opts), pos, lastSkip); ok {
				lastSkip = r.End
				v.log.Info("auto-skip", "kind", r.Kind, "to", r.End)
				if err := v.seek(ctl, r.End); err != nil {
					v.log.Warn("VLC seek", "err", err)
				} else {
					lastPos = r.End
				}
			}
		case "stopped":
			if idle++; !started && idle < vlcOpens {
				continue
			}
			ended = true
			reason := "stop"
			switch {
			case !opened:
				reason = "error"
				v.log.Warn("VLC could not open the episode", "title", opts.Title)
			case lastLen > 0 && lastLen-lastPos <= 3:
				reason = "eof"
			}
			deliver(events, Event{Kind: EventEnd, Position: lastPos, Duration: lastLen, Reason: reason})
			v.mu.Lock()
			if v.cmd == cmd {
				v.cmd = nil
			}
			v.mu.Unlock()
			if cmd.Process != nil {
				cmd.Process.Kill()
			}
		}
	}
}

func (v *VLC) status(ctl control) (vlcStatus, error) {
	var st vlcStatus
	res, err := v.request(ctl, "")
	if err != nil {
		return st, err
	}
	defer res.Body.Close()
	err = json.NewDecoder(res.Body).Decode(&st)
	return st, err
}

func (v *VLC) seek(ctl control, seconds float64) error {
	return v.command(ctl, fmt.Sprintf("seek&val=%d", int(math.Ceil(seconds))))
}

func (v *VLC) command(ctl control, what string) error {
	res, err := v.request(ctl, "?command="+what)
	if err != nil {
		return err
	}
	res.Body.Close()
	return nil
}

func (v *VLC) request(ctl control, query string) (*http.Response, error) {
	url := fmt.Sprintf("http://127.0.0.1:%d/requests/status.json%s", ctl.port, query)
	req, err := http.NewRequest(http.MethodGet, url, nil)
	if err != nil {
		return nil, err
	}
	req.SetBasicAuth("", ctl.password)
	res, err := v.http.Do(req)
	if err != nil {
		return nil, err
	}
	if res.StatusCode != http.StatusOK {
		res.Body.Close()
		return nil, fmt.Errorf("VLC: HTTP %d", res.StatusCode)
	}
	return res, nil
}

func (v *VLC) Events() <-chan Event {
	v.mu.Lock()
	defer v.mu.Unlock()
	return v.events
}

func (v *VLC) Running() bool {
	v.mu.Lock()
	defer v.mu.Unlock()
	return v.cmd != nil
}

func (v *VLC) Stop() {
	v.playMu.Lock()
	defer v.playMu.Unlock()
	v.stop()
}

func (v *VLC) stop() {
	v.mu.Lock()
	cmd := v.cmd
	v.cmd = nil
	v.mu.Unlock()
	if cmd != nil && cmd.Process != nil {
		cmd.Process.Kill()
	}
}
