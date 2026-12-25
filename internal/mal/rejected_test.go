package mal

import (
	"io"
	"net/http"
	"net/url"
	"strings"
	"testing"
	"time"
)

func TestAShortFailureWhileRenewingIsNotARefusedLogin(t *testing.T) {
	for _, c := range []struct {
		status  int
		body    string
		refused bool
	}{
		{http.StatusBadGateway, "busy", false},
		{http.StatusTooManyRequests, "slow down", false},
		{http.StatusBadRequest, `{"error":"invalid_grant"}`, true},
		{http.StatusForbidden, "no", true},
	} {
		cl, _ := newClient(t, func(w http.ResponseWriter, r *http.Request) {
			if strings.HasSuffix(r.URL.Path, "/token") {
				w.WriteHeader(c.status)
				io.WriteString(w, c.body)
				return
			}
			w.WriteHeader(http.StatusUnauthorized)
		})
		cl.SetToken(Token{Access: "acc", Refresh: "ref", Expires: time.Now().Add(24 * time.Hour)})
		if _, err := cl.Viewer(t.Context()); err == nil || Unauthorized(err) != c.refused {
			t.Errorf("renewing answered %d: %v, refused login %v, want %v", c.status, err, Unauthorized(err), c.refused)
		}
	}
	if !passing(&url.Error{Op: "Post", URL: "x", Err: io.EOF}) {
		t.Error("a broken connection counts as a refused login")
	}
}
