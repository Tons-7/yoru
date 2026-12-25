package player

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

var (
	rtx      = Card{Vendor: VendorNVIDIA, Name: "NVIDIA GeForce RTX 5080 Laptop GPU"}
	gtx      = Card{Vendor: VendorNVIDIA, Name: "NVIDIA GeForce GTX 1660"}
	arc      = Card{Vendor: VendorIntel, Name: "Intel(R) Arc(TM) A770 Graphics"}
	uhd      = Card{Vendor: VendorIntel, Name: "Intel(R) UHD Graphics 630"}
	radeon   = Card{Vendor: VendorAMD, Name: "AMD Radeon RX 7800 XT"}
	adapters = func(cards ...Card) func() []Card { return func() []Card { return cards } }
)

func onThisMachine(t *testing.T, cards []Card, hdr bool) {
	t.Helper()
	was := []any{graphicsCards, displayHDR, driverVideo, rtxSwitches}
	graphicsCards, displayHDR, driverVideo = adapters(cards...), func() bool { return hdr }, true
	rtxSwitches = func(string) (rtxSwitch, rtxSwitch) { return rtxSwitch{}, rtxSwitch{} }
	t.Cleanup(func() {
		graphicsCards, displayHDR, driverVideo = was[0].(func() []Card), was[1].(func() bool), was[2].(bool)
		rtxSwitches = was[3].(func(string) (rtxSwitch, rtxSwitch))
	})
}

func TestTheCardDecidesHowMPVUpscales(t *testing.T) {
	for name, c := range map[string]struct {
		cards         []Card
		mode, adapter string
	}{
		"rtx beside the intel chip": {[]Card{uhd, rtx}, "nvidia", rtx.Name},
		"intel arc":                 {[]Card{arc}, "intel", arc.Name},
		"rtx before arc":            {[]Card{arc, rtx}, "nvidia", rtx.Name},
		"gtx has no rtx video":      {[]Card{gtx}, "", ""},
		"older intel chips":         {[]Card{uhd}, "", ""},
		"amd has no mpv mode":       {[]Card{radeon}, "", ""},
		"no card":                   {nil, "", ""},
	} {
		if mode, adapter := mpvDriver(c.cards); mode != c.mode || adapter != c.adapter {
			t.Errorf("%s: %q %q", name, mode, adapter)
		}
	}
}

func TestTheFilterFitsTheScreen(t *testing.T) {
	base := driverState{mode: "nvidia", upscale: true, gamma: "bt.1886", peak: sdrWhite, screenW: 2560, screenH: 1600}
	for name, c := range map[string]struct {
		change func(*driverState)
		want   string
	}{
		"720p fills the width":      {func(d *driverState) { d.videoW, d.videoH = 1280, 720 }, "d3d11vpp=scaling-mode=nvidia:scale=2.0000"},
		"1080p on a 1080p screen":   {func(d *driverState) { d.videoW, d.videoH, d.screenW, d.screenH = 1920, 1080, 1920, 1080 }, ""},
		"1080p on a 1440p screen":   {func(d *driverState) { d.videoW, d.videoH, d.screenW, d.screenH = 1920, 1080, 2560, 1440 }, "d3d11vpp=scaling-mode=nvidia:scale=1.3334"},
		"4k is never shrunk":        {func(d *driverState) { d.videoW, d.videoH = 3840, 2160 }, ""},
		"480p stops at four times":  {func(d *driverState) { d.videoW, d.videoH, d.screenW, d.screenH = 640, 480, 3840, 2160 }, "d3d11vpp=scaling-mode=nvidia:scale=4.0000"},
		"no size yet":               {func(d *driverState) { d.screenH = 0; d.videoW, d.videoH = 1280, 720 }, ""},
		"hdr on an sdr screen":      {func(d *driverState) { d.upscale, d.hdr, d.videoW, d.videoH = false, true, 1920, 1080 }, ""},
		"hdr on an hdr screen":      {func(d *driverState) { d.upscale, d.hdr, d.peak, d.videoW, d.videoH = false, true, 1100, 1920, 1080 }, "d3d11vpp=nvidia-true-hdr"},
		"hdr source stays as it is": {func(d *driverState) { d.upscale, d.hdr, d.peak, d.gamma = false, true, 1100, "pq" }, ""},
		"hlg source stays as it is": {func(d *driverState) { d.upscale, d.hdr, d.peak, d.gamma = false, true, 1100, "hlg" }, ""},
		"no source yet":             {func(d *driverState) { d.upscale, d.hdr, d.peak, d.gamma = false, true, 1100, "" }, ""},
		"both at once":              {func(d *driverState) { d.hdr, d.peak, d.videoW, d.videoH = true, 1100, 1920, 1080 }, "d3d11vpp=scaling-mode=nvidia:scale=1.3334:nvidia-true-hdr"},
		"a tall screen fits height": {func(d *driverState) { d.videoW, d.videoH, d.screenW, d.screenH = 1280, 720, 1600, 2560 }, "d3d11vpp=scaling-mode=nvidia:scale=1.2500"},
		"intel upscales, never hdr": {func(d *driverState) { d.mode, d.hdr, d.peak, d.videoW, d.videoH = "intel", true, 1100, 1280, 720 }, "d3d11vpp=scaling-mode=intel:scale=2.0000"},
	} {
		d := base
		c.change(&d)
		if got := d.filter(); got != c.want {
			t.Errorf("%s: %q, want %q", name, got, c.want)
		}
	}
}

