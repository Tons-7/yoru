package tv

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"slices"
	"sync"
	"time"
)

const (
	yoruIs     = "sender-yoru"
	receiver   = "receiver-0"
	playerApp  = "CC1AD845"
	spaceLink  = "urn:x-cast:com.google.cast.tp.connection"
	spaceBeat  = "urn:x-cast:com.google.cast.tp.heartbeat"
	spaceTV    = "urn:x-cast:com.google.cast.receiver"
	spaceMedia = "urn:x-cast:com.google.cast.media"

	gapAtEnd = 3.0
)

var (
	beatEvery  = 5 * time.Second
	silentFor  = 20 * time.Second
	asksEvery  = 10 * time.Second
	backWithin = 40 * time.Second
	opensIn    = 45 * time.Second
	loadsIn    = 3 * time.Minute
)

type told struct {
	Type      string          `json:"type"`
	RequestID int             `json:"requestId"`
	Status    json.RawMessage `json:"status"`
	Reason    string          `json:"reason"`
}

type tvStatus struct {
	Applications []struct {
		AppID       string `json:"appId"`
		SessionID   string `json:"sessionId"`
		TransportID string `json:"transportId"`
	} `json:"applications"`
	Volume *struct {
		Level float64 `json:"level"`
		Muted bool    `json:"muted"`
	} `json:"volume"`
}

type mediaStatus struct {
	MediaSessionID int     `json:"mediaSessionId"`
	PlayerState    string  `json:"playerState"`
	IdleReason     string  `json:"idleReason"`
	CurrentTime    float64 `json:"currentTime"`
	Media          *struct {
		ContentID string  `json:"contentId"`
		Duration  float64 `json:"duration"`
	} `json:"media"`
}

type castLink struct {
	conn   *tls.Conn
	writes sync.Mutex
	mu     sync.Mutex
	last   int
	waits  map[int]chan told
	gone   chan struct{}
	why    error
}

func dial(ctx context.Context, address string, heard func(told)) (*castLink, error) {
	dialer := tls.Dialer{
		NetDialer: &net.Dialer{Timeout: 6 * time.Second},
		Config:    &tls.Config{InsecureSkipVerify: true},
	}
	conn, err := dialer.DialContext(ctx, "tcp", address)
	if err != nil {
		return nil, fmt.Errorf("%w: %w", ErrGone, err)
	}
	l := &castLink{conn: conn.(*tls.Conn), waits: map[int]chan told{}, gone: make(chan struct{})}
	go l.read(heard)
	go l.beat()
	if err := l.send(receiver, spaceLink, map[string]any{"type": "CONNECT", "origin": map[string]any{}}); err != nil {
		l.close(err)
		return nil, err
	}
	return l, nil
}

func (l *castLink) close(why error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.why != nil {
		return
	}
	l.why = why
	close(l.gone)
	l.conn.Close()
}

func (l *castLink) read(heard func(told)) {
	for {
		l.conn.SetReadDeadline(time.Now().Add(silentFor))
		f, err := readFrame(l.conn)
		if err != nil {
			l.close(fmt.Errorf("%w: %w", ErrGone, err))
			return
		}
		var message told
		if json.Unmarshal([]byte(f.body), &message) != nil {
			continue
		}
		switch f.space {
		case spaceBeat:
			if message.Type == "PING" {
				l.send(f.from, spaceBeat, map[string]any{"type": "PONG"})
			}
			continue
		case spaceLink:
			if message.Type == "CLOSE" && f.from == receiver {
				l.close(ErrGone)
				return
			}
			continue
		}
		heard(message)
		l.mu.Lock()
		wait := l.waits[message.RequestID]
		delete(l.waits, message.RequestID)
		l.mu.Unlock()
		if wait != nil {
			wait <- message
		}
	}
}

func (l *castLink) beat() {
	tick := time.NewTicker(beatEvery)
	defer tick.Stop()
	for {
		select {
		case <-l.gone:
			return
		case <-tick.C:
			l.send(receiver, spaceBeat, map[string]any{"type": "PING"})
		}
	}
}

func (l *castLink) send(to, space string, body map[string]any) error {
	raw, err := json.Marshal(body)
	if err != nil {
		return err
	}
	l.writes.Lock()
	defer l.writes.Unlock()
	l.conn.SetWriteDeadline(time.Now().Add(6 * time.Second))
	if _, err := l.conn.Write(frame{yoruIs, to, space, string(raw)}.encode()); err != nil {
		return fmt.Errorf("%w: %w", ErrGone, err)
	}
	return nil
}

