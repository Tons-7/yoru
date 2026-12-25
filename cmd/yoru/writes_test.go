package main

import (
	"context"
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestAChangeIsFinishedAfterTheDeviceLeaves(t *testing.T) {
	for _, c := range []struct {
		method, path string
		finishes     bool
	}{
		{"POST", "/api/watched", true},
		{"PUT", "/api/sites", true},
		{"DELETE", "/api/status/1", true},
		{"GET", "/api/library", false},
		{"HEAD", "/api/library", false},
		{"POST", "/api/play", false},
		{"POST", "/api/stream/open", false},
		{"POST", "/api/setup/pick", false},
	} {
		left, leave := context.WithCancel(t.Context())
		leave()
		var stopped error
		h := writesFinish(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) { stopped = r.Context().Err() }))
		h.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest(c.method, c.path, nil).WithContext(left))
		if (stopped == nil) != c.finishes {
			t.Errorf("%s %s after the page left: %v, want finished %v", c.method, c.path, stopped, c.finishes)
		}
	}
}
