package metadata

import (
	"context"
	"io"
	"net/http"
	"slices"
	"testing"
)

func TestCastVoicesKeepTheirIDs(t *testing.T) {
	c := testClient(t, "characters", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"data":[{"character":{"mal_id":417,"name":"Lelouch"},"role":"Main","favorites":5,
			"voice_actors":[{"person":{"mal_id":86,"name":"Fukuyama, Jun"},"language":"Japanese"}]}]}`)
	})
	cast, err := c.Characters(context.Background(), 1575)
	if err != nil || len(cast) != 1 || len(cast[0].Voices) != 1 || cast[0].Voices[0].ID != 86 {
		t.Fatalf("cast = %+v, err %v", cast, err)
	}
}

func names(voices []Voice) (out []string) {
	for _, v := range voices {
		out = append(out, v.Language+" "+v.Name)
	}
	return out
}

func TestCastIsMostLovedFirstWithTheJapaneseVoiceFirst(t *testing.T) {
	c := testClient(t, "characters", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"data":[
			{"character":{"mal_id":1,"name":"Minor"},"favorites":2,"voice_actors":[{"person":{"name":"K"},"language":"Korean"}]},
			{"character":{"mal_id":2,"name":"Lead"},"favorites":90,"voice_actors":[
				{"person":{"name":"E1"},"language":"English"},{"person":{"name":"E2"},"language":"English"},
				{"person":{"name":"J1"},"language":"Japanese"},{"person":{"name":"J2"},"language":"Japanese"}]},
			{"character":{"mal_id":3,"name":"Also minor"},"favorites":2,"voice_actors":[{"person":{"name":"E"},"language":"English"}]}]}`)
	})
	cast, err := c.Characters(t.Context(), 1)
	if err != nil || len(cast) != 3 || cast[0].ID != 2 || cast[1].ID != 1 || cast[2].ID != 3 {
		t.Fatalf("%+v, %v", cast, err)
	}
	for i, want := range [][]string{{"Japanese J1", "English E1"}, nil, {"English E"}} {
		if got := names(cast[i].Voices); !slices.Equal(got, want) {
			t.Errorf("%s: %q, want %q", cast[i].Name, got, want)
		}
	}
}

func TestCharacterPageVoicesAndEmptyLists(t *testing.T) {
	body := `{"data":{"mal_id":417,"name":"Lelouch","name_kanji":"ルルーシュ","about":" Prince. \n","favorites":9,
		"anime":[{"role":"Main","anime":{"mal_id":1575,"title":"Code Geass","images":{"jpg":{"image_url":"i"}}}}],
		"voices":[{"language":"German","person":{"mal_id":1,"name":"D"}},{"language":"English","person":{"mal_id":2,"name":"E"}},
			{"language":"Japanese","person":{"mal_id":3,"name":"J"}},{"language":"French","person":{"mal_id":4,"name":"F"}}]}}`
	c := testClient(t, "tenrai-character", func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, body) })
	got, err := c.CharacterDetail(t.Context(), 417)
	if err != nil || got.Native != "ルルーシュ" || got.About != "Prince." || len(got.Appearances) != 1 || got.Appearances[0].Show != (Shown{1575, "Code Geass", "i"}) {
		t.Fatalf("%+v, %v", got, err)
	}
	if v := names(got.Voices); !slices.Equal(v, []string{"Japanese J", "English E", "German D", "French F"}) {
		t.Errorf("voices %q", v)
	}
	body = `{"data":{"mal_id":5,"name":"Extra"}}`
	got, err = c.CharacterDetail(t.Context(), 5)
	if err != nil || got.Appearances == nil || got.Voices == nil || len(got.Appearances)+len(got.Voices) != 0 {
		t.Errorf("%+v, %v; want lists that are empty, not missing", got, err)
	}
}

func TestPersonPage(t *testing.T) {
	body := `{"data":{"mal_id":86,"name":"Jun Fukuyama","given_name":"潤","family_name":"福山","images":{"jpg":{"image_url":"p"}},
		"about":" An actor. ","birthday":"1978-11-26T00:00:00+00:00","favorites":7,
		"voices":[{"role":"Main","anime":{"mal_id":1575,"title":"Code Geass"},"character":{"mal_id":417,"name":"Lelouch","images":{"jpg":{"image_url":"c"}}}}],
		"anime":[{"position":"Theme Song","anime":{"mal_id":2,"title":"Other"}}]}}`
	c := testClient(t, "tenrai-person", func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, body) })
	got, err := c.PersonPage(t.Context(), 86)
	if err != nil || got.Native != "福山 潤" || got.Birthday != "1978-11-26" || got.About != "An actor." || got.Image != "p" || got.Favorites != 7 {
		t.Fatalf("%+v, %v", got, err)
	}
	if len(got.Roles) != 1 || got.Roles[0].Show.MalID != 1575 || got.Roles[0].Character.ID != 417 || got.Roles[0].Character.Image != "c" {
		t.Errorf("roles %+v", got.Roles)
	}
	if len(got.Work) != 1 || got.Work[0] != (Work{"Theme Song", Shown{MalID: 2, Title: "Other"}}) {
		t.Errorf("work %+v", got.Work)
	}
	body = `{"data":{"mal_id":87,"name":"Someone","given_name":"","family_name":"","birthday":"1978"}}`
	if got, err = c.PersonPage(t.Context(), 87); err != nil || got.Native != "" || got.Birthday != "" {
		t.Errorf("%+v, %v", got, err)
	}
}

func TestAPageInPlaceOfTheAnswerIsAFailure(t *testing.T) {
	c := testClient(t, "tenrai-person", func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, "<html>Just a moment...</html>") })
	if _, err := c.PersonPage(t.Context(), 1); err == nil || err == ErrNoPerson {
		t.Errorf("err = %v, want a failure that isn't 'no such person'", err)
	}
}

func TestNoSuchPerson(t *testing.T) {
	c := testClient(t, "tenrai-person", func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, `{"data":{}}`) })
	if _, err := c.PersonPage(context.Background(), 1); err != ErrNoPerson {
		t.Fatalf("err = %v, want ErrNoPerson", err)
	}
}
