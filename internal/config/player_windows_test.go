package config

import "testing"

func TestThePlayerIsRaisedOnlyOverTheWindowItWasOpenedFrom(t *testing.T) {
	const yoru, mail, mpv = uintptr(1), uintptr(2), uintptr(3)
	for name, c := range map[string]struct {
		now, opened uintptr
		raise, done bool
	}{
		"its window is not there yet":       {yoru, 0, false, false},
		"it opened behind Yoru":             {yoru, mpv, true, true},
		"it took the front itself":          {mpv, mpv, false, true},
		"the viewer moved on meanwhile":     {mail, mpv, false, true},
		"nothing is in front, no window":    {0, 0, false, false},
		"nothing is in front, and it is up": {0, mpv, true, true},
	} {
		if raise, done := playerTurn(yoru, c.now, c.opened); raise != c.raise || done != c.done {
			t.Errorf("%s: raise %v, done %v; want %v, %v", name, raise, done, c.raise, c.done)
		}
	}
}
