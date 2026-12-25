package certs

import (
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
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
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/caddyserver/certmagic"
)

func selfSigned(t *testing.T, serial int64, names []string, ips ...string) (certPEM, keyPEM []byte) {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	tmpl := &x509.Certificate{SerialNumber: big.NewInt(serial), Subject: pkix.Name{CommonName: names[0]}, DNSNames: names,
		NotBefore: time.Now().Add(-time.Hour), NotAfter: time.Now().Add(time.Hour)}
	for _, ip := range ips {
		tmpl.IPAddresses = append(tmpl.IPAddresses, net.ParseIP(ip))
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &key.PublicKey, key)
	if err != nil {
		t.Fatal(err)
	}
	keyDER, _ := x509.MarshalECPrivateKey(key)
	return pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der}),
		pem.EncodeToMemory(&pem.Block{Type: "EC PRIVATE KEY", Bytes: keyDER})
}

func duckSource(t *testing.T, lanIP func() string) *Source {
	t.Helper()
	was := manageCert
	manageCert = func(context.Context, *certmagic.Config, string) error { return nil }
	s := New(t.TempDir(), lanIP, slog.New(slog.NewTextHandler(io.Discard, nil)))
	t.Cleanup(func() { s.StopDuckDNS(); manageCert = was })
	return s
}

func waitFor(t *testing.T, what string, ok func() bool) {
	t.Helper()
	for deadline := time.Now().Add(5 * time.Second); !ok(); time.Sleep(5 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("waited too long for " + what)
		}
	}
}

func serial(t *testing.T, cert *tls.Certificate) int64 {
	t.Helper()
	leaf, err := x509.ParseCertificate(cert.Certificate[0])
	if err != nil {
		t.Fatal(err)
	}
	return leaf.SerialNumber.Int64()
}

func TestTheAddressIsTriedAgainUntilItIsSet(t *testing.T) {
	var updates atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		updates.Add(1)
		io.WriteString(w, "OK")
	}))
	defer srv.Close()
	oldURL, oldRetry, oldCheck := DuckUpdateURL, duckFirstRetry, duckIPCheck
	DuckUpdateURL, duckFirstRetry, duckIPCheck = srv.URL, 10*time.Millisecond, 20*time.Millisecond
	var ip atomic.Value
	ip.Store("")
	s := duckSource(t, func() string { return ip.Load().(string) })
	t.Cleanup(func() { DuckUpdateURL, duckFirstRetry, duckIPCheck = oldURL, oldRetry, oldCheck })
	if err := s.UseDuckDNS("myyoru", "tok"); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "an error to show", func() bool { return s.Status().State == StateError })
	ip.Store("192.168.1.20")
	waitFor(t, "the address to be set", func() bool { return updates.Load() == 1 })
	ip.Store("192.168.1.30")
	waitFor(t, "a changed address to be set", func() bool { return updates.Load() == 2 })
	time.Sleep(100 * time.Millisecond)
	if n := updates.Load(); n != 2 {
		t.Errorf("%d updates for two addresses", n)
	}
	s.StopDuckDNS()
}

func TestOneMissingAddressAtTheStartIsNotAnError(t *testing.T) {
	oldRetry := duckFirstRetry
	duckFirstRetry = time.Hour
	s := duckSource(t, func() string { return "" })
	t.Cleanup(func() { duckFirstRetry = oldRetry })
	if err := s.UseDuckDNS("myyoru", "tok"); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the first try", func() bool { return s.Status().Problem != "" })
	if st := s.Status(); st.State != StateWorking {
		t.Errorf("%+v while the first certificate is still being fetched", st)
	}
	s.StopDuckDNS()
}

func TestAFailedRenewalLeavesAWorkingCertificateReady(t *testing.T) {
	s := duckSource(t, func() string { return "" })
	if err := s.UseDuckDNS("myyoru", "tok"); err != nil {
		t.Fatal(err)
	}
	s.mu.RLock()
	d := s.duck
	s.mu.RUnlock()
	fail := func(renewal bool) {
		d.config.OnEvent(t.Context(), "cert_failed", map[string]any{"renewal": renewal, "error": errors.New("rate limited")})
	}
	fail(true)
	if st := s.Status(); st.State != StateError || st.Problem == "" {
		t.Fatalf("with no certificate at all: %+v", st)
	}
	certPEM, keyPEM := selfSigned(t, 7, []string{"myyoru.duckdns.org"})
	pair, err := tls.X509KeyPair(certPEM, keyPEM)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := d.config.CacheUnmanagedTLSCertificate(t.Context(), pair, nil); err != nil {
		t.Fatal(err)
	}
	d.config.OnEvent(t.Context(), "cert_obtained", nil)
	fail(true)
	d.mu.Lock()
	state := d.state
	d.mu.Unlock()
	if state != StateReady || s.Status().State != StateReady {
		t.Fatalf("a failed renewal set %q, shown as %+v", state, s.Status())
	}
	if st := s.Status(); !strings.Contains(st.Problem, "renewed") || st.Expires == 0 {
		t.Errorf("a failed renewal is not mentioned: %+v", st)
	}
	d.config.OnEvent(t.Context(), "cert_obtained", nil)
	if st := s.Status(); strings.Contains(st.Problem, "renewed") {
		t.Errorf("a renewed certificate still shows %q", st.Problem)
	}
}

