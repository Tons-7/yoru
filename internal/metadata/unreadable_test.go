package metadata

import (
	"errors"
	"io"
	"net/http"
	"testing"
	"time"
)

func TestAChangedAnswerIsNotAMissingRecord(t *testing.T) {
	odd := func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"data":{"mal_id":"86","name":"Fukuyama, Jun"}}`)
	}
	if _, err := testClient(t, "tenrai-person", odd).PersonPage(t.Context(), 86); err == nil || errors.Is(err, ErrNoPerson) {
		t.Errorf("person: %v", err)
	}
	if _, err := testClient(t, "tenrai-character", odd).CharacterDetail(t.Context(), 86); err == nil || errors.Is(err, ErrNoPerson) {
		t.Errorf("character: %v", err)
	}
	if _, err := testClient(t, "tenrai-full", odd).Extra(t.Context(), 86); err == nil {
		t.Error("a show whose answer can't be read has no songs and staff")
	}
	gone := func(w http.ResponseWriter, r *http.Request) { http.NotFound(w, r) }
	if _, err := testClient(t, "tenrai-person", gone).PersonPage(t.Context(), 86); !errors.Is(err, ErrNoPerson) {
		t.Errorf("a missing person: %v", err)
	}
}

func TestAMidnightBroadcastKeepsItsTime(t *testing.T) {
	at := time.Date(2023, 3, 26, 0, 0, 0, 0, time.UTC)
	if got := (anizipEpisode{AirDateUTC: "2023-03-26T00:00:00Z", AirDate: "2023-03-26"}).airTime(); got != at.Unix() {
		t.Errorf("09:00 in Japan became %s", time.Unix(got, 0).UTC())
	}
	if got := (anizipEpisode{AirDate: "2023-03-26"}).airTime(); got != at.Add(dateOnlyHour*time.Hour).Unix() {
		t.Errorf("a bare date became %s", time.Unix(got, 0).UTC())
	}
}
