package owner

import (
	"crypto/hmac"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"net/http"
	"os"
	"regexp"
	"runtime"
)

const (
	Header       = "X-Yoru-Owner"
	AskHeader    = "X-Yoru-Ask"
	AnswerHeader = "X-Yoru-Answer"

	secretEnv = "YORU_OWNER_SECRET"
	shortest  = 32
	answered  = "yoru health "
)

var askShape = regexp.MustCompile(`^[0-9a-f]{32}$`)

type Secret struct {
	needed bool
	key    []byte
}

func Take() Secret {
	s := Read(runtime.GOOS, os.LookupEnv)
	os.Unsetenv(secretEnv)
	return s
}

func Read(system string, lookup func(name string) (string, bool)) Secret {
	value, set := lookup(secretEnv)
	if !set && system != "android" {
		return Secret{}
	}
	if len(value) < shortest {
		return Secret{needed: true}
	}
	return Secret{needed: true, key: []byte(value)}
}

func (s Secret) Needed() bool { return s.needed }

func (s Secret) Answer(ask string) string {
	if len(s.key) == 0 || !askShape.MatchString(ask) {
		return ""
	}
	sum := hmac.New(sha256.New, s.key)
	sum.Write([]byte(answered + ask))
	return hex.EncodeToString(sum.Sum(nil))
}

func (s Secret) Knows(r *http.Request) bool {
	said, key := sha256.Sum256([]byte(r.Header.Get(Header))), sha256.Sum256(s.key)
	return subtle.ConstantTimeCompare(said[:], key[:]) == 1 && len(s.key) > 0
}

func (s Secret) String() string { return "hidden" }

func (s Secret) GoString() string { return "hidden" }
