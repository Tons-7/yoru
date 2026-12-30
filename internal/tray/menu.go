package tray

import (
	"strings"
	"unicode"
)

type Options struct {
	Tip    string
	Hidden bool
	Open   func()
	Exit   func()
	Ending func()

	Play      func() Item
	Downloads func() Item
}

type Item struct {
	Label string
	Do    func()
}

const (
	labelOpen   = "Open Yoru"
	labelExit   = "Exit Yoru"
	mostLetters = 60
)

func (o Options) items() []Item {
	var out []Item
	add := func(make func() Item, line bool) {
		if make == nil {
			return
		}
		item := make()
		if item.Label = label(item.Label); item.Label == "" || item.Do == nil {
			return
		}
		if line {
			out = append(out, Item{})
		}
		out = append(out, item)
	}
	add(o.Play, false)
	out = append(out, Item{labelOpen, o.Open})
	add(o.Downloads, true)
	return append(out, Item{}, Item{labelExit, o.Exit})
}

func label(text string) string {
	text = strings.Join(strings.FieldsFunc(text, func(r rune) bool { return unicode.IsSpace(r) || unicode.IsControl(r) }), " ")
	if letters := []rune(text); len(letters) > mostLetters {
		text = strings.TrimSpace(string(letters[:mostLetters-1])) + "…"
	}
	return strings.ReplaceAll(text, "&", "&&")
}
