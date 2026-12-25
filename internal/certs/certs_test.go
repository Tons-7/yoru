package certs

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
)

func TestDuckDomainAcceptsWhatPeopleType(t *testing.T) {
	for typed, want := range map[string]string{
		"myyoru":                          "myyoru.duckdns.org",
		" MyYoru.duckdns.org ":            "myyoru.duckdns.org",
		"https://myyoru.duckdns.org:4321": "myyoru.duckdns.org",
		"http://my-yoru.duckdns.org/":     "my-yoru.duckdns.org",
	} {
		got, err := DuckDomain(typed)
		if err != nil || got != want {
			t.Errorf("%q = %q, %v; want %q", typed, got, err, want)
		}
	}
	for _, typed := range []string{"", "my yoru", "a.b", "-yoru", "yoru.example.com"} {
		if got, err := DuckDomain(typed); err == nil {
			t.Errorf("%q accepted as %q", typed, got)
		}
	}
}

func duckServer(t *testing.T, answer string, calls *[]url.Values) {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		*calls = append(*calls, r.URL.Query())
		io.WriteString(w, answer)
	}))
	old := DuckUpdateURL
	DuckUpdateURL = srv.URL
	t.Cleanup(func() { DuckUpdateURL = old; srv.Close() })
}

func TestPointDuckSendsTheLANAddressOncePerChange(t *testing.T) {
	var calls []url.Values
	duckServer(t, "OK", &calls)
	ip := "192.168.1.20"
	s := New(t.TempDir(), func() string { return ip }, slog.New(slog.DiscardHandler))
	d := &duck{domain: "myyoru.duckdns.org", token: "tok"}

	for range 2 {
		if err := s.pointDuck(context.Background(), d); err != nil {
			t.Fatal(err)
		}
	}
	if len(calls) != 1 {
		t.Fatalf("%d updates for an unchanged address, want 1", len(calls))
	}
	if q := calls[0]; q.Get("domains") != "myyoru" || q.Get("token") != "tok" || q.Get("ip") != ip {
		t.Fatalf("sent %v", q)
	}

	ip = "192.168.1.77"
	if err := s.pointDuck(context.Background(), d); err != nil {
		t.Fatal(err)
	}
	if len(calls) != 2 || calls[1].Get("ip") != ip {
		t.Fatalf("a new address was not sent: %v", calls)
	}
}

func TestPointDuckReportsARefusal(t *testing.T) {
	var calls []url.Values
	duckServer(t, "KO", &calls)
	s := New(t.TempDir(), func() string { return "192.168.1.20" }, slog.New(slog.DiscardHandler))
	d := &duck{domain: "myyoru.duckdns.org", token: "wrong"}
	if err := s.pointDuck(context.Background(), d); err == nil {
		t.Fatal("a refused token was accepted")
	}
	if d.ip != "" {
		t.Error("the address was remembered despite the refusal")
	}
}

func TestOnlyARefusalBlamesTheNameOrToken(t *testing.T) {
	for answer, want := range map[string]string{
		"KO": duckRefused, "<html><h1>503 Service Unavailable</h1>": duckOdd, "": duckOdd,
	} {
		var calls []url.Values
		duckServer(t, answer, &calls)
		s := New(t.TempDir(), func() string { return "192.168.1.20" }, slog.New(slog.DiscardHandler))
		d := &duck{domain: "myyoru.duckdns.org", token: "tok"}
		if err := s.pointDuck(context.Background(), d); err == nil || err.Error() != want || d.addrProblem != want {
			t.Errorf("%q: %v, want %q", answer, err, want)
		}
	}
}

func TestACertificateProblemIsInPlainWords(t *testing.T) {
	refused := errors.New("DuckDNS request failed, expected (OK) but got (KO), url: [https://www.duckdns.org/update?domains=x&token=s3cret], body: KO")
	for _, c := range []struct {
		err  error
		want string
	}{
		{refused, duckRefused},
		{errors.New("DuckDNS request failed, expected (OK) but got (<html>)"), duckOdd},
		{errors.New("HTTP 429 urn:ietf:params:acme:error:rateLimited"), "the certificate service didn't give one"},
	} {
		if got := certProblem(c.err); got != c.want {
			t.Errorf("%v shown as %q, want %q", c.err, got, c.want)
		}
	}
}

func TestProblemsNeverCarryTheToken(t *testing.T) {
	err := &url.Error{Op: "Get", URL: "https://www.duckdns.org/update?token=s3cret", Err: errors.New("dial failed for s3cret\nsecond line")}
	got := plainProblem(err, "s3cret")
	if strings.Contains(got, "s3cret") || strings.Contains(got, "\n") {
		t.Fatalf("problem = %q", got)
	}
}

func TestStatusIsOffUntilSetUp(t *testing.T) {
	s := New(t.TempDir(), func() string { return "" }, slog.New(slog.DiscardHandler))
	if st := s.Status(); st.State != StateOff {
		t.Fatalf("state = %q", st.State)
	}
	if err := s.UseDuckDNS("myyoru", ""); err == nil {
		t.Fatal("accepted without a token")
	}
	if names := s.Names(); len(names) != 0 {
		t.Fatalf("names = %v", names)
	}
}