func TestTheScaleNeverFallsShortOfTheScreen(t *testing.T) {
	for _, c := range [][4]int{{1280, 720, 2560, 1600}, {1920, 1080, 2560, 1600}, {1920, 1080, 2560, 1440}, {1280, 720, 1920, 1080}, {1440, 1080, 3840, 2160}} {
		d := driverState{mode: "nvidia", upscale: true, videoW: c[0], videoH: c[1], screenW: c[2], screenH: c[3]}
		_, after, _ := strings.Cut(d.filter(), "scale=")
		scale, err := strconv.ParseFloat(after, 64)
		if err != nil {
			t.Fatalf("%v: %q", c, d.filter())
		}
		w, h := int(scale*float64(c[0])), int(scale*float64(c[1]))
		w += w % 2
		h += h % 2
		if w != c[2] && h != c[3] || w > c[2]+1 || h > c[3]+1 {
			t.Errorf("%v: scale %v makes %dx%d", c, scale, w, h)
		}
	}
}

func TestHostReportsWhatItsCardsCanDo(t *testing.T) {
	onThisMachine(t, []Card{uhd, rtx}, true)
	if got := *GPUVideoHere(); got != (GPUVideo{Upscale: "nvidia", VLC: true, RTX: true, HDR: true, RTXSecond: true}) {
		t.Errorf("rtx laptop, screen on the intel chip: %+v", got)
	}
	onThisMachine(t, []Card{rtx, uhd}, true)
	if got := *GPUVideoHere(); got != (GPUVideo{Upscale: "nvidia", VLC: true, RTX: true, HDR: true}) {
		t.Errorf("rtx laptop, screen on the rtx card: %+v", got)
	}
	var asked string
	rtxSwitches = func(card string) (rtxSwitch, rtxSwitch) {
		asked = card
		return rtxSwitch{known: true}, rtxSwitch{known: true, on: true}
	}
	if got := *GPUVideoHere(); !got.UpscaleOff || got.HDROff || asked != rtx.Name {
		t.Errorf("super resolution off in the NVIDIA App: %+v, asked about %q", got, asked)
	}
	rtxSwitches = func(string) (rtxSwitch, rtxSwitch) { return rtxSwitch{}, rtxSwitch{known: true} }
	if got := *GPUVideoHere(); got.UpscaleOff || !got.HDROff {
		t.Errorf("unknown is not off: %+v", got)
	}
	onThisMachine(t, []Card{radeon}, false)
	if got := *GPUVideoHere(); got != (GPUVideo{VLC: true}) {
		t.Errorf("radeon: %+v", got)
	}
	onThisMachine(t, []Card{gtx}, false)
	if got := *GPUVideoHere(); got != (GPUVideo{}) {
		t.Errorf("gtx: %+v", got)
	}
	driverVideo = false
	if got := GPUVideoHere(); got != nil {
		t.Errorf("not windows: %+v", got)
	}
}