func (l *castLink) ask(ctx context.Context, to, space string, body map[string]any) (told, error) {
	answer := make(chan told, 1)
	l.mu.Lock()
	l.last++
	id := l.last
	l.waits[id] = answer
	l.mu.Unlock()
	defer func() {
		l.mu.Lock()
		delete(l.waits, id)
		l.mu.Unlock()
	}()
	body["requestId"] = id
	if err := l.send(to, space, body); err != nil {
		return told{}, err
	}
	select {
	case message := <-answer:
		switch message.Type {
		case "LOAD_FAILED", "INVALID_REQUEST", "LAUNCH_ERROR":
			return message, fmt.Errorf("%w (%s)", ErrRefused, message.Type)
		}
		return message, nil
	case <-l.gone:
		return told{}, ErrGone
	case <-ctx.Done():
		return told{}, fmt.Errorf("%w: no answer", ErrGone)
	}
}

type castRemote struct {
	*shown
	device  Device
	items   []Item
	style   json.RawMessage
	ctx     context.Context
	cancel  context.CancelFunc
	news    chan struct{}
	at      sync.Mutex
	link    *castLink
	app     string
	session string
	media   int
	before  int
	on      int
	loaded  bool
	waits   *time.Timer
	spot    float64
}

func playCast(device Device, items []Item, style json.RawMessage) Remote {
	ctx, cancel := context.WithCancel(context.Background())
	c := &castRemote{shown: newShown(items[0]), device: device, items: items, style: style, ctx: ctx, cancel: cancel,
		news: make(chan struct{}, 1)}
	go c.run()
	go func() {
		<-c.Done()
		cancel()
	}()
	return c
}

func (c *castRemote) run() {
	defer c.hangUp()
	if err := c.start(); err != nil {
		c.fail(err)
		return
	}
	tick := time.NewTicker(asksEvery)
	defer tick.Stop()
	for {
		link, app, media := c.now()
		select {
		case <-c.ctx.Done():
			return
		case <-link.gone:
			if !c.comeBack() {
				return
			}
		case <-tick.C:
			if media > 0 {
				link.send(app, spaceMedia, map[string]any{"type": "GET_STATUS", "requestId": 0})
			}
		}
	}
}

func (c *castRemote) now() (*castLink, string, int) {
	c.at.Lock()
	defer c.at.Unlock()
	return c.link, c.app, c.media
}

func (c *castRemote) hangUp() {
	if link, _, _ := c.now(); link != nil {
		link.close(ErrGone)
	}
}

func (c *castRemote) start() error {
	ctx, cancel := context.WithTimeout(c.ctx, opensIn)
	defer cancel()
	link, err := dial(ctx, c.device.Address, c.hear)
	if err != nil {
		return err
	}
	c.at.Lock()
	c.link = link
	c.at.Unlock()
	if _, err := link.ask(ctx, receiver, spaceTV, map[string]any{"type": "LAUNCH", "appId": playerApp}); err != nil {
		return err
	}
	for {
		if _, app, _ := c.now(); app != "" {
			break
		}
		select {
		case <-c.news:
		case <-time.After(time.Second):
			link.send(receiver, spaceTV, map[string]any{"type": "GET_STATUS", "requestId": 0})
		case <-link.gone:
			return ErrGone
		case <-ctx.Done():
			return ErrGone
		}
	}
	_, app, _ := c.now()
	if err := link.send(app, spaceLink, map[string]any{"type": "CONNECT", "origin": map[string]any{}}); err != nil {
		return err
	}
	c.change(func(state *State) { state.Phase = Loading })
	loading, stop := context.WithTimeout(c.ctx, loadsIn)
	defer stop()
	c.at.Lock()
	c.loaded = true
	c.at.Unlock()
	_, err = link.ask(loading, app, spaceMedia, c.load())
	return err
}

func (c *castRemote) comeBack() bool {
	began := time.Now()
	for time.Since(began) < backWithin {
		select {
		case <-c.ctx.Done():
			return false
		case <-time.After(time.Second):
		}
		ctx, cancel := context.WithTimeout(c.ctx, 8*time.Second)
		link, err := dial(ctx, c.device.Address, c.hear)
		if err != nil {
			cancel()
			continue
		}
		c.at.Lock()
		c.link = link
		app := c.app
		c.at.Unlock()
		_, err = link.ask(ctx, receiver, spaceTV, map[string]any{"type": "GET_STATUS"})
		if err == nil && !c.State().Phase.Over() {
			link.send(app, spaceLink, map[string]any{"type": "CONNECT", "origin": map[string]any{}})
			_, err = link.ask(ctx, app, spaceMedia, map[string]any{"type": "GET_STATUS"})
		}
		cancel()
		if err == nil {
			return !c.State().Phase.Over()
		}
		link.close(ErrGone)
	}
	c.fail(ErrGone)
	return false
}

