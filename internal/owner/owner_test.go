package owner

import (
	"fmt"
	"net/http"
	"os"
	"strings"
	"testing"
)

const (
	right = "0123456789abcdef0123456789abcdef"
	ask   = "00112233445566778899aabbccddeeff"
)

func from(values map[string]string) func(string) (string, bool) {
	return func(name string) (string, bool) {
		value, ok := values[name]
		return value, ok
	}
}

func asking(secret string) *http.Request {
	r, _ := http.NewRequest(http.MethodGet, "http://127.0.0.1/", nil)
	if secret != "" {
		r.Header.Set(Header, secret)
	}
	return r
}

func TestDesktopWithoutASecretAsksNobody(t *testing.T) {
	for _, system := range []string{"windows", "darwin", "linux"} {
		if s := Read(system, from(nil)); s.Needed() || s.Knows(asking("")) {
			t.Errorf("%s: %v, want nothing asked and nobody known", system, s)
		}
	}
}

func TestAMissingEmptyOrShortSecretRefusesEverybody(t *testing.T) {
	for name, s := range map[string]Secret{
		"missing on Android": Read("android", from(nil)),
		"empty":              Read("linux", from(map[string]string{secretEnv: ""})),
		"short":              Read("android", from(map[string]string{secretEnv: "abc"})),
	} {
		if !s.Needed() || s.Knows(asking("")) || s.Knows(asking("abc")) || s.Knows(asking(right)) || s.Answer(ask) != "" {
			t.Errorf("%s: somebody was let in", name)
		}
	}
}

func TestOnlyTheRightSecretIsKnown(t *testing.T) {
	s := Read("android", from(map[string]string{secretEnv: right}))
	if !s.Knows(asking(right)) {
		t.Error("the right secret was refused")
	}
	for _, wrong := range []string{"", right + "0", right[1:], strings.ToUpper(right)} {
		if s.Knows(asking(wrong)) {
			t.Errorf("%q was let in", wrong)
		}
	}
}

func TestAnAnswerFitsOneQuestionAndOneSecret(t *testing.T) {
	s := Read("android", from(map[string]string{secretEnv: right}))
	if s.Answer(ask) != "027798418a4dfcc90e23908eac1e1393f9040b3144c3a6b53472474a9935b8fa" {
		t.Errorf("the answer became %s", s.Answer(ask))
	}
	other := Read("android", from(map[string]string{secretEnv: strings.Repeat("x", 32)}))
	if s.Answer(ask) == s.Answer(strings.Repeat("0", 32)) || s.Answer(ask) == other.Answer(ask) {
		t.Error("an answer can be used twice")
	}
	for _, wrong := range []string{"", ask[1:], ask + "0", ask + "\n", strings.ToUpper(ask), strings.Repeat("g", 32)} {
		if s.Answer(wrong) != "" {
			t.Errorf("%q was answered", wrong)
		}
	}
}

func TestTheSecretLeavesTheEnvironmentAndIsNeverPrinted(t *testing.T) {
	t.Setenv(secretEnv, right)
	s := Take()
	if _, there := os.LookupEnv(secretEnv); there || !s.Knows(asking(right)) {
		t.Error("the secret stayed in the environment or was lost")
	}
	if said := fmt.Sprintf("%v %+v %#v %s", s, s, s, s); said != "hidden hidden hidden hidden" {
		t.Errorf("printed as %s", said)
	}
}
