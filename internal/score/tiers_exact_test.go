package score

import (
	"testing"

	"yoru/internal/parse"
)

func TestAGroupListKeepsToTheGroupItNames(t *testing.T) {
	SetGroupTiers([]GroupTier{
		NewGroupTier("bd", 2, "Vodes", `\[Vodes\]|(?<!Not)-Vodes\b`),
		NewGroupTier("bd", 5, "Beatrice", `\[Beatrice\]|-Beatrice(?!-raws)\b`),
		NewGroupTier("bd", 3, "PMR", `^(?=.*\b(PMR)\b)(?=.*\b(Remux)\b)`),
		NewGroupTier("bd", 4, "Plain", `(?<=^|[\s.-])Plain\b(?!.*Remux)`),
	})
	t.Cleanup(func() { SetGroupTiers(nil) })
	for title, want := range map[string]bool{
		"[Vodes] Show - 05 [BD 1080p]":              true,
		"Show S01E05 1080p BluRay x265-Vodes":       true,
		"Show S01E05 1080p BluRay x265-VODES.mkv":   true,
		"Show S01E05 1080p BluRay x265-Not-Vodes":   false,
		"[Not-Vodes] Show - 05 [BD 1080p]":          false,
		"[Vodes-Raws] Show - 05 [BD 1080p]":         false,
		"[Beatrice-Raws] Show - 05 [BD 1080p]":      false,
		"Show S01 1080p BluRay x265-Beatrice":       true,
		"[Not-Vodes] Show (Vodes) - 05 [BD 1080p]":  true,
		"[PMR] Show - 05 [BD 1080p x265]":           false,
		"[PMR] Show - 05 [BD Remux 1080p]":          true,
		"Show S01E05 1080p BluRay x265-Plain":       true,
		"[Other] Show - 05 [BD 1080p] knot-vodes":   true,
		"[Other] Show - 05 [BD 1080p] unvodes line": false,
	} {
		if grade, _ := tiersOf(title, parse.Parse(title)); (grade != nil) != want {
			t.Errorf("%s graded %v, want %v", title, grade != nil, want)
		}
	}
}
