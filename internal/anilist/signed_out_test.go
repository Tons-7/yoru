package anilist

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"slices"
	"strings"
	"testing"
	"testing/synctest"
	"time"
)

const refusedLogin = `{"errors":[{"message":"Invalid token","status":400}]}`

func TestNoRequestRepeatsAFieldMoreThanEightTimes(t *testing.T) {
	alias := regexp.MustCompile(`[mp]\d+: (?:Media|Page)\(`)
	most, requests := 0, 0
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Query string `json:"query"`
		}
		decode(t, r, &req)
		requests++
		most = max(most, len(alias.FindAllString(req.Query, -1)))
		io.WriteString(w, `{"data":{"m0":{"id":1,"recommendations":{"nodes":[{"rating":5,"mediaRecommendation":{"id":50,"type":"ANIME"}}]}}}}`)
	})
	recs, err := c.Recommendations(t.Context(), []int{1, 2, 3, 4, 5, 6, 7, 8, 9, 10}, 10)
	if err != nil || len(recs) != 2 || requests != 2 {
		t.Errorf("%d suggestions from %d requests, %v; want those of both requests", len(recs), requests, err)
	}
	if _, err := c.BrowseCount(t.Context(), Browse{}, CountFrom(0), 1); err != nil {
		t.Fatal(err)
	}
	if most != 8 {
		t.Errorf("one request repeats a field %d times, want 8", most)
	}
}

func TestARecheckAsksSignedOut(t *testing.T) {
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "" {
			io.WriteString(w, refusedLogin)
			return
		}
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":1}}}}`)
	})
	c.SetToken("expired")
	c.markDown()
	if err := c.Recheck(t.Context()); err != nil || c.isDown() {
		t.Errorf("AniList is back and the login has expired: %v, down %v", err, c.isDown())
	}
}

func TestARefusedLoginDoesNotHideAMissingShow(t *testing.T) {
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "" {
			io.WriteString(w, refusedLogin)
			return
		}
		body, _ := io.ReadAll(r.Body)
		if q := string(body); strings.Contains(q, "id: 9,") || strings.Contains(q, "idMal") {
			io.WriteString(w, notFound)
			return
		}
		io.WriteString(w, `{"data":{"m0":{"id":1,"recommendations":{"nodes":[{"rating":5,"mediaRecommendation":{"id":50,"type":"ANIME"}}]}}}}`)
	})
	c.SetToken("expired")
	for range 2 {
		if id, err := c.IDForMal(t.Context(), 3); id != 0 || err != nil {
			t.Errorf("a MyAnimeList show AniList lacks: %d, %v", id, err)
		}
	}
	if recs, err := c.Recommendations(t.Context(), []int{1, 9}, 5); err != nil || len(recs) != 1 {
		t.Errorf("one of two shows is gone: %d suggestions, %v", len(recs), err)
	}
	c.notFound = missingIDs{}
	if recs, err := c.Recommendations(t.Context(), []int{9}, 5); err != nil || len(recs) != 0 {
		t.Errorf("the only show is gone: %d suggestions, %v", len(recs), err)
	}
}

func TestIDForMalSaysWhenNobodyCouldBeAsked(t *testing.T) {
	id, err := hiddenFromAccount(t, `{"errors":[{"message":"Too Many Requests.","status":429}]}`).IDForMal(t.Context(), 9)
	if id != 0 || err == nil {
		t.Errorf("the signed-out question failed and the show counts as not on AniList: %d, %v", id, err)
	}
}

func TestRelationsOfAShowHiddenFromTheAccount(t *testing.T) {
	c, sent := byIDs(t, []int{1}, []int{1, 4})
	ids := func(got []RelatedMedia) (out []int) {
		for _, m := range got {
			out = append(out, m.ID)
		}
		return out
	}
	got, err := c.Relations(t.Context(), []int{1, 4, 5})
	if err != nil || !slices.Equal(ids(got), []int{1, 4}) {
		t.Fatalf("%v, %v; want the hidden show too", ids(got), err)
	}
	if asked := sent(); len(asked) != 2 || asked[1].signedIn || !slices.Equal(asked[1].ids, []int{4, 5}) {
		t.Fatalf("asked %+v", asked)
	}
	if c.Relations(t.Context(), []int{1, 5}); len(sent()) != 1 {
		t.Error("a deleted show is asked for again")
	}
	c = testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") == "" {
			io.WriteString(w, `{"errors":[{"message":"down","status":400}]}`)
			return
		}
		io.WriteString(w, `{"data":{"Page":{"media":[{"id":1}]}}}`)
	})
	c.SetToken("t")
	if got, err := c.Relations(t.Context(), []int{1, 4}); err != nil || !slices.Equal(ids(got), []int{1}) {
		t.Errorf("the second question failed: %v, %v; want what the account sees", ids(got), err)
	}
}

func TestAPartOfTheListSaysSo(t *testing.T) {
	c := testClient(t, func(w http.ResponseWriter, _ *http.Request) {
		io.WriteString(w, `{"data":{"MediaListCollection":{"hasNextChunk":true,"lists":[{"entries":[{"id":1,"mediaId":100}]}]}}}`)
	})
	if entries, err := c.List(t.Context(), 1); len(entries) != 1 || !errors.Is(err, ErrIncomplete) {
		t.Errorf("%d entries, %v; want the part and ErrIncomplete", len(entries), err)
	}
}

func TestAnAnswerSavedWhileTheClockWasAheadIsRefreshed(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		c := answering(func(*http.Request) (*http.Response, error) { return reply(200, `{"data":{"n":2}}`), nil })
		archive := oldAnswer(c, "query { n }", 1)
		archive.at = time.Now().Add(5 * time.Hour)
		page, served := WithServed(t.Context())
		var out struct{ N int }
		if err := c.Query(page, "query { n }", nil, &out); err != nil || out.N != 1 || !served.Refreshing() {
			t.Fatalf("%d %v, refreshing %v; want the saved copy and a refresh", out.N, err, served.Refreshing())
		}
		synctest.Wait()
		if err := c.Query(t.Context(), "query { n }", nil, &out); err != nil || out.N != 2 {
			t.Errorf("%d %v after the refresh", out.N, err)
		}
	})
}

func TestARefreshBehindThatHangsMarksAniListDown(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		calls := 0
		c := answering(func(r *http.Request) (*http.Response, error) {
			calls++
			<-r.Context().Done()
			return nil, fmt.Errorf("no answer: %w", r.Context().Err())
		})
		oldAnswer(c, "query { n }", 1)
		page, _ := WithServed(context.Background())
		var out struct{ N int }
		if err := c.Query(page, "query { n }", nil, &out); err != nil || out.N != 1 {
			t.Fatalf("%d %v", out.N, err)
		}
		time.Sleep(32 * time.Second)
		synctest.Wait()
		if calls != 2 || !c.isDown() {
			t.Errorf("%d tries, down %v after half a minute without an answer", calls, c.isDown())
		}
	})
}