func TestMPVHandsTheVideoToTheCard(t *testing.T) {
	onThisMachine(t, []Card{uhd, rtx}, true)
	has := func(args []string, prefix string) bool {
		return slices.ContainsFunc(args, func(a string) bool { return strings.HasPrefix(a, prefix) })
	}
	gpu := argsOf(t, Options{GPUUpscale: true})
	for _, want := range []string{"--vo=gpu-next", "--gpu-api=d3d11", "--d3d11-adapter=" + rtx.Name} {
		if !slices.Contains(gpu, want) {
			t.Errorf("%s missing from %q", want, gpu)
		}
	}
	if has(gpu, "--vf") {
		t.Errorf("the filter waits for the video and screen sizes: %q", gpu)
	}
	if plain := argsOf(t, Options{}); has(plain, "--gpu-api") || has(plain, "--d3d11") || has(plain, "--vo") {
		t.Errorf("nothing asked: %q", plain)
	}
	if hdrOnly := argsOf(t, Options{GPUHDR: true}); !slices.Contains(hdrOnly, "--gpu-api=d3d11") {
		t.Errorf("hdr alone needs the card too: %q", hdrOnly)
	}
	displayHDR = func() bool { return false }
	if normal := argsOf(t, Options{GPUHDR: true}); has(normal, "--gpu-api") {
		t.Errorf("a normal screen has no use for the card: %q", normal)
	}
	if both := argsOf(t, Options{GPUUpscale: true, GPUHDR: true}); !slices.Contains(both, "--gpu-api=d3d11") {
		t.Errorf("upscaling needs the card on any screen: %q", both)
	}

	onThisMachine(t, []Card{radeon}, false)
	if amd := argsOf(t, Options{GPUUpscale: true, GPUHDR: true}); has(amd, "--gpu-api") || has(amd, "--d3d11") {
		t.Errorf("amd has no mpv mode: %q", amd)
	}
	onThisMachine(t, []Card{arc}, true)
	if arcHDR := argsOf(t, Options{GPUHDR: true}); has(arcHDR, "--gpu-api") {
		t.Errorf("rtx hdr needs nvidia: %q", arcHDR)
	}
}

func TestDriverUpscalingTakesOverFromAnime4KInMPV(t *testing.T) {
	onThisMachine(t, []Card{rtx}, false)
	dir := t.TempDir()
	for _, name := range Anime4KChain("A", "M") {
		os.WriteFile(filepath.Join(dir, name), []byte("x"), 0o644)
	}
	m := New(at(filepath.Join(dir, "mpv.exe")), "sock", discardLog()).WithShaders(dir)
	m.options, m.profiles = " ", "high-quality"

	if got := m.args(Options{URL: "x", Anime4K: true, GPUUpscale: true}); slices.ContainsFunc(got, func(a string) bool { return strings.HasPrefix(a, "--glsl") }) {
		t.Errorf("both upscalers at once: %q", got)
	}
	rtxSwitches = func(string) (rtxSwitch, rtxSwitch) { return rtxSwitch{known: true}, rtxSwitch{} }
	if off := m.args(Options{URL: "x", Anime4K: true, GPUUpscale: true}); !slices.ContainsFunc(off, func(a string) bool { return strings.HasPrefix(a, "--glsl") }) || slices.Contains(off, "--gpu-api=d3d11") {
		t.Errorf("super resolution is off in the NVIDIA App, so Anime4K stays: %q", off)
	}
	onThisMachine(t, []Card{rtx}, true)
	got := m.args(Options{URL: "x", Anime4K: true, GPUHDR: true})
	if !slices.ContainsFunc(got, func(a string) bool { return strings.HasPrefix(a, "--glsl") }) || strings.Count(strings.Join(got, " "), "--vo=") != 1 {
		t.Errorf("hdr keeps Anime4K, one --vo: %q", got)
	}
	onThisMachine(t, []Card{radeon}, false)
	if got := m.args(Options{URL: "x", Anime4K: true, GPUUpscale: true}); !slices.ContainsFunc(got, func(a string) bool { return strings.HasPrefix(a, "--glsl") }) {
		t.Errorf("no driver mode, Anime4K stays: %q", got)
	}
}

