package jimaku

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestAFailureIsSaidInPlainWords(t *testing.T) {
	broken := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusBadGateway)
	}))
	defer broken.Close()
	gone := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {}))
	gone.Close()
	for _, base := range []string{broken.URL, gone.URL} {
		_, err := NewAt(base, http.DefaultClient).Files(t.Context(), "k3y", 1, 1)
		if err == nil || err.Error() != "Couldn't reach Jimaku. Try again in a minute." {
			t.Errorf("%v", err)
		}
		if cause := Cause(err); cause == nil || cause.Error() == err.Error() {
			t.Errorf("the log would not say why: %v", cause)
		}
	}
	if !strings.Contains(ErrKey.Error(), "Language and display") {
		t.Errorf("the settings tab is called something else: %v", ErrKey)
	}
}
