package tv

import (
	"bufio"
	"bytes"
	"cmp"
	"context"
	"encoding/xml"
	"errors"
	"fmt"
	"io"
	"math"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	moves  = "urn:schemas-upnp-org:service:AVTransport:1"
	sounds = "urn:schemas-upnp-org:service:RenderingControl:1"

	anyPlace = "DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000"
)

var (
	ssdpGroup = &net.UDPAddr{IP: net.IPv4(239, 255, 255, 250), Port: 1900}
	looksAt   = time.Second
	missesMax = 8
	startsIn  = 45 * time.Second
	answersIn = 6 * time.Second
	opensFile = 30 * time.Second
	home      = &http.Client{
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}
)

func findDLNA(ctx context.Context, from net.IP, add func(Device)) {
	question := "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: " + moves + "\r\n\r\n"
	var all sync.WaitGroup
	defer all.Wait()
	var mu sync.Mutex
	asked := map[string]bool{}
	ask(ctx, from, ssdpGroup, []byte(question), func(at net.IP, packet []byte) {
		answer, err := http.ReadResponse(bufio.NewReader(bytes.NewReader(packet)), nil)
		if err != nil {
			return
		}
		answer.Body.Close()
		where, err := url.Parse(answer.Header.Get("Location"))
		if err != nil || where.Scheme != "http" || !at.Equal(net.ParseIP(where.Hostname())) {
			return
		}
		mu.Lock()
		known := asked[where.String()]
		asked[where.String()] = true
		mu.Unlock()
		if known {
			return
		}
		all.Go(func() {
			if device, ok := describeDLNA(ctx, where); ok {
				add(device)
			}
		})
	})
}

type upnpDevice struct {
	Name     string `xml:"friendlyName"`
	Model    string `xml:"modelName"`
	ID       string `xml:"UDN"`
	Services []struct {
		Type    string `xml:"serviceType"`
		Control string `xml:"controlURL"`
	} `xml:"serviceList>service"`
	Inside []upnpDevice `xml:"deviceList>device"`
}

func describeDLNA(ctx context.Context, where *url.URL) (Device, bool) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, where.String(), nil)
	if err != nil {
		return Device{}, false
	}
	ctx, done := context.WithTimeout(ctx, answersIn)
	defer done()
	res, err := home.Do(req.WithContext(ctx))
	if err != nil {
		return Device{}, false
	}
	defer res.Body.Close()
	var page struct {
		Base   string     `xml:"URLBase"`
		Device upnpDevice `xml:"device"`
	}
	if res.StatusCode != http.StatusOK || xml.NewDecoder(io.LimitReader(res.Body, 1<<20)).Decode(&page) != nil {
		return Device{}, false
	}
	base := where
	if given, err := url.Parse(strings.TrimSpace(page.Base)); err == nil && given.Hostname() == where.Hostname() {
		base = given
	}
	return readDLNA(base, page.Device)
}

func readDLNA(base *url.URL, found upnpDevice) (Device, bool) {
	device := Device{ID: "dlna-" + strings.TrimPrefix(found.ID, "uuid:"), Name: cmp.Or(found.Name, found.Model, "TV"),
		Model: found.Model, Kind: DLNA, Address: base.Host}
	for _, service := range found.Services {
		control, err := base.Parse(strings.TrimSpace(service.Control))
		if err != nil || control.Hostname() != base.Hostname() {
			continue
		}
		switch {
		case strings.HasPrefix(service.Type, strings.TrimSuffix(moves, "1")):
			device.transport = control.String()
		case strings.HasPrefix(service.Type, strings.TrimSuffix(sounds, "1")):
			device.rendering = control.String()
		}
	}
	if device.transport != "" && found.ID != "" {
		return device, true
	}
	for _, inside := range found.Inside {
		if device, ok := readDLNA(base, inside); ok {
			return device, true
		}
	}
	return Device{}, false
}

type field struct{ name, value string }

func escaped(text string) string {
	var b strings.Builder
	xml.EscapeText(&b, []byte(text))
	return b.String()
}