func TestVLCGetsDriverSwitchesItKnows(t *testing.T) {
	v := NewVLC(at("vlc.exe"), slog.New(slog.NewTextHandler(io.Discard, nil)))
	version := func(have [3]int, ok bool) {
		was := vlcVersion
		vlcVersion = func(string) ([3]int, bool) { return have, ok }
		t.Cleanup(func() { vlcVersion = was })
	}
	switches := func(opts Options) string {
		var out []string
		for _, a := range v.args(opts, control{}) {
			if strings.HasPrefix(a, "--d3d11") {
				out = append(out, a)
			}
		}
		return strings.Join(out, " ")
	}
	both := Options{URL: "x", GPUUpscale: true, GPUHDR: true}

	onThisMachine(t, []Card{rtx}, true)
	for name, c := range map[string]struct {
		have [3]int
		ok   bool
		want string
	}{
		"3.0.18 knows neither":   {[3]int{3, 0, 18}, true, ""},
		"3.0.19 can upscale":     {[3]int{3, 0, 19}, true, "--d3d11-upscale-mode=super"},
		"3.0.21 can do both":     {[3]int{3, 0, 21}, true, "--d3d11-upscale-mode=super --d3d11-hdr-mode=generate"},
		"3.1 can do both":        {[3]int{3, 1, 0}, true, "--d3d11-upscale-mode=super --d3d11-hdr-mode=generate"},
		"unknown version is off": {[3]int{}, false, ""},
	} {
		version(c.have, c.ok)
		if got := switches(both); got != c.want {
			t.Errorf("%s: %q", name, got)
		}
	}

	version([3]int{3, 0, 21}, true)
	if got := switches(Options{URL: "x"}); got != "" {
		t.Errorf("nothing asked: %q", got)
	}
	onThisMachine(t, []Card{rtx}, false)
	if got := switches(both); got != "--d3d11-upscale-mode=super" {
		t.Errorf("sdr screen gets no hdr: %q", got)
	}
	onThisMachine(t, []Card{radeon}, true)
	if got := switches(both); got != "--d3d11-upscale-mode=super" {
		t.Errorf("rtx hdr is nvidia only: %q", got)
	}
	driverVideo = false
	if got := switches(both); got != "" {
		t.Errorf("not windows: %q", got)
	}
}

func TestVLCSaysWhichDriverVideoItIsNewEnoughFor(t *testing.T) {
	onThisMachine(t, []Card{radeon}, false)
	was := vlcVersion
	t.Cleanup(func() { vlcVersion = was })
	for name, c := range map[string]struct {
		have         [3]int
		ok           bool
		upscale, hdr bool
	}{
		"3.0.18":  {[3]int{3, 0, 18}, true, false, false},
		"3.0.19":  {[3]int{3, 0, 19}, true, true, false},
		"3.0.21":  {[3]int{3, 0, 21}, true, true, true},
		"unknown": {[3]int{}, false, false, false},
	} {
		vlcVersion = func(string) ([3]int, bool) { return c.have, c.ok }
		if upscale, hdr := VLCDriverVideo("vlc.exe"); upscale != c.upscale || hdr != c.hdr {
			t.Errorf("%s: upscale %v, hdr %v", name, upscale, hdr)
		}
	}
	vlcVersion = func(string) ([3]int, bool) { return [3]int{3, 0, 21}, true }
	if upscale, hdr := VLCDriverVideo(""); upscale || hdr {
		t.Errorf("no VLC: upscale %v, hdr %v", upscale, hdr)
	}
}

func TestMPVRetunesAsTheVideoAndScreenArrive(t *testing.T) {
	m := New(at(t.TempDir()+"/mpv.exe"), "sock", slog.New(slog.NewTextHandler(io.Discard, nil)))
	sent, mine := net.Pipe()
	feed, theirs := net.Pipe()
	t.Cleanup(func() { sent.Close(); mine.Close(); feed.Close(); theirs.Close() })
	m.conn = mine
	m.driver = driverState{mode: "nvidia", adapter: rtx.Name, upscale: true, hdr: true}
	go m.readLoop(theirs, make(chan Event, 64))

	commands := make(chan []any, 16)
	go func() {
		scan := bufio.NewScanner(sent)
		for scan.Scan() {
			var msg struct{ Command []any }
			if json.Unmarshal(scan.Bytes(), &msg) == nil {
				commands <- msg.Command
			}
		}
	}()
	say := func(name, data string) {
		t.Helper()
		if _, err := feed.Write([]byte(`{"event":"property-change","name":"` + name + `","data":` + data + "}\n")); err != nil {
			t.Fatal(err)
		}
	}
	expect := func(want string) {
		t.Helper()
		select {
		case got := <-commands:
			if s := strings.Trim(jsonOf(got), "[]"); s != want {
				t.Errorf("sent %s, want %s", s, want)
			}
		case <-time.After(5 * time.Second):
			t.Fatalf("nothing sent, want %s", want)
		}
	}
	quiet := func() {
		t.Helper()
		select {
		case got := <-commands:
			t.Errorf("unexpected %v", got)
		case <-time.After(200 * time.Millisecond):
		}
	}

	say("video-params", `{"w":1280,"h":720,"gamma":"bt.1886"}`)
	say("video-target-params", `{"max-luma":203}`)
	say("display-width", `2560`)
	quiet()
	say("display-height", `1600`)
	expect(`"vf","add","@yoru-gpu:d3d11vpp=scaling-mode=nvidia:scale=2.0000"`)
	say("display-height", `1600`)
	quiet()
	say("video-target-params", `{"max-luma":1100}`)
	expect(`"vf","add","@yoru-gpu:d3d11vpp=scaling-mode=nvidia:scale=2.0000:nvidia-true-hdr"`)
	if _, err := feed.Write([]byte(`{"event":"property-change","name":"video-target-params"}` + "\n")); err != nil {
		t.Fatal(err)
	}
	say("video-target-params", `null`)
	say("display-height", `null`)
	quiet()
	say("video-params", `{"w":3840,"h":2160,"gamma":"pq"}`)
	expect(`"vf","remove","@yoru-gpu"`)
	say("video-params", `null`)
	quiet()

	answer := func(said string) {
		t.Helper()
		if _, err := fmt.Fprintf(feed, `{"data":null,"request_id":%d,"error":%q}`+"\n", m.reqID.Load(), said); err != nil {
			t.Fatal(err)
		}
	}
	say("video-params", `{"w":1280,"h":720,"gamma":"bt.1886"}`)
	expect(`"vf","add","@yoru-gpu:d3d11vpp=scaling-mode=nvidia:scale=2.0000:nvidia-true-hdr"`)
	answer("success")
	quiet()
	say("video-params", `{"w":640,"h":400,"gamma":"bt.1886"}`)
	expect(`"vf","add","@yoru-gpu:d3d11vpp=scaling-mode=nvidia:scale=4.0000:nvidia-true-hdr"`)
	answer("error running command")
	expect(`"vf","add","@yoru-gpu:d3d11vpp=scaling-mode=nvidia:scale=4.0000"`)
	answer("error running command")
	quiet()
}

