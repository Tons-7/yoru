package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"hash/fnv"
	"net/url"
	"strings"
)

const (
	ArtKey    = "key"
	ArtBanner = "banner"
	ArtCover  = "cover"
)

type Art struct {
	URL  string `json:"url"`
	Kind string `json:"kind"`
}

type ArtSource struct {
	URL  string
	Kind string
}

func ArtHost(link string) bool {
	u, err := url.Parse(link)
	if err != nil || u.Scheme != "https" || u.User != nil || u.Port() != "" {
		return false
	}
	host := strings.ToLower(u.Hostname())
	return host == "artworks.thetvdb.com" || strings.HasSuffix(host, ".anilist.co") ||
		strings.HasSuffix(host, ".myanimelist.net")
}

func ArtSources(key, banner, cover *string) []ArtSource {
	var out []ArtSource
	for _, s := range []ArtSource{{deref(key), ArtKey}, {deref(banner), ArtBanner}, {deref(cover), ArtCover}} {
		if ArtHost(s.URL) {
			out = append(out, s)
		}
	}
	return out
}

func ArtFor(animeID int, key, banner, cover *string) *Art {
	sources := ArtSources(key, banner, cover)
	if len(sources) == 0 {
		return nil
	}
	return &Art{URL: fmt.Sprintf("/api/art/%d?v=%s", animeID, ArtVersion(sources[0].URL)), Kind: sources[0].Kind}
}

func ArtVersion(link string) string {
	h := fnv.New32a()
	h.Write([]byte(link))
	return fmt.Sprintf("%08x", h.Sum32())
}

func (s *Store) KeepKeyArt(ctx context.Context, animeID int, link string) error {
	if link == "" {
		return nil
	}
	if err := s.EnsureAnime(ctx, animeID); err != nil {
		return err
	}
	_, err := s.w.ExecContext(ctx, `UPDATE anime SET key_art = ?1 WHERE id = ?2 AND key_art IS NOT ?1`, link, animeID)
	return err
}

func (s *Store) ArtOf(ctx context.Context, animeID int) ([]ArtSource, error) {
	var key, banner, cover *string
	err := s.r.QueryRowContext(ctx, `SELECT key_art, banner_url, cover_url FROM anime WHERE id = ?`, animeID).
		Scan(&key, &banner, &cover)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	return ArtSources(key, banner, cover), err
}

func (s *Store) KeyArts(ctx context.Context, ids []int) (map[int]string, error) {
	out := map[int]string{}
	list, err := json.Marshal(ids)
	if err != nil || len(ids) == 0 {
		return out, err
	}
	rows, err := s.r.QueryContext(ctx, `
		SELECT id, key_art FROM anime
		WHERE id IN (SELECT value FROM json_each(?)) AND key_art IS NOT NULL`, string(list))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var id int
		var link string
		if err := rows.Scan(&id, &link); err != nil {
			return nil, err
		}
		out[id] = link
	}
	return out, rows.Err()
}
