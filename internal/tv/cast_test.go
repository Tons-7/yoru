package tv

import (
	"crypto/tls"
	"encoding/json"
	"errors"
	"net"
	"net/http/httptest"
	"sync"
	"testing"
	"time"
)

type fakeCast struct {
	listener net.Listener
	mu       sync.Mutex
	conn     net.Conn
	heard    []map[string]any
	refuses  bool
}

func newFakeCast(t *testing.T) *fakeCast {
	t.Helper()
	lent := httptest.NewTLSServer(nil)
	certificate := lent.TLS.Certificates[0]
	lent.Close()
	listener, err := tls.Listen("tcp", "127.0.0.1:0", &tls.Config{Certificates: []tls.Certificate{certificate}})
	if err != nil {
		t.Fatal(err)
	}
	f := &fakeCast{listener: listener}
	t.Cleanup(func() {
		listener.Close()
		f.cut()
	})
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			f.mu.Lock()
			f.conn = conn
			f.mu.Unlock()
			go f.serve(conn)
		}
	}()
	return f
}

func (f *fakeCast) device() Device {
	return Device{ID: "cast-1", Name: "Living room", Kind: Cast, Address: f.listener.Addr().String()}
}

func (f *fakeCast) cut() {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.conn != nil {
		f.conn.Close()
	}
}

func (f *fakeCast) say(conn net.Conn, from, space string, body map[string]any) {
	raw, _ := json.Marshal(body)
	f.mu.Lock()
	defer f.mu.Unlock()
	conn.Write(frame{from, yoruIs, space, string(raw)}.encode())
}

func (f *fakeCast) tells(media ...map[string]any) {
	f.mu.Lock()
	conn := f.conn
	f.mu.Unlock()
	f.say(conn, "app-1", spaceMedia, map[string]any{"type": "MEDIA_STATUS", "requestId": 0, "status": media})
}

func (f *fakeCast) asked(kind string) map[string]any {
	f.mu.Lock()
	defer f.mu.Unlock()
	for i := len(f.heard) - 1; i >= 0; i-- {
		if f.heard[i]["type"] == kind {
			return f.heard[i]
		}
	}
	return nil
}

func receiverSays(id any, apps ...map[string]any) map[string]any {
	return map[string]any{"type": "RECEIVER_STATUS", "requestId": id,
		"status": map[string]any{"applications": apps, "volume": map[string]any{"level": 0.4, "muted": false}}}
}

func (f *fakeCast) serve(conn net.Conn) {
	app := map[string]any{"appId": playerApp, "sessionId": "session-1", "transportId": "app-1"}
	for {
		got, err := readFrame(conn)
		if err != nil {
			return
		}
		var body map[string]any
		json.Unmarshal([]byte(got.body), &body)
		f.mu.Lock()
		f.heard = append(f.heard, body)
		refuses := f.refuses
		f.mu.Unlock()
		id := body["requestId"]
		switch body["type"] {
		case "PING":
			f.say(conn, receiver, spaceBeat, map[string]any{"type": "PONG"})
		case "LAUNCH":
			f.say(conn, receiver, spaceTV, receiverSays(id, app))
		case "STOP":
			f.say(conn, receiver, spaceTV, receiverSays(id))
		case "GET_STATUS":
			if got.space == spaceTV {
				f.say(conn, receiver, spaceTV, receiverSays(id, app))
				continue
			}
			f.say(conn, "app-1", spaceMedia, map[string]any{"type": "MEDIA_STATUS", "requestId": id, "status": []any{}})
		case "LOAD", "QUEUE_LOAD":
			if refuses {
				f.say(conn, "app-1", spaceMedia, map[string]any{"type": "LOAD_FAILED", "requestId": id})
				continue
			}
			f.say(conn, "app-1", spaceMedia, map[string]any{"type": "MEDIA_STATUS", "requestId": id,
				"status": []any{media("http://yoru/1", "PLAYING", "", 60)}})
		case "SET_VOLUME":
			f.say(conn, receiver, spaceTV, receiverSays(id, app))
		case "PAUSE":
			f.say(conn, "app-1", spaceMedia, map[string]any{"type": "MEDIA_STATUS", "requestId": id,
				"status": []any{media("http://yoru/1", "PAUSED", "", 70)}})
		case "SEEK", "PLAY":
			f.say(conn, "app-1", spaceMedia, map[string]any{"type": "MEDIA_STATUS", "requestId": id,
				"status": []any{media("http://yoru/1", "PLAYING", "", 300)}})
		}
	}
}

func media(url, state, why string, at float64) map[string]any {
	return map[string]any{"mediaSessionId": 5, "playerState": state, "idleReason": why, "currentTime": at,
		"media": map[string]any{"contentId": url, "duration": 1400.0}}
}

func until(t *testing.T, what string, is func() bool) {
	t.Helper()
	for end := time.Now().Add(10 * time.Second); time.Now().Before(end); time.Sleep(5 * time.Millisecond) {
		if is() {
			return
		}
	}
	t.Fatalf("never happened: %s", what)
}

func faster(t *testing.T, value *time.Duration, to time.Duration) {
	was := *value
	*value = to
	t.Cleanup(func() { *value = was })
}

