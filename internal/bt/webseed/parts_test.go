package webseed

import (
	"bytes"
	"context"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"net/url"
	"strings"
	"testing"

	qt "github.com/go-quicktest/qt"

	"yoru/internal/bt/segments"
)

func TestPartResults(t *testing.T) {
	c := &Client{Logger: slog.New(slog.DiscardHandler)}
	file := strings.Repeat("abcdefghij", 10)
	ask := func(ctx context.Context, status int, body string, start, length int64) (string, error) {
		part := requestPart{
			req:        &http.Request{URL: &url.URL{Path: "/f"}, Header: http.Header{}},
			fileRange:  segments.Extent{Start: start, Length: length},
			fileLength: int64(len(file)),
		}
		var out bytes.Buffer
		err := c.recvPartResult(ctx, &out, part, &http.Response{
			StatusCode: status, Status: http.StatusText(status),
			ContentLength: int64(len(body)), Body: io.NopCloser(strings.NewReader(body)),
		})
		return out.String(), err
	}
	ctx := t.Context()

	got, err := ask(ctx, http.StatusPartialContent, "cdefg", 2, 5)
	qt.Check(t, qt.IsNil(err))
	qt.Check(t, qt.Equals(got, "cdefg"))

	_, err = ask(ctx, http.StatusPartialContent, "cd", 2, 5)
	qt.Check(t, qt.IsNotNil(err), qt.Commentf("a part that is too short"))

	got, err = ask(ctx, http.StatusOK, file, 12, 5)
	qt.Check(t, qt.IsNil(err))
	qt.Check(t, qt.Equals(got, "cdefg"), qt.Commentf("a server that ignores Range and sends the whole file"))

	_, err = ask(ctx, http.StatusOK, file[:14], 12, 5)
	qt.Check(t, qt.IsNotNil(err), qt.Commentf("a whole file that ends inside the part"))

	_, err = ask(ctx, http.StatusOK, file, MaxDiscardBytes+1, 5)
	qt.Check(t, qt.ErrorIs(err, error(ErrStatusOkForRangeRequest{})))

	_, err = ask(ctx, http.StatusServiceUnavailable, "", 0, 5)
	qt.Check(t, qt.ErrorIs(err, ErrTooFast))

	_, err = ask(ctx, http.StatusNotFound, "", 0, 5)
	qt.Check(t, qt.ErrorAs(err, new(ErrBadResponse)))

	gone, cancel := context.WithCancelCause(ctx)
	why := errors.New("deprioritized")
	cancel(why)
	_, err = ask(gone, http.StatusPartialContent, "cdefg", 2, 5)
	qt.Check(t, qt.ErrorIs(err, why))
}
