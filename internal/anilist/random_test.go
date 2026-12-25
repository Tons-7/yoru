package anilist

import (
	"context"
	"io"
	"net/http"
	"testing"
	"time"
)

func TestRandomRetriesInsideTheLearnedTotal(t *testing.T) {
	var pages []float64
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Variables map[string]any `json:"variables"`
		}
		decode(t, r, &req)
		page := req.Variables["page"].(float64)
		pages = append(pages, page)
		if page > 2 {
			io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":2},"media":[]}}}`)
			return
		}
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":2},"media":[{"id":7}]}}}`)
	})

	for i := range 20 {
		c.totals.set("|Rare|0", 400, false)
		m, err := c.Random(context.Background(), "", []string{"Rare"}, 0)
		if err != nil {
			t.Fatalf("attempt %d: %v (pages %v)", i, err, pages)
		}
		if m.ID != 7 {
			t.Fatalf("media = %+v", m)
		}
	}
	if last := pages[len(pages)-1]; last > 2 {
		t.Fatalf("final page %v outside the learned total", last)
	}
}

func TestRandomFindsANarrowFilterBehindAPlaceholderTotal(t *testing.T) {
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Variables map[string]any `json:"variables"`
		}
		decode(t, r, &req)
		if req.Variables["page"].(float64) > 150 {
			io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":5000},"media":[]}}}`)
			return
		}
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":5000},"media":[{"id":7}]}}}`)
	})
	misses := 0
	for range 20 {
		if _, err := c.Random(context.Background(), "", []string{"Sports"}, 0); err != nil {
			misses++
		}
	}
	if misses > 2 {
		t.Errorf("%d of 20 draws found nothing although 150 shows match", misses)
	}
}

func TestRandomWidensStepByStepAfterAHit(t *testing.T) {
	var pages []float64
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Variables map[string]any `json:"variables"`
		}
		decode(t, r, &req)
		pages = append(pages, req.Variables["page"].(float64))
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":5000},"media":[{"id":7}]}}}`)
	})
	for i := range 20 {
		clear(c.totals.by)
		pages = nil
		for range 5 {
			if _, err := c.Random(context.Background(), "", []string{"Sports"}, 0); err != nil {
				t.Fatal(err)
			}
		}
		for press, widest := range []float64{500, 1000, 2000, 4000, 5000} {
			if pages[press] > widest {
				t.Fatalf("round %d, press %d drew place %v, want at most %v", i, press+1, pages[press], widest)
			}
		}
		if n, _ := c.totals.get("|Sports|0"); n != 5000 {
			t.Fatalf("the range stops at %d of 5000", n)
		}
	}
}

func TestRandomStopsAtAnEmptyTotal(t *testing.T) {
	requests := 0
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		requests++
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":0},"media":[]}}}`)
	})

	for range 3 {
		if _, err := c.Random(context.Background(), "MOVIE", []string{"Mecha"}, 2026); err != ErrNoMatch {
			t.Fatalf("err = %v, want ErrNoMatch", err)
		}
	}
	if requests != 1 {
		t.Fatalf("%d requests for a filter the first answer already emptied", requests)
	}

	c.totals.by["MOVIE|Mecha|2026"] = total{n: 0, at: time.Now().Add(-noMatchFor - time.Second)}
	c.Random(context.Background(), "MOVIE", []string{"Mecha"}, 2026)
	if requests != 2 {
		t.Fatalf("%d requests; an old empty answer should be checked again", requests)
	}
}