func (c *castRemote) describe(item Item) map[string]any {
	about := map[string]any{"metadataType": 0, "title": item.Title, "subtitle": item.Subtitle}
	if item.Artwork != "" {
		about["images"] = []any{map[string]any{"url": item.Artwork}}
	}
	media := map[string]any{"contentId": item.URL, "contentUrl": item.URL, "contentType": item.Type, "streamType": "BUFFERED",
		"hlsSegmentFormat": "fmp4", "hlsVideoSegmentFormat": "fmp4", "metadata": about}
	if item.Track != nil {
		track := map[string]any{"trackId": 1, "type": "TEXT", "subtype": "SUBTITLES", "trackContentId": item.Track.URL,
			"trackContentType": "text/vtt", "name": "Subtitles", "language": "und"}
		if item.Track.Language != "" {
			track["language"] = item.Track.Language
		}
		if item.Track.Title != "" {
			track["name"] = item.Track.Title
		}
		media["tracks"] = []any{track}
		if len(c.style) > 0 {
			media["textTrackStyle"] = c.style
		}
	}
	return media
}

func (c *castRemote) load() map[string]any {
	active := func(item Item) []int {
		if item.Track == nil {
			return []int{}
		}
		return []int{1}
	}
	first := c.items[0]
	if len(c.items) == 1 {
		return map[string]any{"type": "LOAD", "media": c.describe(first), "autoplay": true, "currentTime": first.At,
			"activeTrackIds": active(first)}
	}
	queue := make([]any, len(c.items))
	for i, item := range c.items {
		queue[i] = map[string]any{"media": c.describe(item), "autoplay": true, "startTime": item.At, "preloadTime": 30,
			"activeTrackIds": active(item)}
	}
	return map[string]any{"type": "QUEUE_LOAD", "items": queue, "startIndex": 0, "currentTime": first.At, "repeatMode": "REPEAT_OFF"}
}

func (c *castRemote) hear(message told) {
	switch message.Type {
	case "RECEIVER_STATUS":
		var status tvStatus
		if json.Unmarshal(message.Status, &status) == nil {
			c.hearTV(status)
		}
	case "MEDIA_STATUS":
		var all []mediaStatus
		if json.Unmarshal(message.Status, &all) != nil {
			return
		}
		if len(all) > 0 {
			c.hearMedia(all[0])
		} else {
			c.hearNothing()
		}
	}
}

func (c *castRemote) hearNothing() {
	c.at.Lock()
	idle, spot := c.loaded && c.media > 0 && c.waits == nil, c.spot
	c.at.Unlock()
	if !idle {
		return
	}
	c.change(func(state *State) {
		state.At, state.Phase = spot, Left
		if state.Length > 0 && state.Length-spot < gapAtEnd {
			state.Phase = Ended
		}
	})
}

func (c *castRemote) hearTV(status tvStatus) {
	app, session := "", ""
	for _, one := range status.Applications {
		if one.AppID == playerApp {
			app, session = one.TransportID, one.SessionID
		}
	}
	c.at.Lock()
	had, was := c.app, c.session
	if had == "" && app != "" {
		c.app, c.session = app, session
	}
	c.at.Unlock()
	c.change(func(state *State) {
		if status.Volume != nil {
			state.Volume = status.Volume.Level
			if status.Volume.Muted {
				state.Volume = 0
			}
		}
		if had != "" && session != was {
			state.Phase = Left
		}
	})
	select {
	case c.news <- struct{}{}:
	default:
	}
}

