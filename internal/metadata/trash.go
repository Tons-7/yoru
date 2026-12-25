package metadata

import (
	"context"
	"encoding/json"
	"fmt"
	"time"
)

const TrashURL = "https://raw.githubusercontent.com/TRaSH-Guides/Guides/master/docs/json/sonarr/cf/"

type GroupTier struct {
	Kind    string
	Level   int
	Name    string
	Pattern string
}

var trashLists = []struct {
	kind, prefix string
	levels       int
}{
	{"bd", "anime-bd-tier-%02d", 8},
	{"web", "anime-web-tier-%02d", 6},
	{"lq", "anime-lq-groups", 0},
}

type trashFormat struct {
	Specifications []struct {
		Name           string `json:"name"`
		Implementation string `json:"implementation"`
		Negate         bool   `json:"negate"`
		Fields         struct {
			Value any `json:"value"`
		} `json:"fields"`
	} `json:"specifications"`
}

func (c *Client) GroupTiers(ctx context.Context) ([]GroupTier, error) {
	var out []GroupTier
	var bodies [][]byte
	for _, list := range trashLists {
		for level := range max(list.levels, 1) {
			name := list.prefix
			if list.levels > 0 {
				name = fmt.Sprintf(list.prefix, level+1)
			}
			body, _, err := c.getStrict(ctx, c.url("trash", TrashURL)+name+".json")
			if err != nil {
				return nil, fmt.Errorf("trash %s: %w", name, err)
			}
			bodies = append(bodies, body)
			var f trashFormat
			if err := json.Unmarshal(body, &f); err != nil {
				return nil, fmt.Errorf("trash %s: %w", name, err)
			}
			for _, s := range f.Specifications {
				pattern, ok := s.Fields.Value.(string)
				if s.Implementation != "ReleaseTitleSpecification" || s.Negate || !ok || pattern == "" {
					continue
				}
				out = append(out, GroupTier{Kind: list.kind, Level: level + 1, Name: s.Name, Pattern: pattern})
			}
		}
	}
	if len(out) == 0 {
		return nil, fmt.Errorf("trash lists named no groups")
	}
	c.note("trash", time.Time{}, bodies...)
	return out, nil
}
