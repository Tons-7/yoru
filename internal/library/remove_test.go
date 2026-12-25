package library

import (
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/mal"
	"yoru/internal/store"
)

type trackers struct {
	mu        sync.Mutex
	asked     []string
	alFails   bool
	malStatus int

	malRefuses bool
}

func (f *trackers) handler(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.malRefuses && r.Method != http.MethodPost {
		w.WriteHeader(http.StatusUnauthorized)
		io.WriteString(w, `{"error":"invalid_token"}`)
		return
	}
	if r.Method == http.MethodDelete {
		f.asked = append(f.asked, "mal "+r.URL.Path)
		if f.malStatus != 0 {
			w.WriteHeader(f.malStatus)
			io.WriteString(w, `{"error":"not_found"}`)
			return
		}
		io.WriteString(w, `{}`)
		return
	}
	body, _ := io.ReadAll(r.Body)
	if strings.Contains(string(body), "DeleteMediaListEntry") {
		f.asked = append(f.asked, "anilist delete "+string(body[strings.Index(string(body), `"id":`):]))
		if f.alFails {
			io.WriteString(w, `{"errors":[{"message":"down","status":500}]}`)
			return
		}
		io.WriteString(w, `{"data":{"DeleteMediaListEntry":{"deleted":true}}}`)
		return
	}
	io.WriteString(w, `{"data":{}}`)
}

func (f *trackers) calls() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]string(nil), f.asked...)
}

func removeSetup(t *testing.T, f *trackers) (*Sync, *store.Store) {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(f.handler))
	t.Cleanup(srv.Close)

	st := openStore(t)
	malID, status, episodes := 77, "CURRENT", 12
	if _, err := st.ImportList(context.Background(),
		[]store.Anime{{ID: 1, MalID: &malID, Romaji: "Show", Episodes: &episodes, Synonyms: "[]", Genres: "[]"}},
		[]store.Entry{{ID: 555, AnimeID: 1, Status: &status, UpdatedAt: 1000}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}

	al := anilist.New(discard(), anilist.WithEndpoint(srv.URL), anilist.WithoutRateLimit())
	al.SetToken("tok")
	mc := mal.New(discard(), mal.WithAPI(srv.URL), mal.WithCredentials("id", ""), mal.WithoutRateLimit())
	mc.SetToken(mal.Token{Access: "acc", Expires: time.Now().Add(time.Hour)})
	return NewSync(st, al, discard()).WithMAL(NewMALSync(st, mc, discard())), st
}

func onList(t *testing.T, st *store.Store) bool {
	t.Helper()
	e, err := st.ListEntry(context.Background(), 1)
	if err != nil {
		t.Fatal(err)
	}
	return e.AnimeID != 0
}

func TestRemoveTakesTheShowOffEveryList(t *testing.T) {
	f := &trackers{}
	s, st := removeSetup(t, f)

	if err := s.Remove(context.Background(), 1); err != nil {
		t.Fatal(err)
	}
	got := f.calls()
	if len(got) != 2 || !strings.Contains(got[0], `"id":555`) || got[1] != "mal /anime/77/my_list_status" {
		t.Fatalf("trackers were asked %q, want AniList's entry 555 then MAL's anime 77", got)
	}
	if onList(t, st) {
		t.Error("the show is still on the local list")
	}
}

func TestRemoveKeepsTheShowWhenAniListFails(t *testing.T) {
	f := &trackers{alFails: true}
	s, st := removeSetup(t, f)

	if err := s.Remove(context.Background(), 1); err == nil {
		t.Fatal("want the AniList failure reported")
	}
	for _, c := range f.calls() {
		if strings.HasPrefix(c, "mal") {
			t.Error("MAL was asked after AniList failed")
		}
	}
	if !onList(t, st) {
		t.Error("the show left the local list though AniList still has it")
	}
}

func TestRemoveStopsBeforeAniListWhenMALRefusesTheLogin(t *testing.T) {
	f := &trackers{malRefuses: true}
	s, st := removeSetup(t, f)

	if err := s.Remove(context.Background(), 1); !errors.Is(err, ErrMALReconnect) {
		t.Fatalf("err = %v, want the reconnect notice", err)
	}
	if got := f.calls(); len(got) != 0 {
		t.Errorf("trackers were asked to delete %q though the removal could not finish", got)
	}
	if !onList(t, st) {
		t.Error("the show left the local list")
	}
	if v, _ := st.Setting(context.Background(), MALAuthErrorSetting); v == "" {
		t.Error("the refusal was not recorded")
	}
}

func TestRemoveLeavesAMALEntryAnotherShowUses(t *testing.T) {
	ctx := context.Background()
	f := &trackers{}
	s, st := removeSetup(t, f)
	malID, status := 77, "CURRENT"
	if _, err := st.ImportList(ctx, []store.Anime{{ID: 2, MalID: &malID, Romaji: "Part two", Synonyms: "[]", Genres: "[]"}},
		[]store.Entry{{ID: 556, AnimeID: 2, Status: &status, Progress: 3, UpdatedAt: 900}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	st.MarkPushed(ctx, malTracker, 1, 9, "CURRENT", 0, 0)

	if err := s.Remove(ctx, 1); err != nil {
		t.Fatal(err)
	}
	for _, c := range f.calls() {
		if strings.HasPrefix(c, "mal") {
			t.Errorf("%q deleted the entry of the show that stays", c)
		}
	}
	if onList(t, st) {
		t.Error("the show is still on the local list")
	}
	next, err := st.PendingMALPush(ctx, malTracker, 2)
	if err != nil || next.AnimeID != 2 || next.Progress != 3 {
		t.Errorf("next push = %+v (%v), want the kept show's own progress", next, err)
	}
}

func TestRemoveTreatsAMissingMALEntryAsDone(t *testing.T) {
	f := &trackers{malStatus: http.StatusNotFound}
	s, st := removeSetup(t, f)

	if err := s.Remove(context.Background(), 1); err != nil {
		t.Fatalf("a 404 from MAL failed the removal: %v", err)
	}
	if onList(t, st) {
		t.Error("the show is still on the local list")
	}
}
