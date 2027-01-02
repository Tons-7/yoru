package tv

import (
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"golang.org/x/net/dns/dnsmessage"
)

type fakeDLNA struct {
	*httptest.Server
	mu     sync.Mutex
	state  string
	at     int
	uri    string
	card   string
	did    []string
	volume string

	lengthless bool
	slow       time.Duration
}

func newFakeDLNA(t *testing.T) *fakeDLNA {
	t.Helper()
	f := &fakeDLNA{state: "NO_MEDIA_PRESENT", volume: "30"}
	f.Server = httptest.NewServer(http.HandlerFunc(f.answer))
	t.Cleanup(f.Close)
	return f
}

func (f *fakeDLNA) set(state string, at int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.state, f.at = state, at
}

func (f *fakeDLNA) answer(w http.ResponseWriter, r *http.Request) {
	if r.Method == http.MethodGet {
		io.WriteString(w, `<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device><friendlyName>Bedroom &amp; TV</friendlyName>`+
			`<modelName>Q60</modelName><UDN>uuid:abc</UDN><serviceList>`+
			`<service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/move</controlURL></service>`+
			`<service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/sound</controlURL></service>`+
			`</serviceList></device></root>`)
		return
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	_, action, _ := strings.Cut(strings.Trim(r.Header["Soapaction"][0], `"`), "#")
	values := readValues(r.Body)
	f.did = append(f.did, action)
	out := ""
	switch action {
	case "SetAVTransportURI":
		f.uri, f.card, f.at = values["CurrentURI"], values["CurrentURIMetaData"], 0
	case "Play":
		f.state = "PLAYING"
	case "Pause":
		f.state = "PAUSED_PLAYBACK"
	case "Stop":
		f.state = "STOPPED"
	case "Seek":
		to, _ := seconds(values["Target"])
		f.at = int(to)
	case "GetTransportInfo":
		out = "<CurrentTransportState>" + f.state + "</CurrentTransportState>"
	case "GetPositionInfo":
		long := "0:23:20"
		if f.lengthless {
			long = "NOT_IMPLEMENTED"
		}
		out = fmt.Sprintf("<TrackDuration>%s</TrackDuration><TrackURI>%s</TrackURI><RelTime>%s</RelTime>", long, escaped(f.uri), clock(float64(f.at)))
	case "GetVolume":
		out = "<CurrentVolume>" + f.volume + "</CurrentVolume>"
	case "SetVolume":
		f.volume = values["DesiredVolume"]
	}
	if slow := f.slow; action == "Play" && slow > 0 {
		f.mu.Unlock()
		time.Sleep(slow)
		f.mu.Lock()
	}
	fmt.Fprintf(w, `<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:%sResponse>%s</u:%sResponse></s:Body></s:Envelope>`,
		action, out, action)
}

func (f *fakeDLNA) found(t *testing.T) Device {
	t.Helper()
	where, _ := url.Parse(f.URL + "/about.xml")
	device, ok := describeDLNA(t.Context(), where)
	if !ok {
		t.Fatal("the TV wasn't understood")
	}
	return device
}

var file = Item{Key: "7-1", URL: "http://yoru/x/a&b/1.mkv", Type: "video/x-matroska", Title: "Show", Subtitle: "Episode 1", At: 65}

func TestADLNATelevisionPlaysFromThePlace(t *testing.T) {
	faster(t, &looksAt, 10*time.Millisecond)
	f := newFakeDLNA(t)
	device := f.found(t)
	if device.Name != "Bedroom & TV" || device.Kind != DLNA || device.transport != f.URL+"/move" || device.rendering != f.URL+"/sound" {
		t.Fatalf("device = %+v", device)
	}
	remote := Play(device, []Item{file}, nil)
	until(t, "playing from the place", func() bool {
		now := remote.State()
		return now.Phase == Playing && now.At >= 65 && now.Length == 1400
	})
	f.mu.Lock()
	if f.uri != file.URL || !strings.Contains(f.card, "Show · Episode 1") || !strings.Contains(f.card, "video/x-matroska") {
		t.Errorf("sent %q with %s", f.uri, f.card)
	}
	f.mu.Unlock()
	ctx := t.Context()
	if err := remote.SetVolume(ctx, 0.5); err != nil || remote.State().Volume != 0.5 || f.volume != "50" {
		t.Errorf("volume: %v, %q", err, f.volume)
	}
	if err := remote.SetPlaying(ctx, false); err != nil {
		t.Error(err)
	}
	until(t, "paused", func() bool { return remote.State().Phase == Paused })
	if err := remote.Seek(ctx, 1398); err != nil {
		t.Error(err)
	}
	remote.SetPlaying(ctx, true)
	until(t, "near the end", func() bool { now := remote.State(); return now.Phase == Playing && now.At >= 1398 })
	f.set("STOPPED", 0)
	until(t, "the end", func() bool { return remote.State().Phase == Ended })
}

func TestADLNATelevisionStoppedByItsRemoteIsLeft(t *testing.T) {
	faster(t, &looksAt, 10*time.Millisecond)
	f := newFakeDLNA(t)
	remote := Play(f.found(t), []Item{file}, nil)
	until(t, "playing", func() bool { now := remote.State(); return now.Phase == Playing && now.At >= 65 })
	f.set("STOPPED", 0)
	until(t, "left", func() bool { return remote.State().Phase == Left })
}

func TestADLNATelevisionThatTellsNoLengthGetsYorus(t *testing.T) {
	faster(t, &looksAt, 10*time.Millisecond)
	f := newFakeDLNA(t)
	f.lengthless = true
	long := file
	long.Length = 1400
	remote := Play(f.found(t), []Item{long}, nil)
	until(t, "playing with a length", func() bool { now := remote.State(); return now.Phase == Playing && now.Length == 1400 })
	if !strings.Contains(f.card, `duration="00:23:20.000"`) {
		t.Errorf("sent %s", f.card)
	}
	f.set("PLAYING", 1398)
	until(t, "near the end", func() bool { return remote.State().At >= 1398 })
	f.set("STOPPED", 0)
	until(t, "the end", func() bool { return remote.State().Phase == Ended })
}

func TestADLNATelevisionSlowToAnswerStillPlays(t *testing.T) {
	faster(t, &looksAt, 10*time.Millisecond)
	faster(t, &opensFile, 50*time.Millisecond)
	f := newFakeDLNA(t)
	f.slow = 200 * time.Millisecond
	remote := Play(f.found(t), []Item{file}, nil)
	until(t, "playing", func() bool { return remote.State().Phase == Playing })
}

func TestADLNATelevisionThatGoesOffIsGone(t *testing.T) {
	faster(t, &looksAt, 10*time.Millisecond)
	f := newFakeDLNA(t)
	remote := Play(f.found(t), []Item{file}, nil)
	until(t, "playing", func() bool { return remote.State().Phase == Playing })
	f.Close()
	until(t, "failed", func() bool { return remote.State().Phase == Failed })
}

func TestADLNATelevisionElsewhereIsNotTrusted(t *testing.T) {
	base, _ := url.Parse("http://192.168.1.9:80/about.xml")
	device := upnpDevice{ID: "uuid:x", Name: "TV"}
	device.Services = append(device.Services, struct {
		Type    string `xml:"serviceType"`
		Control string `xml:"controlURL"`
	}{moves, "http://example.com/move"})
	if got, ok := readDLNA(base, device); ok {
		t.Errorf("accepted %+v", got)
	}
}

func TestReadingChromecastAnswers(t *testing.T) {
	answer := func(able string) []byte {
		name := dnsmessage.MustNewName("Chromecast-1." + castService)
		message := dnsmessage.Message{Header: dnsmessage.Header{Response: true},
			Additionals: []dnsmessage.Resource{
				{Header: dnsmessage.ResourceHeader{Name: name, Class: dnsmessage.ClassINET},
					Body: &dnsmessage.SRVResource{Port: 8009, Target: dnsmessage.MustNewName("a.local.")}},
				{Header: dnsmessage.ResourceHeader{Name: name, Class: dnsmessage.ClassINET},
					Body: &dnsmessage.TXTResource{TXT: []string{"id=42", "fn=Living room", "md=Chromecast Ultra", "ca=" + able}}},
			}}
		packed, err := message.Pack()
		if err != nil {
			t.Fatal(err)
		}
		return packed
	}
	from := net.IPv4(192, 168, 1, 20)
	got := readCasts(from, answer("4101"))
	if len(got) != 1 || got[0] != (Device{ID: "cast-42", Name: "Living room", Model: "Chromecast Ultra", Kind: Cast, Address: "192.168.1.20:8009"}) {
		t.Errorf("found %+v", got)
	}
	if speaker := readCasts(from, answer("2052")); len(speaker) != 0 {
		t.Errorf("a speaker was listed: %+v", speaker)
	}
	if junk := readCasts(from, []byte("nonsense")); junk != nil {
		t.Errorf("junk became %+v", junk)
	}
}

func TestATelevisionIsListedOnce(t *testing.T) {
	all := []Device{
		{ID: "dlna-a", Name: "TV", Kind: DLNA, Address: "192.168.1.20:7000"},
		{ID: "cast-b", Name: "tv", Kind: Cast, Address: "192.168.1.20:8009"},
		{ID: "dlna-c", Name: "Attic", Kind: DLNA, Address: "192.168.1.30:80"},
		{ID: "cast-d", Name: "Den", Kind: Cast, Address: "192.168.1.40:8009"},
	}
	for castWorks, want := range map[bool][]string{true: {"dlna-c", "cast-d", "cast-b"}, false: {"dlna-c", "cast-d", "dlna-a"}} {
		var got []string
		for _, device := range tidy(slices.Clone(all), castWorks) {
			got = append(got, device.ID)
		}
		if !slices.Equal(got, want) {
			t.Errorf("with cast working %v: %v, want %v", castWorks, got, want)
		}
	}
}

func TestFramesSurviveTheTrip(t *testing.T) {
	sent := frame{"a", "b", "space", strings.Repeat("long ", 100)}
	got, err := readFrame(strings.NewReader(string(sent.encode())))
	if err != nil || got != sent {
		t.Errorf("got %+v, %v", got, err)
	}
	if _, err := readFrame(strings.NewReader("\xff\xff\xff\xff")); err == nil {
		t.Error("a huge message was accepted")
	}
}
