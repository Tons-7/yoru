package server

import (
	"bytes"
	"context"
	"crypto/aes"
	"crypto/cipher"
	"crypto/ecdh"
	"crypto/hkdf"
	"crypto/rand"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/url"
	"slices"
	"strings"
	"sync"
	"time"

	"yoru/internal/update"
)

const (
	carryTake = "take"
	carryGive = "give"

	carryAsking  = "asking"
	carryWaiting = "waiting"
	carryComing  = "coming"
	carryReady   = "ready"
	carrySent    = "sent"
	carryFailed  = "failed"

	carryKept   = 15 * time.Minute
	carryMost   = 32 << 20
	carryMisses = 15
)

var (
	carryLook    = 2 * time.Second
	carryComes   = time.Minute
	carryAccount = 20 * time.Second
)

var openToAsk = map[string]bool{
	"/api/pair/ask": true, "/api/carry/ask": true, "/api/carry/key": true, "/api/carry/wait": true, "/api/carry/give": true,
}

type carryAsk struct {
	way     string
	own     *ecdh.PrivateKey
	shared  []byte
	attempt int
}

type carryState struct {
	way     string
	stage   string
	code    string
	problem string
	from    string
	setup   *carriedSetup
	changed time.Time
	attempt int
}

type carrying struct {
	mu    sync.Mutex
	stop  context.CancelFunc
	state carryState
}

func carryKeys() (*ecdh.PrivateKey, []byte, error) {
	own, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		return nil, nil, err
	}
	return own, own.PublicKey().Bytes(), nil
}

func carryShared(own *ecdh.PrivateKey, theirs, asker, asked []byte) ([]byte, error) {
	key, err := ecdh.X25519().NewPublicKey(theirs)
	if err != nil {
		return nil, err
	}
	secret, err := own.ECDH(key)
	if err != nil {
		return nil, err
	}
	return hkdf.Key(sha256.New, secret, append(bytes.Clone(asker), asked...), "yoru carried setup", 32)
}

func carryPromise(key []byte) []byte {
	sum := sha256.Sum256(key)
	return sum[:]
}

func carryCode(way string, asker, asked []byte) string {
	sum := sha256.Sum256(slices.Concat([]byte("yoru copy code "+way+" "), asker, asked))
	code := make([]byte, 6)
	for i := range code {
		code[i] = pairAlphabet[int(sum[i])%len(pairAlphabet)]
	}
	return string(code)
}

func carrySeal(shared []byte, way string, setup *carriedSetup) ([]byte, error) {
	raw, err := json.Marshal(setup)
	if err != nil {
		return nil, err
	}
	gcm, err := carryCipher(shared)
	if err != nil {
		return nil, err
	}
	nonce := make([]byte, gcm.NonceSize())
	rand.Read(nonce)
	return gcm.Seal(nonce, nonce, raw, []byte(way)), nil
}

func carryOpen(shared []byte, way string, sealed []byte) (*carriedSetup, error) {
	gcm, err := carryCipher(shared)
	if err != nil {
		return nil, err
	}
	if len(sealed) < gcm.NonceSize() {
		return nil, errNotASetup
	}
	raw, err := gcm.Open(nil, sealed[:gcm.NonceSize()], sealed[gcm.NonceSize():], []byte(way))
	if err != nil {
		return nil, errNotASetup
	}
	return readSetup(raw)
}

func carryCipher(shared []byte) (cipher.AEAD, error) {
	block, err := aes.NewCipher(shared)
	if err != nil {
		return nil, err
	}
	return cipher.NewGCM(block)
}

func fromBrowser(r *http.Request) bool {
	return r.Header.Get("Origin") != "" || r.Header.Get("Sec-Fetch-Site") != "" || r.Header.Get("Sec-Fetch-Mode") != ""
}

func (s *Server) carryAsked(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Way string `json:"way"`
	}
	if !decode(w, r, &body) {
		return
	}
	switch {
	case fromBrowser(r):
		send(w, http.StatusForbidden, map[string]any{"error": "not for browsers"})
		return
	case body.Way != carryTake && body.Way != carryGive:
		send(w, http.StatusBadRequest, map[string]any{"error": "invalid request body"})
		return
	case s.accessToken() == "" && !fromHost(r):
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "remote access is not configured"})
		return
	}
	own, public, err := carryKeys()
	if err != nil {
		s.fail(w, "copy setup", err)
		return
	}
	now := time.Now()
	s.pairMu.Lock()
	s.expirePairs(now)
	s.forgetOldAsk(clientAddr(r))
	secret, p := s.newPairing(r, now, true)
	if p != nil {
		p.carry = &carryAsk{way: body.Way, own: own}
	}
	s.pairMu.Unlock()
	if p == nil {
		send(w, http.StatusTooManyRequests, map[string]any{
			"error": "Too many devices are waiting to pair. Try again in a few minutes.",
		})
		return
	}
	send(w, http.StatusOK, map[string]any{"secret": secret, "promise": carryPromise(public), "from": thisDevice()})
}