func (c *castRemote) hearMedia(status mediaStatus) {
	c.at.Lock()
	if !c.loaded || c.before != 0 && status.MediaSessionID == c.before {
		c.at.Unlock()
		return
	}
	ours := status.Media == nil
	if status.Media != nil {
		for i, item := range c.items {
			if item.URL == status.Media.ContentID {
				if i != c.on {
					c.spot = 0
				}
				c.on, ours = i, true
			}
		}
	}
	fresh := c.media == 0
	if fresh && (status.Media == nil || !ours || status.PlayerState == "IDLE" && status.IdleReason != "ERROR") {
		c.at.Unlock()
		return
	}
	c.media = status.MediaSessionID
	if status.PlayerState != "IDLE" && (status.CurrentTime > 0 || status.PlayerState == "PLAYING") {
		c.spot = status.CurrentTime
	}
	item, last := c.items[c.on], c.on == len(c.items)-1
	if c.waits != nil && status.PlayerState != "IDLE" {
		c.waits.Stop()
		c.waits = nil
	}
	if status.PlayerState == "IDLE" && status.IdleReason == "FINISHED" && !last && c.waits == nil {
		c.waits = time.AfterFunc(loadsIn, func() { c.change(func(state *State) { state.Phase = Ended }) })
	}
	c.at.Unlock()
	c.change(func(state *State) {
		if !ours {
			state.Phase = Left
			return
		}
		if state.Key != item.Key {
			state.Key, state.At, state.Length = item.Key, 0, 0
		}
		if status.Media != nil && status.Media.Duration > 0 {
			state.Length = status.Media.Duration
		}
		switch status.PlayerState {
		case "PLAYING":
			state.Phase = Playing
		case "PAUSED":
			state.Phase = Paused
		case "BUFFERING", "LOADING":
			state.Phase = Loading
		case "IDLE":
			switch status.IdleReason {
			case "ERROR":
				state.Phase, state.Problem, state.Why = Failed, plain(ErrRefused), "the TV stopped with an error"
			case "FINISHED":
				state.At = state.Length
				if state.Phase = Loading; last {
					state.Phase = Ended
				}
			case "CANCELLED", "INTERRUPTED":
				if state.Phase = Left; state.Length > 0 && state.Length-state.At < gapAtEnd {
					state.Phase = Ended
				}
			}
			return
		}
		if status.CurrentTime > 0 || status.PlayerState == "PLAYING" {
			state.At = status.CurrentTime
		}
	})
}

var errNotYet = errors.New("the TV is still opening the episode")

func (c *castRemote) tell(ctx context.Context, body map[string]any) error {
	link, app, media := c.now()
	if link == nil || media == 0 {
		return errNotYet
	}
	body["mediaSessionId"] = media
	_, err := link.ask(ctx, app, spaceMedia, body)
	return err
}

func (c *castRemote) SetPlaying(ctx context.Context, playing bool) error {
	if playing {
		return c.tell(ctx, map[string]any{"type": "PLAY"})
	}
	return c.tell(ctx, map[string]any{"type": "PAUSE"})
}

func (c *castRemote) Seek(ctx context.Context, to float64) error {
	return c.tell(ctx, map[string]any{"type": "SEEK", "currentTime": to})
}

func (c *castRemote) RenewTrack(ctx context.Context, key, url string) error {
	now := c.State()
	if now.Key != key || now.Phase != Playing && now.Phase != Paused {
		return errNotYet
	}
	c.at.Lock()
	link, app := c.link, c.app
	if c.media == 0 || c.items[c.on].Key != key || c.items[c.on].Track == nil {
		c.at.Unlock()
		return errNotYet
	}
	items, track := slices.Clone(c.items[c.on:]), *c.items[c.on].Track
	track.URL = url
	items[0].At, items[0].Track = now.At, &track
	c.items, c.on, c.before, c.media = items, 0, c.media, 0
	load := c.load()
	c.at.Unlock()
	load["autoplay"] = now.Phase == Playing
	if queue, many := load["items"].([]any); many {
		delete(load, "autoplay")
		queue[0].(map[string]any)["autoplay"] = now.Phase == Playing
	}
	_, err := link.ask(ctx, app, spaceMedia, load)
	if errors.Is(err, ErrRefused) {
		c.fail(err)
	} else if err != nil {
		c.at.Lock()
		if c.media == 0 {
			c.media, c.before = c.before, 0
		}
		c.at.Unlock()
	}
	return err
}

func (c *castRemote) SetVolume(ctx context.Context, to float64) error {
	link, _, _ := c.now()
	if link == nil {
		return errNotYet
	}
	volume := map[string]any{"level": to, "muted": false}
	_, err := link.ask(ctx, receiver, spaceTV, map[string]any{"type": "SET_VOLUME", "volume": volume})
	return err
}

func (c *castRemote) Stop(ctx context.Context) error {
	c.at.Lock()
	link, session := c.link, c.session
	c.at.Unlock()
	if link != nil && session != "" {
		_, err := link.ask(ctx, receiver, spaceTV, map[string]any{"type": "STOP", "sessionId": session})
		if err != nil && !errors.Is(err, ErrRefused) && !c.State().Phase.Over() {
			return err
		}
	}
	c.Leave()
	return nil
}

func (c *castRemote) Leave() {
	c.change(func(state *State) { state.Phase = Left })
}
