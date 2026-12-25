package certs

import (
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/pem"
	"errors"
	"io"
	"log/slog"
	"math/big"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestAnExpiredOwnCertificateIsNotOffered(t *testing.T) {
	dir := t.TempDir()
	cert, key := filepath.Join(dir, "c.pem"), filepath.Join(dir, "k.pem")
	at := time.Now().Add(-time.Hour)
	write := func(ends time.Time) {
		priv, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
		if err != nil {
			t.Fatal(err)
		}
		tmpl := &x509.Certificate{SerialNumber: big.NewInt(1), Subject: pkix.Name{CommonName: "own.example"},
			DNSNames: []string{"own.example"}, NotBefore: time.Now().Add(-48 * time.Hour), NotAfter: ends}
		der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &priv.PublicKey, priv)
		if err != nil {
			t.Fatal(err)
		}
		keyDER, _ := x509.MarshalECPrivateKey(priv)
		os.WriteFile(cert, pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der}), 0o600)
		os.WriteFile(key, pem.EncodeToMemory(&pem.Block{Type: "EC PRIVATE KEY", Bytes: keyDER}), 0o600)
		at = at.Add(time.Minute)
		os.Chtimes(cert, at, at)
	}
	write(time.Now().Add(-time.Hour))
	s := New(dir, nil, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if err := s.UseFiles(cert, key); err != nil {
		t.Fatal(err)
	}
	if got := s.Names(); len(got) != 0 {
		t.Errorf("an expired certificate still offers %v", got)
	}
	if st := s.Status(); st.State != StateOff || st.Own != "" {
		t.Errorf("status with an expired certificate = %+v", st)
	}
	write(time.Now().Add(time.Hour))
	if got := s.Names(); len(got) != 1 {
		t.Errorf("the renewed certificate offers %v", got)
	}
	if st := s.Status(); st.State != StateOff || st.Own != "own.example" {
		t.Errorf("status = %+v, want it to name the owner's certificate", st)
	}
}

func TestAKeyThatLandsAfterItsCertificateIsRead(t *testing.T) {
	dir := t.TempDir()
	cert, key := filepath.Join(dir, "c.pem"), filepath.Join(dir, "k.pem")
	c1, k1 := selfSigned(t, 1, []string{"own.example"})
	c2, k2 := selfSigned(t, 2, []string{"own.example"})
	put := func(path string, body []byte, ago time.Duration) {
		os.WriteFile(path, body, 0o600)
		at := time.Now().Add(-ago)
		os.Chtimes(path, at, at)
	}
	put(cert, c1, time.Hour)
	put(key, k1, time.Hour)
	files := &certFiles{cert: cert, key: key}
	get := func() int64 {
		t.Helper()
		got, err := files.get()
		if err != nil {
			t.Fatal(err)
		}
		return serial(t, got)
	}
	get()
	put(cert, c2, time.Minute)
	if got := get(); got != 1 {
		t.Fatalf("half a renewal served certificate %d", got)
	}
	put(key, k2, time.Second)
	if got := get(); got != 2 {
		t.Errorf("the finished renewal served certificate %d", got)
	}
}

func TestASolvedAddressProblemGoesAway(t *testing.T) {
	var calls []url.Values
	duckServer(t, "OK", &calls)
	was, wasCheck := duckFirstRetry, duckIPCheck
	duckFirstRetry, duckIPCheck = 10*time.Millisecond, time.Hour
	var ip atomic.Value
	ip.Store("")
	s := duckSource(t, func() string { return ip.Load().(string) })
	t.Cleanup(func() { duckFirstRetry, duckIPCheck = was, wasCheck })
	if err := s.UseDuckDNS("myyoru", "tok"); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "an error to show", func() bool { return s.Status().State == StateError })
	ip.Store("192.168.1.20")
	waitFor(t, "the address to be set", func() bool { return s.Status().IP != "" })
	waitFor(t, "the solved problem to go", func() bool {
		st := s.Status()
		return st.State == StateWorking && st.Problem == ""
	})

	s.mu.RLock()
	d := s.duck
	s.mu.RUnlock()
	d.certFailed(errors.New("HTTP 429"), false)
	if st := s.Status(); st.State != StateError || !strings.Contains(st.Problem, "certificate service") {
		t.Errorf("a refused certificate shows as %+v", st)
	}
	s.StopDuckDNS()
}

func TestARefusedUpdateWaitsLongerEachTime(t *testing.T) {
	var updates atomic.Int32
	var refuse atomic.Bool
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		updates.Add(1)
		if refuse.Load() {
			io.WriteString(w, "KO")
			return
		}
		io.WriteString(w, "OK")
	}))
	defer srv.Close()
	oldURL, oldRetry, oldCheck := DuckUpdateURL, duckFirstRetry, duckIPCheck
	DuckUpdateURL, duckFirstRetry, duckIPCheck = srv.URL, 100*time.Millisecond, 10*time.Millisecond
	var ip atomic.Value
	ip.Store("192.168.1.20")
	s := duckSource(t, func() string { return ip.Load().(string) })
	t.Cleanup(func() { DuckUpdateURL, duckFirstRetry, duckIPCheck = oldURL, oldRetry, oldCheck })
	if err := s.UseDuckDNS("myyoru", "tok"); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the first address", func() bool { return updates.Load() == 1 })
	refuse.Store(true)
	ip.Store("192.168.1.30")
	waitFor(t, "a refusal", func() bool { return updates.Load() > 1 })
	time.Sleep(600 * time.Millisecond)
	if n := updates.Load(); n > 6 {
		t.Errorf("%d updates sent while duckdns.org refuses", n)
	}
	s.StopDuckDNS()
}

func TestCheckAgainTakesTheNameBackFromAnotherPC(t *testing.T) {
	var calls []url.Values
	duckServer(t, "OK", &calls)
	was := lookupHost
	lookupHost = func(context.Context, string) ([]string, error) {
		if len(calls) > 1 {
			return []string{"192.168.1.10"}, nil
		}
		return []string{"192.168.1.99"}, nil
	}
	t.Cleanup(func() { lookupHost = was })
	s := New(t.TempDir(), func() string { return "192.168.1.10" }, slog.New(slog.NewTextHandler(io.Discard, nil)))
	d := &duck{domain: "myyoru.duckdns.org", token: "tok"}
	if err := s.pointDuck(t.Context(), d); err != nil {
		t.Fatal(err)
	}
	s.checkHome(t.Context(), d)
	if d.home != "no" {
		t.Fatalf("home %q while the name points elsewhere", d.home)
	}
	s.askAgain(t.Context(), d)
	if len(calls) != 2 || d.home != "yes" {
		t.Errorf("%d updates, home %q", len(calls), d.home)
	}

	lookupHost = func(context.Context, string) ([]string, error) { return nil, &net.DNSError{IsNotFound: true} }
	s.askAgain(t.Context(), d)
	if len(calls) != 2 {
		t.Error("a router that hides the name sent another update")
	}
}