func (s *Server) carryMet(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Key []byte `json:"key"`
	}
	if !decode(w, r, &body) {
		return
	}
	s.pairMu.Lock()
	defer s.pairMu.Unlock()
	_, p := s.carryPair(r)
	if p == nil || p.carry.shared != nil {
		send(w, http.StatusForbidden, map[string]any{"error": "that code has run out"})
		return
	}
	public := p.carry.own.PublicKey().Bytes()
	shared, err := carryShared(p.carry.own, body.Key, body.Key, public)
	if err != nil {
		send(w, http.StatusBadRequest, map[string]any{"error": "invalid request body"})
		return
	}
	p.carry.shared, p.code = shared, carryCode(p.carry.way, body.Key, public)
	send(w, http.StatusOK, map[string]any{"key": public})
}

func (s *Server) forgetOldAsk(addr string) {
	from, oldest := 0, ""
	for secret, p := range s.pairs {
		if p.addr != addr {
			continue
		}
		from++
		if p.carry != nil && !p.approved && (oldest == "" || p.created.Before(s.pairs[oldest].created)) {
			oldest = secret
		}
	}
	if from >= pairPerAddr && oldest != "" {
		delete(s.pairs, oldest)
	}
}

func (s *Server) carryConfirm(w http.ResponseWriter, r *http.Request, p *pairing, sure bool) {
	if !fromHost(r) {
		send(w, http.StatusForbidden, map[string]any{"error": "Type this code on the computer running Yoru itself."})
		return
	}
	if sure && !p.approved {
		p.approved = true
		s.log.Info("copying the setup allowed", "device", p.name, "way", p.carry.way)
		if p.carry.way == carryGive {
			p.carry.attempt = s.carry.begin(carryTake, carryComing, nil)
		}
	}
	send(w, http.StatusOK, map[string]any{"paired": p.name, "carry": p.carry.way, "allowed": p.approved})
}

func (s *Server) carryPair(r *http.Request) (string, *pairing) {
	secret, _ := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
	s.expirePairs(time.Now())
	if p := s.pairs[secret]; p != nil && p.carry != nil {
		return secret, p
	}
	return "", nil
}

func (s *Server) carryWaited(w http.ResponseWriter, r *http.Request) {
	s.pairMu.Lock()
	secret, p := s.carryPair(r)
	approved := p != nil && p.approved
	s.pairMu.Unlock()
	switch {
	case p == nil:
		send(w, http.StatusOK, map[string]any{"status": "expired"})
	case !approved:
		send(w, http.StatusOK, map[string]any{"status": "waiting"})
	case p.carry.way == carryGive:
		send(w, http.StatusOK, map[string]any{"status": "approved"})
	default:
		setup, err := s.ownSetup(r.Context())
		if err != nil {
			s.fail(w, "copy setup", err)
			return
		}
		sealed, err := carrySeal(p.carry.shared, carryTake, setup)
		if err != nil {
			s.fail(w, "copy setup", err)
			return
		}
		s.pairMu.Lock()
		_, unused := s.pairs[secret]
		delete(s.pairs, secret)
		s.pairMu.Unlock()
		if !unused {
			send(w, http.StatusOK, map[string]any{"status": "expired"})
			return
		}
		s.log.Info("setup copied to another device", "device", p.name)
		send(w, http.StatusOK, map[string]any{"status": "approved", "sealed": sealed})
	}
}

func (s *Server) carryGiven(w http.ResponseWriter, r *http.Request) {
	s.pairMu.Lock()
	secret, p := s.carryPair(r)
	fine := p != nil && p.approved && p.carry.way == carryGive
	if fine {
		delete(s.pairs, secret)
	}
	s.pairMu.Unlock()
	if !fine {
		send(w, http.StatusForbidden, map[string]any{"error": "that code has run out"})
		return
	}
	sealed, err := io.ReadAll(http.MaxBytesReader(w, r.Body, carryMost))
	if err != nil {
		s.carry.fail(p.carry.attempt, errCarryLost)
		send(w, http.StatusBadRequest, map[string]any{"error": "could not read the setup"})
		return
	}
	setup, err := carryOpen(p.carry.shared, carryGive, sealed)
	if err != nil {
		s.carry.fail(p.carry.attempt, err)
		send(w, http.StatusBadRequest, map[string]any{"error": err.Error()})
		return
	}
	if !s.carry.hold(p.carry.attempt, setup) {
		send(w, http.StatusConflict, map[string]any{"error": "that copy was cancelled"})
		return
	}
	send(w, http.StatusOK, map[string]any{"ok": true})
}