func TestTheNameDecidesWhichCertificateAnswers(t *testing.T) {
	dir := t.TempDir()
	s := duckSource(t, func() string { return "" })
	certPEM, keyPEM := selfSigned(t, 1, []string{"own.example", "*.own.example", "localhost", "app.localhost", "10.0.0.1"}, "127.0.0.1", "8.8.8.8")
	cert, key := filepath.Join(dir, "c.pem"), filepath.Join(dir, "k.pem")
	os.WriteFile(cert, certPEM, 0o600)
	os.WriteFile(key, keyPEM, 0o600)
	if err := s.UseFiles(cert, key); err != nil {
		t.Fatal(err)
	}
	if got := s.Names(); !slices.Equal(got, []string{"own.example"}) {
		t.Errorf("names %v, want only the one a phone can open", got)
	}
	if err := s.UseDuckDNS("myyoru", "tok"); err != nil {
		t.Fatal(err)
	}
	ask := func(name string) int64 {
		here, there := net.Pipe()
		defer here.Close()
		defer there.Close()
		go tls.Server(there, s.TLSConfig()).Handshake()
		client := tls.Client(here, &tls.Config{ServerName: name, InsecureSkipVerify: true})
		if err := client.Handshake(); err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		return client.ConnectionState().PeerCertificates[0].SerialNumber.Int64()
	}
	if got := ask("myyoru.duckdns.org"); got != 1 {
		t.Errorf("with no DuckDNS certificate yet the name got %d, want the owner's own", got)
	}
	duckPEM, duckKey := selfSigned(t, 2, []string{"myyoru.duckdns.org"})
	pair, _ := tls.X509KeyPair(duckPEM, duckKey)
	if _, err := s.duck.config.CacheUnmanagedTLSCertificate(t.Context(), pair, nil); err != nil {
		t.Fatal(err)
	}
	if got := ask("MyYoru.duckdns.org"); got != 2 {
		t.Errorf("the DuckDNS name got certificate %d", got)
	}
	if got := ask("own.example"); got != 1 {
		t.Errorf("the owner's name got certificate %d", got)
	}
}

func TestAHalfWrittenRenewalKeepsTheOldCertificate(t *testing.T) {
	dir := t.TempDir()
	cert, key := filepath.Join(dir, "c.pem"), filepath.Join(dir, "k.pem")
	at := time.Now().Add(-time.Hour)
	write := func(certPEM, keyPEM []byte) {
		os.WriteFile(cert, certPEM, 0o600)
		os.WriteFile(key, keyPEM, 0o600)
		at = at.Add(time.Minute)
		os.Chtimes(cert, at, at)
	}
	files := &certFiles{cert: cert, key: key}
	if _, err := files.get(); err == nil {
		t.Fatal("a certificate came from no files")
	}
	write([]byte("junk"), nil)
	if _, err := files.get(); err == nil {
		t.Fatal("a certificate came from junk")
	}
	c1, k1 := selfSigned(t, 1, []string{"own.example"})
	write(c1, k1)
	get := func() int64 {
		t.Helper()
		got, err := files.get()
		if err != nil {
			t.Fatal(err)
		}
		return serial(t, got)
	}
	if got := get(); got != 1 {
		t.Fatalf("certificate %d", got)
	}
	c2, k2 := selfSigned(t, 2, []string{"own.example"})
	write(c2, k1)
	for range 2 {
		if got := get(); got != 1 {
			t.Fatalf("a half-written renewal served certificate %d", got)
		}
	}
	write(c2, k2)
	if got := get(); got != 2 {
		t.Fatalf("the finished renewal served certificate %d", got)
	}
	os.Remove(cert)
	if got := get(); got != 2 {
		t.Fatalf("with the file gone, certificate %d", got)
	}
}
