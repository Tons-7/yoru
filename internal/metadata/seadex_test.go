package metadata

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"slices"
	"strings"
	"testing"
)

func TestSeaDexKeepsNotesComparisonsAndFiles(t *testing.T) {
	c := New()
	c.SetURL("seadex", serve(t, func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"page":1,"perPage":500,"totalItems":1,"totalPages":1,"items":[{"alID":100532,
			"incomplete":true,"notes":"Mehul is CsS+Restyled\n","comparison":"https://slow.pics/c/0iBPQRr7, javascript:alert(1) ,https://www.diffchecker.com/9nrmWTwB/",
			"expand":{"trs":[{"infoHash":"7a6e38b4b036a71c101583eb4847f93ea92a5856","releaseGroup":"Mehul","tracker":"Nyaa",
			"isBest":true,"files":[{"name":"Amanchu.S02E01.1080p.Blu-ray-Mehul.mkv","length":939320882}]}]}}]}`)
	}))
	got, err := c.SeaDex(context.Background())
	if err != nil || len(got) != 1 {
		t.Fatalf("got %+v, %v", got, err)
	}
	r := got[0]
	if r.Notes != "Mehul is CsS+Restyled" || !r.Incomplete {
		t.Errorf("notes %q, incomplete %v", r.Notes, r.Incomplete)
	}
	if !slices.Equal(r.Comparison, []string{"https://slow.pics/c/0iBPQRr7", "https://www.diffchecker.com/9nrmWTwB/"}) {
		t.Errorf("comparison = %v, want the two web pages alone", r.Comparison)
	}
	if len(r.Files) != 1 || r.Files[0].Length != 939320882 {
		t.Errorf("files = %+v", r.Files)
	}
}

func TestSeaDexIsWholeOrNothing(t *testing.T) {
	const hash = "7a6e38b4b036a71c101583eb4847f93ea92a5856"
	total, asked := 30, 0
	c := testClient(t, "seadex", func(w http.ResponseWriter, r *http.Request) {
		asked++
		fmt.Fprintf(w, `{"page":%d,"totalPages":%d,"items":[{"alID":%d,"expand":{"trs":[{"infoHash":%q}]}},{"alID":0,"expand":{"trs":[{"infoHash":%q}]}}]}`,
			asked, total, asked, hash, hash)
	})
	if got, err := c.SeaDex(t.Context()); err != nil || len(got) != 30 || asked != 30 {
		t.Errorf("%d releases after %d pages, %v; want all 30", len(got), asked, err)
	}
	total, asked = seadexPages+1, 0
	if got, err := c.SeaDex(t.Context()); err == nil || got != nil || asked != seadexPages {
		t.Errorf("%d releases after %d pages, %v; want an error rather than a part", len(got), asked, err)
	}
	empty := testClient(t, "seadex", func(w http.ResponseWriter, _ *http.Request) { io.WriteString(w, `{"items":[]}`) })
	if _, err := empty.SeaDex(t.Context()); err == nil {
		t.Error("an empty database was taken as an answer")
	}
}

func TestWhichHashesAndTagsAreUsable(t *testing.T) {
	const hash = "7a6e38b4b036a71c101583eb4847f93ea92a5856"
	for raw, want := range map[string]string{
		hash: hash, " " + strings.ToUpper(hash) + "\n": hash, "<redacted>": "", "": "", hash[1:]: "", "g" + hash[1:]: "", hash + "0": "",
	} {
		if got := usableHash(raw); got != want {
			t.Errorf("%q: %q, want %q", raw, got, want)
		}
	}
	for raw, want := range map[string][]string{
		`["a","",3,"b"]`: {"a", "b"}, `"a, b ,,c"`: {"a", "b", "c"}, `""`: nil, `null`: nil, `7`: nil, `[]`: {},
	} {
		var v any
		if err := json.Unmarshal([]byte(raw), &v); err != nil {
			t.Fatal(err)
		}
		if got := toTags(v); !slices.Equal(got, want) {
			t.Errorf("%s: %q, want %q", raw, got, want)
		}
	}
}

func TestSeaDexReadsEveryPageAndDropsPlaceholders(t *testing.T) {
	c := New()
	var pages []string
	c.SetURL("seadex", serve(t, func(w http.ResponseWriter, r *http.Request) {
		page := r.URL.Query().Get("page")
		pages = append(pages, page)
		if page == "1" {
			io.WriteString(w, `{"page":1,"totalPages":2,"items":[{"alID":1,"expand":{"trs":[
				{"infoHash":"<redacted>","releaseGroup":"Grp","tags":"a,b"},
				{"infoHash":"<redacted>"}]}}]}`)
			return
		}
		io.WriteString(w, `{"page":2,"totalPages":2,"items":[{"alID":2,"expand":{"trs":[
			{"infoHash":"7a6e38b4b036a71c101583eb4847f93ea92a5856","releaseGroup":"Other"}]}}]}`)
	}))
	got, err := c.SeaDex(context.Background())
	if err != nil || len(got) != 2 {
		t.Fatalf("got %+v, %v; want 2 releases", got, err)
	}
	if got[0].InfoHash != "" || got[0].ReleaseGroup != "Grp" || !slices.Equal(got[0].Tags, []string{"a", "b"}) {
		t.Errorf("private-tracker release = %+v, want no hash, its group and tags a,b", got[0])
	}
	if got[1].AniListID != 2 || got[1].InfoHash == "" {
		t.Errorf("page 2 release = %+v", got[1])
	}
	if !slices.Equal(pages, []string{"1", "2"}) {
		t.Errorf("asked pages %v, want 1 and 2", pages)
	}
}
