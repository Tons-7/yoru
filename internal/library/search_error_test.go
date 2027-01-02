package library

import (
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestSearchFailureReadsAsOneLinePerSite(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	addr := ln.Addr().String()
	ln.Close()
	client := http.Client{Timeout: 5 * time.Second}
	refused := func(q string) error {
		_, err := client.Get("http://" + addr + "/?q=" + q)
		return fmt.Errorf("nyaa: %w", err)
	}

	var batches []searchBatch
	for _, q := range []string{"Chainsaw+Man+4242", "CSM", "Chainsawman"} {
		batches = append(batches, searchBatch{err: errors.Join(refused(q), fmt.Errorf("tokyotosho: HTTP 503"))})
	}
	got := allFailed(batches)
	if got == nil {
		t.Fatal("no error")
	}
	if want := "couldn't search for releases: nyaa refused the connection; tokyotosho is having trouble right now"; got.Error() != want {
		t.Errorf("got  %q\nwant %q", got.Error(), want)
	}
	if strings.Contains(got.Error(), addr) {
		t.Error("the message carries raw URLs")
	}
	if _, ok := errors.AsType[*net.OpError](got); !ok {
		t.Error("the underlying network error is no longer reachable")
	}
}

func TestSecureConnectionFailuresSayWhy(t *testing.T) {
	secure := httptest.NewTLSServer(http.NotFoundHandler())
	defer secure.Close()
	secure.Config.ErrorLog = log.New(io.Discard, "", 0)
	closing, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer closing.Close()
	go func() {
		for {
			conn, err := closing.Accept()
			if err != nil {
				return
			}
			conn.Read(make([]byte, 4096))
			conn.Close()
		}
	}()

	late := secure.Client()
	late.Transport.(*http.Transport).TLSClientConfig.Time = func() time.Time { return time.Now().AddDate(200, 0, 0) }
	plain := &http.Client{Timeout: 5 * time.Second}
	for name, c := range map[string]struct {
		client *http.Client
		addr   string
		want   string
	}{
		"another certificate": {plain, secure.URL, "nyaa answered with a certificate that isn't its own; your network may be blocking it"},
		"wrong clock":         {late, secure.URL, "nyaa's certificate is not valid on today's date; check this computer's clock"},
		"cut off":             {plain, "https://" + closing.Addr().String(), "nyaa closed the connection"},
	} {
		_, err := c.client.Get(c.addr + "/?c=1_2&f=0&o=desc&q=Sousou+no+Frieren+05&s=seeders")
		if err == nil {
			t.Fatalf("%s: no error", name)
		}
		if got := SiteProblem(fmt.Errorf("nyaa: %w", err)); got != c.want {
			t.Errorf("%s:\ngot  %q\nwant %q", name, got, c.want)
		}
	}
}
