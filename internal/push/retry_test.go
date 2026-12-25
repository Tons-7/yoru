package push

import (
	"bytes"
	"crypto/ecdh"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/db"
	"yoru/internal/store"
)

func TestAnAlertThatFailsIsTriedAgain(t *testing.T) {
	waits := retryWaits
	retryWaits = []time.Duration{time.Millisecond, time.Millisecond, time.Millisecond}
	t.Cleanup(func() { retryWaits = waits })

	conn, err := db.Open(filepath.Join(t.TempDir(), "t.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	st := store.New(conn)

	var mu sync.Mutex
	asked := map[string]int{}
	service := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		io.Copy(io.Discard, r.Body)
		mu.Lock()
		asked[r.URL.Path]++
		n := asked[r.URL.Path]
		mu.Unlock()
		switch {
		case r.URL.Path == "/busy" && n < 3:
			w.WriteHeader(http.StatusTooManyRequests)
		case r.URL.Path == "/broken":
			w.WriteHeader(http.StatusBadGateway)
		case r.URL.Path == "/refused":
			w.WriteHeader(http.StatusForbidden)
		case r.URL.Path == "/secret-address":
			panic(http.ErrAbortHandler)
		default:
			w.WriteHeader(http.StatusCreated)
		}
	}))
	t.Cleanup(service.Close)
	device, _ := ecdh.P256().GenerateKey(nil)
	for _, path := range []string{"/busy", "/broken", "/refused", "/secret-address"} {
		if err := st.SavePushSubscription(t.Context(), store.PushSubscription{Endpoint: service.URL + path,
			P256dh: b64.EncodeToString(device.PublicKey().Bytes()), Auth: b64.EncodeToString(make([]byte, 16)),
			Origin: "https://yoru.example"}); err != nil {
			t.Fatal(err)
		}
	}

	keys, _ := NewKeys()
	var log bytes.Buffer
	NewSender(keys, st, slog.New(slog.NewTextHandler(&log, nil))).Send(t.Context(), Alert{Title: "x"})
	for path, want := range map[string]int{"/busy": 3, "/broken": 4, "/refused": 1, "/secret-address": 4} {
		if asked[path] != want {
			t.Errorf("%s was tried %d times, want %d", path, asked[path], want)
		}
	}
	if strings.Contains(log.String(), "secret-address") {
		t.Errorf("the log holds a phone's private address:\n%s", log.String())
	}
	if strings.Count(log.String(), "push: send") != 3 {
		t.Errorf("want one line for each phone that never got it:\n%s", log.String())
	}
}