func command(ctx context.Context, control, service, action string, fields ...field) (map[string]string, error) {
	var body strings.Builder
	body.WriteString(`<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"` +
		` s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body>`)
	fmt.Fprintf(&body, `<u:%s xmlns:u="%s"><InstanceID>0</InstanceID>`, action, service)
	for _, one := range fields {
		fmt.Fprintf(&body, "<%s>%s</%s>", one.name, escaped(one.value), one.name)
	}
	fmt.Fprintf(&body, "</u:%s></s:Body></s:Envelope>", action)
	wait := answersIn
	if action == "SetAVTransportURI" || action == "Play" {
		wait = opensFile
	}
	ctx, done := context.WithTimeout(ctx, wait)
	defer done()
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, control, strings.NewReader(body.String()))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Content-Type", `text/xml; charset="utf-8"`)
	req.Header["SOAPACTION"] = []string{`"` + service + "#" + action + `"`}
	res, err := home.Do(req)
	if err != nil {
		return nil, fmt.Errorf("%w: %w", ErrGone, err)
	}
	defer res.Body.Close()
	answer := readValues(io.LimitReader(res.Body, 1<<20))
	if res.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("%w (%s: %s)", ErrRefused, action, cmp.Or(answer["errorDescription"], answer["errorCode"], res.Status))
	}
	return answer, nil
}

func readValues(r io.Reader) map[string]string {
	values, in := map[string]string{}, ""
	reader := xml.NewDecoder(r)
	for {
		token, err := reader.Token()
		if err != nil {
			return values
		}
		switch token := token.(type) {
		case xml.StartElement:
			in = token.Name.Local
		case xml.CharData:
			if in != "" {
				values[in] += string(token)
			}
		case xml.EndElement:
			in = ""
		}
	}
}

func seconds(text string) (float64, bool) {
	parts := strings.Split(strings.TrimSpace(text), ":")
	if len(parts) != 3 {
		return 0, false
	}
	total := 0.0
	for _, part := range parts {
		n, err := strconv.ParseFloat(part, 64)
		if err != nil || n < 0 {
			return 0, false
		}
		total = total*60 + n
	}
	return total, true
}

func clock(at float64) string {
	whole := int(math.Max(0, at))
	return fmt.Sprintf("%02d:%02d:%02d", whole/3600, whole/60%60, whole%60)
}

func card(item Item) string {
	var b strings.Builder
	b.WriteString(`<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/"` +
		` xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:sec="http://www.sec.co.kr/"><item id="0" parentID="-1" restricted="1">`)
	title := item.Title
	if item.Subtitle != "" {
		title += " · " + item.Subtitle
	}
	fmt.Fprintf(&b, "<dc:title>%s</dc:title><upnp:class>object.item.videoItem.movie</upnp:class>", escaped(title))
	if item.Artwork != "" {
		fmt.Fprintf(&b, "<upnp:albumArtURI>%s</upnp:albumArtURI>", escaped(item.Artwork))
	}
	if item.Track != nil {
		at := escaped(item.Track.URL)
		fmt.Fprintf(&b, `<sec:CaptionInfo sec:type="srt">%s</sec:CaptionInfo><sec:CaptionInfoEx sec:type="srt">%s</sec:CaptionInfoEx>`, at, at)
		fmt.Fprintf(&b, `<res protocolInfo="http-get:*:text/srt:*">%s</res>`, at)
	}
	long := ""
	if item.Length > 0 {
		long = ` duration="` + clock(item.Length) + `.000"`
	}
	fmt.Fprintf(&b, `<res protocolInfo="http-get:*:%s:%s"%s>%s</res></item></DIDL-Lite>`, escaped(item.Type), anyPlace, long, escaped(item.URL))
	return b.String()
}

type dlnaRemote struct {
	*shown
	device Device
	items  []Item
	ctx    context.Context
	cancel context.CancelFunc
	stops  atomic.Bool
}

func playDLNA(device Device, items []Item) Remote {
	ctx, cancel := context.WithCancel(context.Background())
	d := &dlnaRemote{shown: newShown(items[0]), device: device, items: items, ctx: ctx, cancel: cancel}
	go d.run()
	go func() {
		<-d.Done()
		cancel()
	}()
	return d
}

func (d *dlnaRemote) move(ctx context.Context, action string, fields ...field) (map[string]string, error) {
	return command(ctx, d.device.transport, moves, action, fields...)
}

func (d *dlnaRemote) start(item Item) error {
	d.move(d.ctx, "Stop")
	if _, err := d.move(d.ctx, "SetAVTransportURI", field{"CurrentURI", item.URL}, field{"CurrentURIMetaData", card(item)}); err != nil {
		return err
	}
	d.change(func(state *State) {
		state.Phase, state.Key, state.At, state.Length = Loading, item.Key, item.At, item.Length
	})
	_, err := d.move(d.ctx, "Play", field{"Speed", "1"})
	if errors.Is(err, context.DeadlineExceeded) {
		return nil
	}
	return err
}

