package anilist

import (
	"io"
	"net/http"
	"testing"
	"time"
)

func TestRandomAlwaysFindsTheOnlyMatch(t *testing.T) {
	for range 60 {
		c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
			var req struct {
				Variables map[string]any `json:"variables"`
			}
			decode(t, r, &req)
			if req.Variables["page"].(float64) > 1 {
				io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":5000},"media":[]}}}`)
				return
			}
			io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":5000},"media":[{"id":7}]}}}`)
		})
		if m, err := c.Random(t.Context(), "", []string{"Sports"}, 1998); err != nil || m.ID != 7 {
			t.Fatalf("show %d, %v, want the one that matches", m.ID, err)
		}
	}
}

func TestRecheckGivesUpInTime(t *testing.T) {
	was := recheckWait
	recheckWait = 200 * time.Millisecond
	t.Cleanup(func() { recheckWait = was })
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-r.Context().Done():
		case <-time.After(3 * time.Second):
		}
	})
	start := time.Now()
	if err := c.Recheck(t.Context()); err == nil {
		t.Fatal("no answer read as live")
	}
	if took := time.Since(start); took > 2*time.Second {
		t.Errorf("gave up after %v", took)
	}
}
