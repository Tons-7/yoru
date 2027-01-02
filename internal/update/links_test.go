package update

import (
	"context"
	"encoding/json"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestAPhoneIsOnlyToldWhereTheNewAppIs(t *testing.T) {
	names := []string{PhoneAsset}
	limited := false
	var site *httptest.Server
	site = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodHead:
			if len(names) == 0 {
				w.WriteHeader(http.StatusNotFound)
			}
		case r.URL.Path == "/"+Repo+"/releases/latest":
			http.Redirect(w, r, site.URL+"/"+Repo+"/releases/tag/v2099.01.01", http.StatusFound)
		case r.URL.Path == "/repos/"+Repo+"/releases/latest" && limited:
			w.Header().Set("X-RateLimit-Remaining", "0")
			w.WriteHeader(http.StatusForbidden)
		case r.URL.Path == "/repos/"+Repo+"/releases/latest":
			assets := []map[string]string{}
			for _, name := range names {
				assets = append(assets, map[string]string{"name": name, "browser_download_url": site.URL + "/" + name})
			}
			json.NewEncoder(w).Encode(map[string]any{"tag_name": "v2099.01.01", "assets": assets})
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	t.Cleanup(site.Close)

	old := Version
	Version = "2027.01.01"
	t.Cleanup(func() { Version = old })
	t.Setenv("YORU_UPDATE_API", site.URL)

	ask := func(links bool) Status {
		t.Helper()
		u := New(testStore(t), "yoru", t.TempDir(), slog.New(slog.DiscardHandler))
		if links {
			u.OnlyLinks()
		}
		st, err := u.Check(context.Background())
		if err != nil {
			t.Fatal(err)
		}
		if links && u.Prepare() == nil {
			t.Error("a phone loaded the new app itself")
		}
		return st
	}

	if st := ask(true); !st.Available || !st.ByLink || st.Latest.URL != site.URL+"/"+PhoneAsset {
		t.Errorf("the phone heard %+v", st)
	}
	if st := ask(false); st.Available {
		t.Errorf("a computer was offered the phone app: %+v", st)
	}
	limited = true
	want := site.URL + "/" + Repo + "/releases/download/v2099.01.01/" + PhoneAsset
	if st := ask(true); !st.Available || st.Latest.URL != want {
		t.Errorf("the phone heard from the site %+v", st)
	}
	names = nil
	if st := ask(true); st.Available {
		t.Errorf("a release without the phone app was offered: %+v", st)
	}
}
