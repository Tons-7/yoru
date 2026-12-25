package indexer

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/url"
	"slices"
	"strings"
	"sync"
	"time"
)

type Torrent struct {
	Title        string    `json:"title"`
	InfoHash     string    `json:"infoHash"`
	Size         int64     `json:"size"`
	Seeders      int       `json:"seeders"`
	Leechers     int       `json:"leechers"`
	SeedersKnown bool      `json:"seedersKnown"`
	Downloads    int       `json:"downloads"`
	Category     string    `json:"category"`
	Trusted      bool      `json:"trusted"`
	Remake       bool      `json:"remake"`
	Published    time.Time `json:"published"`
	Link         string    `json:"link"`
	Indexer      string    `json:"indexer"`
	Trackers     []string  `json:"trackers,omitempty"`
}

type Query struct {
	Text     string
	Category string
	Filter   Filter
	Uploader string
	Limit    int
}

type Filter int

const (
	FilterNone     Filter = 0
	FilterNoRemake Filter = 1
	FilterTrusted  Filter = 2
)

const (
	CategoryAnime          = "1_0"
	CategoryEnglishSubbed  = "1_2"
	CategoryNonEnglishSubs = "1_3"
	CategoryRaw            = "1_4"
)

type Source interface {
	Name() string
	Search(ctx context.Context, q Query) ([]Torrent, error)
}

var trackers = []string{
	"udp://open.stealth.si:80/announce",
	"udp://tracker.opentrackr.org:1337/announce",
	"udp://exodus.desync.com:6969/announce",
	"udp://tracker.torrent.eu.org:451/announce",
}

const nyaaTracker = "http://nyaa.tracker.wf:7777/announce"

func (t Torrent) Magnet() string {
	if t.InfoHash == "" {
		return ""
	}
	var b strings.Builder
	fmt.Fprintf(&b, "magnet:?xt=urn:btih:%s", t.InfoHash)
	if t.Title != "" {
		fmt.Fprintf(&b, "&dn=%s", url.QueryEscape(t.Title))
	}
	seen := map[string]bool{}
	for _, tr := range slices.Concat(t.announce(), trackers) {
		if tr == "" || seen[tr] {
			continue
		}
		seen[tr] = true
		fmt.Fprintf(&b, "&tr=%s", url.QueryEscape(tr))
	}
	return b.String()
}

func (t Torrent) announce() []string {
	if t.Indexer == "nyaa" {
		return append([]string{nyaaTracker}, t.Trackers...)
	}
	return t.Trackers
}

const maxOwnTrackers = 40

func trackersOf(magnet string) []string {
	_, query, ok := strings.Cut(magnet, "?")
	if !ok {
		return nil
	}
	values, _ := url.ParseQuery(query)
	own := values["tr"]
	return own[:min(len(own), maxOwnTrackers)]
}

const connectTimeout = 10 * time.Second

func newHTTPClient(connect time.Duration) *http.Client {
	client := &http.Client{Timeout: 30 * time.Second}
	if base, ok := http.DefaultTransport.(*http.Transport); ok {
		transport := base.Clone()
		transport.DialContext = (&net.Dialer{Timeout: connect, KeepAlive: 30 * time.Second}).DialContext
		transport.TLSHandshakeTimeout = connect
		client.Transport = transport
	}
	return client
}

type failuresKey struct{}

type Failures struct {
	mu   sync.Mutex
	errs []error
}

func CollectFailures(ctx context.Context) (context.Context, *Failures) {
	f := &Failures{}
	return context.WithValue(ctx, failuresKey{}, f), f
}

func (f *Failures) Errors() []error {
	f.mu.Lock()
	defer f.mu.Unlock()
	return slices.Clone(f.errs)
}

func (f *Failures) note(errs []error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.errs = append(f.errs, errs...)
}

type hurryKey struct{}

func Hurried(ctx context.Context) context.Context {
	return context.WithValue(ctx, hurryKey{}, true)
}

type slowSite struct{}

func (slowSite) Error() string { return "no answer yet" }
func (slowSite) Timeout() bool { return true }

var errSlowSite = slowSite{}

func patienceLeft(waiting map[int]Source) (time.Duration, bool) {
	var left time.Duration
	for _, src := range waiting {
		site, ok := src.(interface{ patience() time.Duration })
		if !ok {
			return 0, false
		}
		left = max(left, site.patience())
	}
	return left, true
}

type Multi struct {
	Sources []Source
}

func (m Multi) Name() string { return "multi" }

func (m Multi) Search(ctx context.Context, q Query) ([]Torrent, error) {
	type result struct {
		torrents []Torrent
		err      error
	}
	type answer struct {
		site int
		result
	}
	answers := make(chan answer, len(m.Sources))
	waiting := map[int]Source{}
	for i, src := range m.Sources {
		waiting[i] = src
		go func() {
			t, err := src.Search(ctx, q)
			if err != nil {
				err = fmt.Errorf("%s: %w", src.Name(), err)
			}
			answers <- answer{i, result{torrents: t, err: err}}
		}()
	}

	results := make([]result, len(m.Sources))
	hurried := ctx.Value(hurryKey{}) != nil
	answered := false
	for len(waiting) > 0 {
		var enough <-chan time.Time
		if left, known := patienceLeft(waiting); hurried && answered && known {
			if left <= 0 {
				for i, src := range waiting {
					results[i].err = fmt.Errorf("%s: %w", src.Name(), errSlowSite)
				}
				break
			}
			enough = time.After(left)
		}
		select {
		case a := <-answers:
			results[a.site] = a.result
			delete(waiting, a.site)
			answered = answered || a.err == nil
		case <-enough:
		}
	}

	seen := make(map[string]int)
	var out []Torrent
	var errs []error

	for _, r := range results {
		if r.err != nil {
			errs = append(errs, r.err)
			continue
		}
		for _, t := range r.torrents {
			key := strings.ToLower(t.InfoHash)
			if i, dup := seen[key]; dup {
				if t.SeedersKnown && (!out[i].SeedersKnown || t.Seeders > out[i].Seeders) {
					out[i].Seeders = t.Seeders
					out[i].Leechers = t.Leechers
					out[i].SeedersKnown = true
				}
				out[i].Trusted = out[i].Trusted || t.Trusted
				out[i].Remake = out[i].Remake || t.Remake
				for _, tr := range t.announce() {
					if !slices.Contains(out[i].Trackers, tr) {
						out[i].Trackers = append(slices.Clip(out[i].Trackers), tr)
					}
				}
				if out[i].Category == "" {
					out[i].Category = t.Category
				}
				continue
			}
			seen[key] = len(out)
			out = append(out, t)
		}
	}

	if len(errs) == len(results) && len(errs) > 0 {
		return nil, errors.Join(errs...)
	}
	if f, ok := ctx.Value(failuresKey{}).(*Failures); ok {
		f.note(errs)
	}
	return out, nil
}
