package anilist

import (
	"context"
	"fmt"
	"slices"
	"strings"
)

const (
	titlesPerPage = 50
	titlePages    = aliasesPerQuery
)

type titlePage struct {
	PageInfo struct {
		HasNextPage bool `json:"hasNextPage"`
	} `json:"pageInfo"`
	Media []Media `json:"media"`
}

func (c *Client) BrowseTitles(ctx context.Context, b Browse) (found []Media, whole bool, err error) {
	b.Sort = "title"
	ends, err := c.titlesOn(ctx, b, []int{1, titlePages + 1})
	if err != nil || len(ends[1].Media) > 0 {
		return nil, false, err
	}
	found = ends[0].Media
	if ends[0].PageInfo.HasNextPage {
		rest := make([]int, 0, titlePages-1)
		for n := 2; n <= titlePages; n++ {
			rest = append(rest, n)
		}
		more, err := c.titlesOn(ctx, b, rest)
		if err != nil {
			return nil, false, err
		}
		for _, p := range more {
			found = append(found, p.Media...)
		}
	}
	seen := make(map[int]bool, len(found))
	return slices.DeleteFunc(found, func(m Media) bool {
		twice := seen[m.ID]
		seen[m.ID] = true
		return twice
	}), true, nil
}

func (c *Client) titlesOn(ctx context.Context, b Browse, pages []int) ([]titlePage, error) {
	var q strings.Builder
	q.WriteString("query Titles(" + browseVarDecls + ") {\n")
	for _, n := range pages {
		fmt.Fprintf(&q, "  p%d: Page(page: %d, perPage: %d) { pageInfo { hasNextPage } media(%s) { id title { romaji english } } }\n",
			n, n, titlesPerPage, browseMediaArgs)
	}
	q.WriteString("}")

	var out map[string]titlePage
	if err := c.Query(b.asking(ctx), q.String(), browseVars(b), &out); err != nil {
		return nil, err
	}
	found := make([]titlePage, len(pages))
	for i, n := range pages {
		found[i] = out[fmt.Sprintf("p%d", n)]
	}
	return found, nil
}

func (b Browse) asking(ctx context.Context) context.Context {
	if !b.WithAdult {
		return ctx
	}
	return context.WithValue(ctx, anonymousKey{}, true)
}
