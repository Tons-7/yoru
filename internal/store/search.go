package store

import (
	"context"
	"encoding/json"
	"regexp"
	"slices"
	"strings"
	"unicode"
)

const searchColumns = `a.id, a.title_romaji, a.title_english, a.cover_url, a.episode_count,
       e.status, COALESCE(e.progress, 0), COALESCE(e.score, 0), a.next_episode, a.next_airing_at,
       a.status, a.format, COALESCE(a.season_year, CAST(NULLIF(substr(a.start_date, 1, 4), '') AS INTEGER))`

const shownInSearch = `(a.is_adult = 0 OR e.anime_id IS NOT NULL)`

const searchFTS = `
SELECT ` + searchColumns + `
FROM anime_fts f
JOIN anime a ON a.id = f.rowid
LEFT JOIN list_entry e ON e.anime_id = a.id
WHERE anime_fts MATCH ? AND ` + shownInSearch + `
ORDER BY e.anime_id IS NULL, bm25(anime_fts, 10.0, 8.0, 4.0, 2.0), a.popularity DESC
LIMIT ?`

const searchLike = `
SELECT ` + searchColumns + `
FROM anime a
LEFT JOIN list_entry e ON e.anime_id = a.id
WHERE NOT EXISTS (
    SELECT 1 FROM json_each(?1) w
    WHERE a.title_romaji || char(10) || coalesce(a.title_english, '') || char(10) ||
          coalesce(a.title_native, '') || char(10) || replace(coalesce(a.synonyms, ''), '\u0026', '&') NOT LIKE w.value ESCAPE '\')
  AND ` + shownInSearch + `
ORDER BY e.anime_id IS NULL, a.popularity DESC
LIMIT ?2`

func (s *Store) SearchLocal(ctx context.Context, q string, limit int) ([]LibraryItem, error) {
	q = plainQuotes.Replace(strings.TrimSpace(q))
	if q == "" {
		return []LibraryItem{}, nil
	}
	if limit <= 0 || limit > 100 {
		limit = 30
	}

	if needsSubstringMatch(q) {
		words := strings.Fields(q)
		for i, w := range words {
			words[i] = "%" + escapeLike(w) + "%"
		}
		like, _ := json.Marshal(words)
		return s.query(ctx, searchLike, string(like), limit)
	}
	return s.query(ctx, searchFTS, ftsPrefix(q), limit)
}

var plainQuotes = strings.NewReplacer("‘", "'", "’", "'", "“", `"`, "”", `"`)

func escapeLike(q string) string {
	return strings.NewReplacer(`\`, `\\`, `%`, `\%`, `_`, `\_`).Replace(q)
}

func needsSubstringMatch(q string) bool {
	if len([]rune(q)) < 3 {
		return true
	}
	for _, r := range q {
		if unicode.In(r, unicode.Han, unicode.Hiragana, unicode.Katakana, unicode.Hangul, unicode.Thai) {
			return true
		}
	}
	return false
}

func ftsPrefix(q string) string {
	fields := slices.DeleteFunc(strings.Fields(q), func(f string) bool { return !strings.ContainsFunc(f, searchable) })
	if len(fields) == 0 {
		return `""`
	}
	for i, f := range fields {
		word := `"` + strings.ReplaceAll(f, `"`, `""`) + `"`
		if i == len(fields)-1 {
			word += "*"
		}
		if m := leftOutApostrophe.FindStringSubmatch(f); m != nil {
			word = `(` + word + ` OR "` + m[1] + ` ` + m[2] + `")`
		}
		fields[i] = word
	}
	return strings.Join(fields, " AND ")
}

var leftOutApostrophe = regexp.MustCompile(`(?i)^(\pL+?)(ll|re|ve|[stdm])$`)

func searchable(r rune) bool { return unicode.In(r, unicode.L, unicode.N, unicode.Co) }

func (s *Store) query(ctx context.Context, sql string, args ...any) ([]LibraryItem, error) {
	rows, err := s.r.QueryContext(ctx, sql, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := []LibraryItem{}
	for rows.Next() {
		var it LibraryItem
		if err := rows.Scan(&it.ID, &it.Romaji, &it.English, &it.Cover, &it.Episodes,
			&it.Status, &it.Progress, &it.Score, &it.NextEpisode, &it.NextAiringAt, &it.Airing, &it.Format, &it.SeasonYear); err != nil {
			return nil, err
		}
		out = append(out, it)
	}
	return out, rows.Err()
}