func TestMPVUpscalesOnTheCard(t *testing.T) {
	mpv, ffmpeg := binaries(t)
	mode, card := mpvDriver(graphicsCards())
	if mode != "nvidia" {
		t.Skip("needs an NVIDIA RTX card")
	}
	if super, _ := rtxSwitches(card); super.known && !super.on {
		t.Skip("RTX Super Resolution is off in the NVIDIA App")
	}
	clip := testClip(t, ffmpeg, 20)
	logFile := filepath.Join(t.TempDir(), "mpv.log")
	p := newPlayer(t, mpv)
	if err := p.Play(t.Context(), Options{URL: clip, GPUUpscale: true, Extra: []string{"--log-file=" + logFile, "--mute=yes"}}); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(15 * time.Second)
	for {
		raw, _ := os.ReadFile(logFile)
		log := string(raw)
		if strings.Contains(log, "NVIDIA RTX Super Resolution enabled.") && strings.Contains(log, "[vf] [out] 1280x720") {
			if !strings.Contains(log, "d3d11vpp (yoru-gpu)") {
				t.Error("the filter is not Yoru's")
			}
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("no RTX upscaling to 1280x720 in the log:\n%s", lastLines(log, 40))
		}
		time.Sleep(200 * time.Millisecond)
	}
}

type lineLog struct {
	mu    sync.Mutex
	lines []string
}

func (l *lineLog) Write(p []byte) (int, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.lines = append(l.lines, strings.TrimSpace(string(p)))
	return len(p), nil
}

func (l *lineLog) filters() []string {
	l.mu.Lock()
	defer l.mu.Unlock()
	var out []string
	for _, line := range l.lines {
		if _, f, ok := strings.Cut(line, `msg="graphics card video" filter=`); ok {
			out = append(out, strings.Trim(f, `"`))
		}
	}
	return out
}

func TestMPVKeepsRTXHDROnAnHDRScreen(t *testing.T) {
	mpv, ffmpeg := binaries(t)
	if mode, _ := mpvDriver(graphicsCards()); mode != "nvidia" || !displayHDR() {
		t.Skip("needs an NVIDIA RTX card and Windows HDR on")
	}
	clip := testClip(t, ffmpeg, 20)
	logs := &lineLog{}
	p := New(at(mpv), socketName(t.Name()), slog.New(slog.NewTextHandler(logs, nil)))
	t.Cleanup(p.Stop)
	if err := p.Play(t.Context(), Options{URL: clip, GPUUpscale: true, GPUHDR: true, Extra: []string{"--mute=yes"}}); err != nil {
		t.Fatal(err)
	}
	time.Sleep(6 * time.Second)
	got := logs.filters()
	if len(got) == 0 || !strings.HasSuffix(got[len(got)-1], ":nvidia-true-hdr") || len(got) > 3 {
		t.Errorf("filters sent: %q", got)
	}
}

func lastLines(s string, n int) string {
	lines := strings.Split(s, "\n")
	return strings.Join(lines[max(0, len(lines)-n):], "\n")
}

func jsonOf(v any) string {
	b, _ := json.Marshal(v)
	return string(b)
}
