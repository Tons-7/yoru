package server

import (
	"context"
	"net/http"
	"net/url"
	"strings"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

func (s *Server) browseQuery(r *http.Request) url.Values {
	q := r.URL.Query()
	q.Del("adult")
	if strings.TrimSpace(q.Get("q")) != "" && s.adultPicks(r.Context()) {
		q.Set("adult", "true")
	}
	return q
}

func (s *Server) byShownTitle(ctx context.Context, b anilist.Browse) (page []anilist.Media, more, whole bool, err error) {
	works, whole, err := s.anilist.BrowseTitles(ctx, b)
	if err != nil || !whole {
		return nil, false, false, err
	}
	sortMedia(works, "title", store.TitleEnglish)
	perPage := perPageOf(b.PerPage)
	from := min((max(b.Page, 1)-1)*perPage, len(works))
	to := min(from+perPage, len(works))
	ids := make([]int, 0, to-from)
	for _, m := range works[from:to] {
		ids = append(ids, m.ID)
	}
	page, err = s.mediaInOrder(ctx, ids)
	return page, to < len(works), true, err
}
