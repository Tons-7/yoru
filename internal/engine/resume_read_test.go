package engine

import (
	"io"
	"net/http"
	"testing"
)

func TestAReadThatBrokeOffGoesOnInTheSameFile(t *testing.T) {
	f := newFixture(t)
	en := f.add(t, 0)
	target := f.client.StreamURL(en.id, 0)
	read := func(headers map[string]string) (*http.Response, []byte) {
		t.Helper()
		req, _ := http.NewRequestWithContext(ctx(t), http.MethodGet, target, nil)
		for k, v := range headers {
			req.Header.Set(k, v)
		}
		res, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()
		body, err := io.ReadAll(res.Body)
		if err != nil {
			t.Fatal(err)
		}
		return res, body
	}
	whole, all := read(nil)
	mark := whole.Header.Get("ETag")
	if whole.StatusCode != http.StatusOK || mark == "" {
		t.Fatalf("the file answered %d with version mark %q", whole.StatusCode, mark)
	}
	rest, tail := read(map[string]string{"Range": "bytes=10-", "If-Range": mark})
	if rest.StatusCode != http.StatusPartialContent || string(tail) != string(all[10:]) {
		t.Errorf("the rest of the same file: %d, %d of %d bytes", rest.StatusCode, len(tail), len(all)-10)
	}
	if other, _ := read(map[string]string{"Range": "bytes=10-", "If-Range": `"another"`}); other.StatusCode != http.StatusOK {
		t.Errorf("the rest of another file: %d, want the whole file", other.StatusCode)
	}
}