func (c *carrying) begin(way, stage string, stop context.CancelFunc) int {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.forget()
	c.stop, c.state.way, c.state.stage = stop, way, stage
	return c.state.attempt
}

func (c *carrying) forget() {
	if c.stop != nil {
		c.stop()
	}
	c.stop, c.state = nil, carryState{attempt: c.state.attempt + 1, changed: time.Now()}
}

func (c *carrying) tell(attempt int, change func(*carryState)) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	if attempt != c.state.attempt {
		return false
	}
	change(&c.state)
	c.state.changed = time.Now()
	return true
}

func (c *carrying) hold(attempt int, setup *carriedSetup) bool {
	return c.tell(attempt, func(now *carryState) {
		now.stage, now.problem, now.code, now.from, now.setup = carryReady, "", "", setup.From, setup
	})
}

func (c *carrying) fail(attempt int, why error) {
	c.tell(attempt, func(now *carryState) {
		now.stage, now.problem, now.code, now.setup = carryFailed, why.Error(), "", nil
	})
}

func (c *carrying) clear() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.forget()
}

func (c *carrying) finish(attempt int) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if attempt == c.state.attempt {
		c.forget()
	}
}

func (c *carrying) now() carryState {
	c.mu.Lock()
	defer c.mu.Unlock()
	age := time.Since(c.state.changed)
	switch c.state.stage {
	case carryComing:
		if age > carryComes {
			c.state.stage, c.state.problem, c.state.changed = carryFailed, errCarryLost.Error(), time.Now()
		}
	case carryReady, carrySent, carryFailed:
		if age > carryKept {
			c.forget()
		}
	}
	return c.state
}

func (s *Server) carryStart(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Base string `json:"base"`
		Way  string `json:"way"`
	}
	if !decode(w, r, &body) {
		return
	}
	base, err := url.Parse(body.Base)
	if err != nil || base.Scheme != "http" || base.Host == "" || body.Way != carryTake && body.Way != carryGive {
		send(w, http.StatusBadRequest, map[string]any{"error": "That address doesn't look right."})
		return
	}
	ctx, stop := context.WithTimeout(context.Background(), pairFor)
	attempt := s.carry.begin(body.Way, carryAsking, stop)
	go func() {
		defer stop()
		err := s.carryOn(ctx, attempt, "http://"+base.Host, body.Way)
		if err == nil {
			return
		}
		if errors.Is(ctx.Err(), context.DeadlineExceeded) {
			err = errCarryOld
		}
		s.carry.fail(attempt, err)
	}()
	s.carryNow(w, r)
}

func (s *Server) carryNow(w http.ResponseWriter, r *http.Request) {
	now := s.carry.now()
	out := map[string]any{
		"stage": now.stage, "way": now.way, "code": now.code, "problem": now.problem, "from": now.from,
	}
	if now.setup != nil {
		parts, err := s.setupView(r.Context(), now.setup)
		if err != nil {
			s.fail(w, "copied setup", err)
			return
		}
		out["parts"] = parts
	}
	send(w, http.StatusOK, out)
}

func (s *Server) carryApply(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Parts []string `json:"parts"`
	}
	if !decode(w, r, &body) {
		return
	}
	now := s.carry.now()
	if now.setup == nil {
		send(w, http.StatusConflict, map[string]any{"error": "That copy is gone. Start again."})
		return
	}
	ctx, cancel := context.WithTimeout(context.WithoutCancel(r.Context()), time.Minute)
	defer cancel()
	failed := s.takeSetup(ctx, now.setup, body.Parts)
	if len(failed) == 0 {
		s.carry.finish(now.attempt)
	}
	send(w, http.StatusOK, map[string]any{"failed": failed})
}

func (s *Server) carryCancel(w http.ResponseWriter, _ *http.Request) {
	s.carry.clear()
	send(w, http.StatusOK, map[string]any{"ok": true})
}

