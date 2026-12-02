package push

import (
	"crypto/ecdh"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"yoru/internal/db"
	"yoru/internal/store"
)

func TestSendToOneDevice(t *testing.T) {
	conn, err := db.Open(filepath.Join(t.TempDir(), "t.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	st := store.New(conn)
	device, _ := ecdh.P256().GenerateKey(nil)
	asked := map[string]int{}
	push := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		io.ReadAll(r.Body)
		asked[r.URL.Path]++
		switch r.URL.Path {
		case "/gone":
			w.WriteHeader(http.StatusGone)
		case "/missing":
			w.WriteHeader(http.StatusNotFound)
		case "/broken":
			w.WriteHeader(http.StatusInternalServerError)
		default:
			w.WriteHeader(http.StatusCreated)
		}
	}))
	t.Cleanup(push.Close)
	sub := func(path string) store.PushSubscription {
		s := store.PushSubscription{Endpoint: push.URL + path, P256dh: b64.EncodeToString(device.PublicKey().Bytes()),
			Auth: b64.EncodeToString(make([]byte, 16)), Origin: "https://yoru.example"}
		if err := st.SavePushSubscription(t.Context(), s); err != nil {
			t.Fatal(err)
		}
		return s
	}
	keys, _ := NewKeys()
	s := NewSender(keys, st, slog.New(slog.DiscardHandler))

	for path, c := range map[string]struct{ fails, kept bool }{
		"/live": {false, true}, "/gone": {true, false}, "/missing": {true, false}, "/broken": {true, true},
	} {
		err := s.SendTo(t.Context(), sub(path), Alert{Title: "x"})
		if (err != nil) != c.fails {
			t.Errorf("%s: err = %v", path, err)
		}
		subs, _ := st.PushSubscriptions(t.Context())
		kept := false
		for _, left := range subs {
			kept = kept || strings.HasSuffix(left.Endpoint, path)
		}
		if kept != c.kept {
			t.Errorf("%s kept: %v, want %v", path, kept, c.kept)
		}
	}

	if err := s.SendTo(t.Context(), sub("/long"), Alert{Title: "x", Body: strings.Repeat("あ", 5000)}); err != nil || asked["/long"] != 1 {
		t.Errorf("a long body: %v, sent %d times; want it cut to fit", err, asked["/long"])
	}
	if err := s.SendTo(t.Context(), sub("/long"), Alert{Title: strings.Repeat("a", 5000)}); err == nil || asked["/long"] != 1 {
		t.Errorf("a title too long to cut: %v, sent %d times", err, asked["/long"])
	}
	if subs, _ := st.PushSubscriptions(t.Context()); len(subs) != 3 {
		t.Errorf("%d subscriptions left, want the live, broken and long ones", len(subs))
	}

	bad := sub("/bad")
	bad.P256dh = "%%%"
	if err := s.SendTo(t.Context(), bad, Alert{Title: "x"}); err == nil || asked["/bad"] != 0 {
		t.Errorf("an unreadable key: %v, sent %d times", err, asked["/bad"])
	}
	if subs, _ := st.PushSubscriptions(t.Context()); len(subs) != 3 {
		t.Errorf("%d subscriptions left, want the unreadable one forgotten", len(subs))
	}
}