func (d *dlnaRemote) run() {
	if answer, err := d.sound(d.ctx, "GetVolume"); err == nil {
		if level, err := strconv.ParseFloat(answer["CurrentVolume"], 64); err == nil {
			d.change(func(state *State) { state.Volume = level / 100 })
		}
	}
	for _, item := range d.items {
		if err := d.start(item); err != nil {
			d.fail(err)
			return
		}
		if !d.follow(item) {
			return
		}
	}
	d.change(func(state *State) { state.Phase = Ended })
}

func (d *dlnaRemote) follow(item Item) (finished bool) {
	began, misses, placed, moved := time.Now(), 0, item.At <= 0, false
	tick := time.NewTicker(looksAt)
	defer tick.Stop()
	for {
		select {
		case <-d.ctx.Done():
			return false
		case <-tick.C:
		}
		info, err := d.move(d.ctx, "GetTransportInfo")
		where := map[string]string{}
		if err == nil {
			where, err = d.move(d.ctx, "GetPositionInfo")
		}
		if err != nil {
			if misses++; misses >= missesMax {
				d.fail(ErrGone)
				return false
			}
			continue
		}
		misses = 0
		phase := info["CurrentTransportState"]
		running := phase == "PLAYING" || phase == "PAUSED_PLAYBACK"
		if uri := strings.TrimSpace(where["TrackURI"]); running && uri != "" && uri != item.URL {
			d.Leave()
			return false
		}
		if running && !placed {
			_, err := d.move(d.ctx, "Seek", field{"Unit", "REL_TIME"}, field{"Target", clock(item.At)})
			placed = err == nil || time.Since(began) > startsIn
			continue
		}
		moved = moved || running
		at, known := seconds(where["RelTime"])
		length, long := seconds(where["TrackDuration"])
		d.change(func(state *State) {
			if long && length > 0 {
				state.Length = length
			}
			if running && known {
				state.At = at
			}
			switch phase {
			case "PLAYING":
				state.Phase = Playing
			case "PAUSED_PLAYBACK":
				state.Phase = Paused
			case "TRANSITIONING":
				state.Phase = Loading
			}
		})
		if phase != "STOPPED" && phase != "NO_MEDIA_PRESENT" || d.stops.Load() {
			continue
		}
		if !moved {
			if time.Since(began) > startsIn {
				d.fail(ErrRefused)
				return false
			}
			continue
		}
		if now := d.State(); now.Length > 0 && now.Length-now.At < max(gapAtEnd, 2*looksAt.Seconds()+gapAtEnd) {
			return true
		}
		d.Leave()
		return false
	}
}

func (d *dlnaRemote) sound(ctx context.Context, action string, fields ...field) (map[string]string, error) {
	if d.device.rendering == "" {
		return nil, errors.New("this TV's volume can't be changed from here")
	}
	return command(ctx, d.device.rendering, sounds, action, append([]field{{"Channel", "Master"}}, fields...)...)
}

func (d *dlnaRemote) SetPlaying(ctx context.Context, playing bool) error {
	if playing {
		_, err := d.move(ctx, "Play", field{"Speed", "1"})
		return d.nowIs(Playing, err)
	}
	_, err := d.move(ctx, "Pause")
	return d.nowIs(Paused, err)
}

func (d *dlnaRemote) nowIs(phase Phase, err error) error {
	if err == nil {
		d.change(func(state *State) { state.Phase = phase })
	}
	return err
}

func (d *dlnaRemote) Seek(ctx context.Context, to float64) error {
	_, err := d.move(ctx, "Seek", field{"Unit", "REL_TIME"}, field{"Target", clock(to)})
	if err == nil {
		d.change(func(state *State) { state.At = to })
	}
	return err
}

func (d *dlnaRemote) SetVolume(ctx context.Context, to float64) error {
	_, err := d.sound(ctx, "SetVolume", field{"DesiredVolume", strconv.Itoa(int(math.Round(to * 100)))})
	if err == nil {
		d.change(func(state *State) { state.Volume = to })
	}
	return err
}

func (d *dlnaRemote) Stop(ctx context.Context) error {
	d.stops.Store(true)
	if _, err := d.move(ctx, "Stop"); err != nil && !errors.Is(err, ErrRefused) {
		d.stops.Store(false)
		return err
	}
	d.Leave()
	return nil
}

func (d *dlnaRemote) Leave() {
	d.change(func(state *State) { state.Phase = Left })
}
