package corpus

import (
	"net/http"
	"time"
)

type made struct {
	mark string
	at   time.Time
}

func (f *Fetcher) note(source string, h http.Header) {
	at, _ := http.ParseTime(h.Get("Last-Modified"))
	f.made.Store(source, made{h.Get("ETag"), at})
}

func (f *Fetcher) Made(source string) (mark string, at time.Time) {
	m, _ := f.made.Load(source)
	last, _ := m.(made)
	return last.mark, last.at
}
