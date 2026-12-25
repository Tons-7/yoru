package player

import (
	"regexp"
	"slices"
	"strings"

	"yoru/internal/transcode"
)

const NoSubtitles = -1

var signsTitle = regexp.MustCompile(`(?i)\b(signs?|songs?|s&s|forced)\b`)

func SignsTrack(s transcode.Stream) bool { return s.Forced || signsTitle.MatchString(s.Title) }

func inLanguage(tag, code string) bool {
	tag, code = strings.ToLower(tag), strings.ToLower(code)
	if tags, ok := languageTags[code]; ok {
		return slices.Contains(tags, tag)
	}
	return tag != "" && tag == code
}

func ChooseSubtitle(subs []transcode.Stream, languages []string, audioLanguage, withDub string) int {
	understood := slices.ContainsFunc(languages, func(code string) bool { return inLanguage(audioLanguage, code) })
	if understood && withDub == "off" {
		return NoSubtitles
	}
	if len(subs) == 0 {
		return 0
	}
	signs := understood && withDub != "same"
	for _, code := range languages {
		var mine []int
		mixed := false
		for i, s := range subs {
			if inLanguage(s.Language, code) {
				mine = append(mine, i)
				mixed = mixed || SignsTrack(s)
			}
		}
		if len(mine) == 0 || signs && !mixed {
			continue
		}
		if !mixed {
			return 0
		}
		return PickSubtitle(subs, mine, signs) + 1
	}
	if signs {
		return NoSubtitles
	}
	return 0
}

func PickSubtitle(subs []transcode.Stream, among []int, signs bool) int {
	best, score := among[0], -1
	for _, i := range among {
		n := 0
		if SignsTrack(subs[i]) == signs {
			n += 2
		}
		if subs[i].Default {
			n++
		}
		if n > score {
			best, score = i, n
		}
	}
	return best
}