var (
	errCarryAway = errors.New("Yoru there isn't answering. Check that it's open, that Allow other devices is on, and that both are on the same Wi-Fi. " +
		"On a Windows PC, also look at Firewall in Settings, under Phones and TVs.")
	errCarryOld  = errors.New("That code has run out. Start again for a new one.")
	errCarryLate = errors.New("Yoru there is too old for this. Update it first.")
	errCarryLost = errors.New("The connection was lost. Start again.")
	errCarryOff  = errors.New("The copy was cancelled on the other device.")
	errCarryOdd  = errors.New("Yoru there couldn't read this. Update Yoru on both devices and try again.")
)

var carryClient = &http.Client{
	Timeout:       20 * time.Second,
	CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
}

func (s *Server) carryTalk(ctx context.Context, link, secret string, body []byte, out any) error {
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, link, bytes.NewReader(body))
	if err != nil {
		return errCarryAway
	}
	req.Header.Set("User-Agent", "Yoru/"+update.Version+" ("+strings.TrimSuffix(thisDevice(), " PC")+")")
	req.Header.Set("Content-Type", "application/json")
	if secret != "" {
		req.Header.Set("Authorization", "Bearer "+secret)
	}
	res, err := carryClient.Do(req)
	if err != nil {
		return errCarryAway
	}
	defer res.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(res.Body, carryMost*2))
	if err != nil {
		return errCarryAway
	}
	switch res.StatusCode {
	case http.StatusOK:
		if json.Unmarshal(raw, out) != nil {
			return errCarryLate
		}
		return nil
	case http.StatusUnauthorized, http.StatusNotFound, http.StatusMethodNotAllowed:
		return errCarryLate
	case http.StatusBadRequest:
		return errCarryOdd
	case http.StatusConflict:
		return errCarryOff
	case http.StatusForbidden:
		if secret != "" {
			return errCarryOld
		}
	case http.StatusTooManyRequests:
		return errors.New("Too many devices are waiting there. Try again in a few minutes.")
	}
	return errCarryAway
}

func (s *Server) carryOn(ctx context.Context, attempt int, base, way string) error {
	own, public, err := carryKeys()
	if err != nil {
		return errCarryLost
	}
	asking, _ := json.Marshal(map[string]any{"way": way})
	var asked struct {
		Secret  string `json:"secret"`
		Promise []byte `json:"promise"`
		From    string `json:"from"`
	}
	if err := s.carryTalk(ctx, base+"/api/carry/ask", "", asking, &asked); err != nil {
		return err
	}
	if asked.Secret == "" || len(asked.Promise) == 0 {
		return errCarryLate
	}
	meeting, _ := json.Marshal(map[string]any{"key": public})
	var met struct {
		Key []byte `json:"key"`
	}
	if err := s.carryTalk(ctx, base+"/api/carry/key", asked.Secret, meeting, &met); err != nil {
		return err
	}
	shared, err := carryShared(own, met.Key, public, met.Key)
	if err != nil || !bytes.Equal(carryPromise(met.Key), asked.Promise) {
		return errCarryLost
	}
	code := carryCode(way, public, met.Key)
	s.carry.tell(attempt, func(now *carryState) {
		now.stage, now.code, now.from = carryWaiting, code[:3]+"-"+code[3:], cleanName(asked.From, "")
	})
	misses := 0
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(carryLook):
		}
		var told struct {
			Status string `json:"status"`
			Sealed []byte `json:"sealed"`
		}
		err := s.carryTalk(ctx, base+"/api/carry/wait", asked.Secret, nil, &told)
		switch {
		case err != nil:
			if misses++; misses > carryMisses {
				return errCarryLost
			}
		case told.Status == "expired":
			return errCarryOld
		case told.Status != "approved":
			misses = 0
		case way == carryGive:
			return s.carrySend(ctx, attempt, base, asked.Secret, shared)
		default:
			setup, err := carryOpen(shared, carryTake, told.Sealed)
			if err != nil {
				return err
			}
			s.carry.hold(attempt, setup)
			return nil
		}
	}
}

func (s *Server) carrySend(ctx context.Context, attempt int, base, secret string, shared []byte) error {
	setup, err := s.ownSetup(ctx)
	if err != nil {
		s.log.Error("copy setup", "err", err)
		return errCarryLost
	}
	sealed, err := carrySeal(shared, carryGive, setup)
	if err != nil {
		return errCarryLost
	}
	var told struct{}
	if err := s.carryTalk(ctx, base+"/api/carry/give", secret, sealed, &told); err != nil {
		return err
	}
	s.carry.tell(attempt, func(now *carryState) { now.stage, now.code = carrySent, "" })
	return nil
}