var two = []Item{
	{Key: "7-1", URL: "http://yoru/1", Type: "application/vnd.apple.mpegurl", Title: "Show", Subtitle: "Episode 1", At: 60,
		Track: &Track{URL: "http://yoru/1.vtt", Language: "en"}},
	{Key: "7-2", URL: "http://yoru/2", Type: "application/vnd.apple.mpegurl", Title: "Show", Subtitle: "Episode 2"},
}

func TestAChromecastPlaysAndObeys(t *testing.T) {
	f := newFakeCast(t)
	remote := Play(f.device(), two[:1], json.RawMessage(`{"fontScale":1.2}`))
	defer remote.Leave()
	until(t, "playing", func() bool { return remote.State().Phase == Playing })
	if now := remote.State(); now.Key != "7-1" || now.At < 60 || now.At > 62 || now.Length != 1400 || now.Volume != 0.4 {
		t.Errorf("state = %+v", now)
	}
	load := f.asked("LOAD")
	about, _ := load["media"].(map[string]any)
	if load["currentTime"] != 60.0 || about["contentId"] != "http://yoru/1" || len(about["tracks"].([]any)) != 1 {
		t.Errorf("load = %v", load)
	}
	ctx := t.Context()
	if err := remote.SetPlaying(ctx, false); err != nil || remote.State().Phase != Paused {
		t.Errorf("pause: %v, %+v", err, remote.State())
	}
	if err := remote.Seek(ctx, 300); err != nil || remote.State().At < 300 {
		t.Errorf("seek: %v, %+v", err, remote.State())
	}
	if err := remote.SetVolume(ctx, 0.7); err != nil {
		t.Errorf("volume: %v", err)
	}
	if volume, _ := f.asked("SET_VOLUME")["volume"].(map[string]any); volume["level"] != 0.7 {
		t.Errorf("volume = %v", volume)
	}
	if err := remote.Stop(ctx); err != nil || f.asked("STOP")["sessionId"] != "session-1" || remote.State().Phase != Left {
		t.Errorf("stop: %v, %+v", err, remote.State())
	}
	select {
	case <-remote.Done():
	default:
		t.Error("it isn't done after a stop")
	}
}

func TestAChromecastGoesOnToTheNextEpisode(t *testing.T) {
	f := newFakeCast(t)
	remote := Play(f.device(), two, nil)
	defer remote.Leave()
	until(t, "playing", func() bool { return remote.State().Phase == Playing })
	if queue := f.asked("QUEUE_LOAD"); queue == nil || len(queue["items"].([]any)) != 2 {
		t.Fatalf("queue = %v", queue)
	}
	f.tells(media("http://yoru/1", "IDLE", "FINISHED", 1400))
	until(t, "between the two", func() bool { return remote.State().Phase == Loading })
	f.tells(media("http://yoru/2", "PLAYING", "", 3))
	until(t, "the second", func() bool { now := remote.State(); return now.Key == "7-2" && now.Phase == Playing && now.At < 10 })
	f.tells(media("http://yoru/2", "IDLE", "FINISHED", 1400))
	until(t, "the end", func() bool { return remote.State().Phase == Ended })
}

func TestAChromecastTakenByAnotherAppIsLeft(t *testing.T) {
	f := newFakeCast(t)
	remote := Play(f.device(), two[:1], nil)
	until(t, "playing", func() bool { return remote.State().Phase == Playing })
	f.mu.Lock()
	conn := f.conn
	f.mu.Unlock()
	f.say(conn, receiver, spaceTV, receiverSays(0, map[string]any{"appId": "other", "sessionId": "x", "transportId": "y"}))
	until(t, "left", func() bool { return remote.State().Phase == Left })
}

func TestAChromecastThatRefusesSaysSo(t *testing.T) {
	f := newFakeCast(t)
	f.refuses = true
	remote := Play(f.device(), two[:1], nil)
	until(t, "failed", func() bool { return remote.State().Phase == Failed })
	if remote.State().Problem == "" {
		t.Error("no reason given")
	}
}

func TestAChromecastIsPickedUpAgainAfterTheLineDrops(t *testing.T) {
	f := newFakeCast(t)
	remote := Play(f.device(), two[:1], nil)
	defer remote.Leave()
	until(t, "playing", func() bool { return remote.State().Phase == Playing })
	f.mu.Lock()
	before := f.conn
	f.mu.Unlock()
	f.cut()
	until(t, "a new line", func() bool {
		f.mu.Lock()
		defer f.mu.Unlock()
		return f.conn != before
	})
	until(t, "obeys again", func() bool { return remote.SetPlaying(t.Context(), false) == nil })
	if now := remote.State(); now.Phase != Paused {
		t.Errorf("state = %+v", now)
	}
}

func TestAChromecastThatIsOffIsGone(t *testing.T) {
	f := newFakeCast(t)
	device := f.device()
	f.listener.Close()
	remote := Play(device, two[:1], nil)
	until(t, "failed", func() bool { return remote.State().Phase == Failed })
	if err := remote.Seek(t.Context(), 4); !errors.Is(err, errNotYet) {
		t.Errorf("seek = %v", err)
	}
}
