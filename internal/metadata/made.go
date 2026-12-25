package metadata

import (
	"crypto/sha256"
	"encoding/hex"
	"time"
)

type made struct {
	mark string
	at   time.Time
}

func (c *Client) note(source string, at time.Time, bodies ...[]byte) {
	sum := sha256.New()
	for _, b := range bodies {
		sum.Write(b)
	}
	c.made.Store(source, made{hex.EncodeToString(sum.Sum(nil)), at})
}

func (c *Client) Made(source string) (mark string, at time.Time) {
	m, _ := c.made.Load(source)
	last, _ := m.(made)
	return last.mark, last.at
}
