package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"strings"
	"time"

	"yoru/internal/corpus"
	"yoru/internal/match"
	"yoru/internal/metadata"
	"yoru/internal/parse"
)

type CorpusEntry struct {
	AniListID int
	MalID     int
	AniDBID   int
	Kind      string
	Episodes  int
	Year      int
	Season    string
	Picture   string
	Titles    []CorpusTitle
}

type CorpusTitle struct {
	Text string
	Kind string
	Lang string
}

type CorpusStats struct {
	Anime  int `json:"anime"`
	Titles int `json:"titles"`
	Dead   int `json:"dead"`
}

const upsertCorpusAnime = `
INSERT INTO corpus_anime (anime_id, mal_id, anidb_id, kind, episodes, year, season, picture, titles_at)
VALUES (?,?,?,?,?,?,?,?,?)
ON CONFLICT(anime_id) DO UPDATE SET
    mal_id=coalesce(excluded.mal_id, corpus_anime.mal_id),
    anidb_id=coalesce(excluded.anidb_id, corpus_anime.anidb_id),
    kind=coalesce(excluded.kind, corpus_anime.kind),
    episodes=coalesce(excluded.episodes, corpus_anime.episodes),
    year=coalesce(excluded.year, corpus_anime.year),
    season=coalesce(excluded.season, corpus_anime.season),
    picture=coalesce(excluded.picture, corpus_anime.picture),
    titles_at=excluded.titles_at`

const coverFromCorpus = `
UPDATE anime SET cover_url = (SELECT picture FROM corpus_anime c WHERE c.anime_id = anime.id)
WHERE id < 0
  AND EXISTS (SELECT 1 FROM corpus_anime c
              WHERE c.anime_id = anime.id AND coalesce(c.picture, '') <> '' AND c.picture IS NOT anime.cover_url)`

const nameFromCorpus = `
UPDATE anime SET
    title_romaji = (SELECT t.text FROM title t WHERE t.anime_id = anime.id ORDER BY (t.kind != 'primary'), t.id LIMIT 1),
    mal_id = coalesce(anime.mal_id, c.mal_id),
    format = coalesce(anime.format, nullif(upper(c.kind), 'UNKNOWN')),
    episode_count = coalesce(anime.episode_count, c.episodes),
    season_year = coalesce(anime.season_year, c.year)
FROM corpus_anime c
WHERE anime.id < 0 AND anime.title_romaji = 'Unknown' AND c.anime_id = anime.id
  AND EXISTS (SELECT 1 FROM title t WHERE t.anime_id = anime.id)`

const insertTitle = `
INSERT INTO title (anime_id, text, norm, kind, lang) VALUES (?,?,?,?,?)
ON CONFLICT(anime_id, text) DO NOTHING`

func (s *Store) SaveCorpus(ctx context.Context, entries []CorpusEntry) (int, error) {
	if len(entries) == 0 {
		return 0, nil
	}

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()

	animeStmt, err := tx.PrepareContext(ctx, upsertCorpusAnime)
	if err != nil {
		return 0, err
	}
	defer animeStmt.Close()

	titleStmt, err := tx.PrepareContext(ctx, insertTitle)
	if err != nil {
		return 0, err
	}
	defer titleStmt.Close()

	now := time.Now().Unix()
	var written int

	for _, e := range entries {
		if e.AniListID == 0 {
			continue
		}
		if _, err := animeStmt.ExecContext(ctx, e.AniListID,
			zeroToNull(e.MalID), zeroToNull(e.AniDBID), nullable(e.Kind),
			zeroToNull(e.Episodes), zeroToNull(e.Year), nullable(e.Season), nullable(e.Picture), now); err != nil {
			return 0, err
		}

		for _, t := range e.Titles {
			if t.Text == "" {
				continue
			}
			norm := corpus.Normalise(t.Text)
			if norm == "" {
				continue
			}
			if _, err := titleStmt.ExecContext(ctx, e.AniListID, t.Text, norm,
				t.Kind, nullable(t.Lang)); err != nil {
				return 0, err
			}
			written++
		}
	}
	for _, repair := range []string{coverFromCorpus, nameFromCorpus} {
		if _, err := tx.ExecContext(ctx, repair); err != nil {
			return 0, err
		}
	}

	return written, tx.Commit()
}

func (s *Store) MarkSource(ctx context.Context, name string, records int) error {
	_, err := s.w.ExecContext(ctx,
		`INSERT INTO corpus_source (name, refreshed_at, records) VALUES (?,?,?)
		 ON CONFLICT(name) DO UPDATE SET refreshed_at=excluded.refreshed_at, records=excluded.records`,
		name, time.Now().Unix(), records)
	return err
}

func (s *Store) SourceRefreshedAt(ctx context.Context, name string) (time.Time, error) {
	var at int64
	err := s.r.QueryRowContext(ctx,
		`SELECT refreshed_at FROM corpus_source WHERE name = ?`, name).Scan(&at)
	if err == sql.ErrNoRows {
		return time.Time{}, nil
	}
	return time.Unix(at, 0), err
}

func (s *Store) RandomIDs(ctx context.Context, kind string, year, n int) ([]int, error) {
	if n <= 0 || n > 25 {
		n = 5
	}

	rows, err := s.r.QueryContext(ctx, `
		SELECT anime_id FROM corpus_anime
		WHERE (?1 = '' OR upper(kind) = upper(?1))
		  AND (?2 = 0 OR year = ?2)
		ORDER BY random()
		LIMIT ?3`, kind, year, n)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []int
	for rows.Next() {
		var id int
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		out = append(out, id)
	}
	return out, rows.Err()
}

type CorpusRecord struct {
	AnimeID  int      `json:"id"`
	MalID    int      `json:"malId,omitempty"`
	Kind     string   `json:"format,omitempty"`
	Episodes int      `json:"episodes,omitempty"`
	Year     int      `json:"year,omitempty"`
	Season   string   `json:"season,omitempty"`
	Primary  string   `json:"romaji"`
	Titles   []string `json:"titles,omitempty"`
}

func (s *Store) CorpusRecord(ctx context.Context, animeID int) (CorpusRecord, error) {
	var rec CorpusRecord
	var malID, episodes, year *int
	var kind, season *string

	err := s.r.QueryRowContext(ctx, `
		SELECT anime_id, mal_id, kind, episodes, year, season
		FROM corpus_anime WHERE anime_id = ?`, animeID).
		Scan(&rec.AnimeID, &malID, &kind, &episodes, &year, &season)
	if errors.Is(err, sql.ErrNoRows) {
		return CorpusRecord{}, nil
	}
	if err != nil {
		return CorpusRecord{}, err
	}

	rec.MalID = deref(malID)
	rec.Episodes = deref(episodes)
	rec.Year = deref(year)
	rec.Kind = deref(kind)
	rec.Season = deref(season)

	rows, err := s.r.QueryContext(ctx,
		`SELECT text, kind FROM title WHERE anime_id = ? ORDER BY kind = 'primary' DESC`, animeID)
	if err != nil {
		return rec, err
	}
	defer rows.Close()

	for rows.Next() {
		var text, kind string
		if err := rows.Scan(&text, &kind); err != nil {
			return rec, err
		}
		if kind == "primary" && rec.Primary == "" {
			rec.Primary = text
		}
		rec.Titles = append(rec.Titles, text)
	}
	if rec.Primary == "" && len(rec.Titles) > 0 {
		rec.Primary = rec.Titles[0]
	}
	return rec, rows.Err()
}

func (s *Store) CorpusStats(ctx context.Context) (CorpusStats, error) {
	var out CorpusStats
	err := s.r.QueryRowContext(ctx, `
		SELECT (SELECT count(*) FROM corpus_anime),
		       (SELECT count(*) FROM title),
		       (SELECT count(*) FROM dead_anime)`).Scan(&out.Anime, &out.Titles, &out.Dead)
	return out, err
}

func (s *Store) KnownIDs(ctx context.Context) (map[int]struct{}, error) {
	rows, err := s.r.QueryContext(ctx,
		`SELECT anime_id FROM corpus_anime UNION SELECT anime_id FROM dead_anime`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := make(map[int]struct{}, 24000)
	for rows.Next() {
		var id int
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		out[id] = struct{}{}
	}
	return out, rows.Err()
}

func (s *Store) QueueSeasonCheck(ctx context.Context, ids []int) error {
	if len(ids) == 0 {
		return nil
	}
	if at, err := s.SourceRefreshedAt(ctx, "animeapi"); err != nil || at.IsZero() {
		return err
	}
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, id := range ids {
		if _, err := tx.ExecContext(ctx, `INSERT INTO season_check (anime_id) VALUES (?) ON CONFLICT DO NOTHING`, id); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (s *Store) SeasonChecks(ctx context.Context) ([]int, error) {
	rows, err := s.r.QueryContext(ctx, `SELECT anime_id FROM season_check ORDER BY anime_id DESC`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var ids []int
	for rows.Next() {
		var id int
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		ids = append(ids, id)
	}
	return ids, rows.Err()
}

func (s *Store) SeasonChecked(ctx context.Context, ids []int) error {
	if len(ids) == 0 {
		return nil
	}
	args := make([]any, len(ids))
	for i, id := range ids {
		args[i] = id
	}
	_, err := s.w.ExecContext(ctx, `DELETE FROM season_check WHERE anime_id IN (`+placeholders(len(ids))+`)`, args...)
	return err
}

func (s *Store) MarkDead(ctx context.Context, ids []int) error {
	if len(ids) == 0 {
		return nil
	}
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	for _, id := range ids {
		if _, err := tx.ExecContext(ctx,
			`INSERT INTO dead_anime (anime_id) VALUES (?) ON CONFLICT DO NOTHING`, id); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (s *Store) NotInCorpus(ctx context.Context, ids []int) ([]int, error) {
	if len(ids) == 0 {
		return nil, nil
	}
	args := make([]any, len(ids))
	for i, id := range ids {
		args[i] = id
	}
	rows, err := s.r.QueryContext(ctx,
		`SELECT anime_id FROM corpus_anime WHERE anime_id IN (`+placeholders(len(ids))+`)`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	have := make(map[int]bool, len(ids))
	for rows.Next() {
		var id int
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		have[id] = true
	}
	var missing []int
	for _, id := range ids {
		if !have[id] {
			missing = append(missing, id)
		}
	}
	return missing, rows.Err()
}

func (s *Store) Revive(ctx context.Context, ids []int) error {
	if len(ids) == 0 {
		return nil
	}
	args := make([]any, len(ids))
	for i, id := range ids {
		args[i] = id
	}
	_, err := s.w.ExecContext(ctx,
		`DELETE FROM dead_anime WHERE anime_id IN (`+placeholders(len(ids))+`)`, args...)
	return err
}

func (s *Store) BuildIndex(ctx context.Context) (*match.Index, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT c.anime_id, coalesce(c.kind, ''), coalesce(c.episodes, 0), coalesce(c.year, 0),
		       t.text, t.kind
		FROM corpus_anime c
		JOIN title t ON t.anime_id = c.anime_id
		WHERE c.anime_id > 0
		   OR c.anime_id IN (SELECT anime_id FROM list_entry)
		   OR NOT EXISTS (SELECT 1 FROM corpus_anime p
		                  WHERE p.mal_id = c.mal_id AND p.anime_id > 0
		                    AND p.anime_id NOT IN (SELECT anime_id FROM dead_anime))
		ORDER BY c.anime_id, (t.kind != 'primary'), t.id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	ix := match.NewIndex()
	var (
		cur     match.Media
		haveCur bool
	)

	for rows.Next() {
		var (
			id, episodes, year         int
			kind, titleText, titleKind string
		)
		if err := rows.Scan(&id, &kind, &episodes, &year, &titleText, &titleKind); err != nil {
			return nil, err
		}

		if haveCur && cur.ID != id {
			ix.Add(withSeason(cur))
			cur = match.Media{}
		}
		if cur.ID == 0 {
			cur = match.Media{ID: id, Format: kind, Episodes: episodes, Year: year}
		}
		cur.Titles = append(cur.Titles, titleText)
		haveCur = true
	}
	if haveCur && cur.ID != 0 {
		ix.Add(withSeason(cur))
	}
	return ix, rows.Err()
}

func withSeason(m match.Media) match.Media {
	for _, t := range m.Titles {
		if n := parse.SeasonOf(t); n > 0 {
			m.Season = n
			return m
		}
	}
	for _, t := range m.Titles {
		if n, roman := parse.NumeralSeason(t); roman {
			m.Season = n
			return m
		}
	}
	return m
}

func (s *Store) MatchBoosts(ctx context.Context) (map[int]float64, error) {
	rows, err := s.r.QueryContext(ctx, `SELECT anime_id, coalesce(status, '') FROM list_entry`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := make(map[int]float64, 512)
	for rows.Next() {
		var id int
		var status string
		if err := rows.Scan(&id, &status); err != nil {
			return nil, err
		}
		switch status {
		case "CURRENT", "REPEATING":
			out[id] = match.BoostWatching
		case "PLANNING", "PAUSED":
			out[id] = match.BoostPlanned
		default:
			out[id] = match.BoostCompleted
		}
	}
	return out, rows.Err()
}

type SeaDexInfo struct {
	IsBest    bool
	DualAudio bool
	Group     string

	Notes      string
	Comparison []string
	Incomplete bool
}

func (s *Store) SaveSeaDex(ctx context.Context, releases []metadata.SeaDexRelease) (int, error) {
	if len(releases) == 0 {
		return 0, nil
	}

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()

	if _, err := tx.ExecContext(ctx, `DELETE FROM seadex`); err != nil {
		return 0, err
	}

	stmt, err := tx.PrepareContext(ctx, `
		INSERT INTO seadex (anime_id, info_hash, release_group, tracker, is_best, dual_audio, tags, url,
		                    notes, comparison, incomplete, files)
		VALUES (?,?,?,?,?,?,?,?,?,?,?,?)
		ON CONFLICT(anime_id, info_hash, release_group) DO UPDATE SET
		    is_best=max(seadex.is_best, excluded.is_best), dual_audio=max(seadex.dual_audio, excluded.dual_audio),
		    tags=excluded.tags`)
	if err != nil {
		return 0, err
	}
	defer stmt.Close()

	var written int
	for _, r := range releases {
		tags, _ := json.Marshal(r.Tags)
		comparison, files := []byte("[]"), []byte("[]")
		if len(r.Comparison) > 0 {
			comparison, _ = json.Marshal(r.Comparison)
		}
		if len(r.Files) > 0 {
			files, _ = json.Marshal(r.Files)
		}
		if _, err := stmt.ExecContext(ctx, r.AniListID, r.InfoHash, nullable(r.ReleaseGroup),
			nullable(r.Tracker), boolInt(r.IsBest), boolInt(r.DualAudio),
			string(tags), nullable(r.URL), nullable(r.Notes), string(comparison), boolInt(r.Incomplete),
			string(files)); err != nil {
			return 0, err
		}
		written++
	}
	return written, tx.Commit()
}

func (s *Store) SaveGroupTiers(ctx context.Context, tiers []metadata.GroupTier) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.ExecContext(ctx, `DELETE FROM group_tier`); err != nil {
		return err
	}
	stmt, err := tx.PrepareContext(ctx, `INSERT INTO group_tier (kind, level, name, pattern) VALUES (?,?,?,?)`)
	if err != nil {
		return err
	}
	defer stmt.Close()
	for _, t := range tiers {
		if _, err := stmt.ExecContext(ctx, t.Kind, t.Level, t.Name, t.Pattern); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (s *Store) GroupTiers(ctx context.Context) ([]metadata.GroupTier, error) {
	rows, err := s.r.QueryContext(ctx, `SELECT kind, level, name, pattern FROM group_tier`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []metadata.GroupTier
	for rows.Next() {
		var t metadata.GroupTier
		if err := rows.Scan(&t.Kind, &t.Level, &t.Name, &t.Pattern); err != nil {
			return nil, err
		}
		out = append(out, t)
	}
	return out, rows.Err()
}

type SeaDexPick struct {
	InfoHash, Group, Tracker, URL string
	DualAudio, Broken             bool
	Files                         []metadata.SeaDexFile
}

func (s *Store) SeaDexBests(ctx context.Context, animeID int) ([]SeaDexPick, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT info_hash, coalesce(release_group, ''), coalesce(tracker, ''), coalesce(url, ''), dual_audio, files,
		       coalesce(tags, '')
		FROM seadex WHERE anime_id = ? AND is_best = 1 AND info_hash <> ''
		ORDER BY lower(info_hash)`, animeID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []SeaDexPick
	for rows.Next() {
		var p SeaDexPick
		var files, tags string
		if err := rows.Scan(&p.InfoHash, &p.Group, &p.Tracker, &p.URL, &p.DualAudio, &files, &tags); err != nil {
			return nil, err
		}
		json.Unmarshal([]byte(files), &p.Files)
		p.Broken = strings.Contains(strings.ToLower(tags), `"broken"`)
		out = append(out, p)
	}
	return out, rows.Err()
}

type KeptCopy struct {
	AnimeID         int
	EpKey, InfoHash string
	Name, Path      string
	Title           string
	Cover           *string
	Size            int64
}

func (s *Store) KeptCopies(ctx context.Context, animeID int) ([]KeptCopy, error) {
	mode := s.TitleMode(ctx, 0)
	which, args := "f.anime_id IS NOT NULL", []any{WholeTorrent}
	if animeID != 0 {
		which, args = "f.anime_id = ?", append(args, animeID)
	}
	rows, err := s.r.QueryContext(ctx, `
		SELECT DISTINCT f.anime_id, f.ep_key, f.info_hash, coalesce(t.name, ''), coalesce(f.path, ''),
		       coalesce(a.title_romaji, ''), a.title_english, a.cover_url, f.size_bytes
		FROM cache_entry c
		JOIN torrent_file f ON f.info_hash = c.info_hash AND f.selected = 1 AND (c.file_index = f.file_index OR c.file_index = ?)
		JOIN torrent t ON t.info_hash = f.info_hash
		LEFT JOIN anime a ON a.id = f.anime_id
		WHERE c.kept = 1 AND `+which+` AND f.ep_key IS NOT NULL
		ORDER BY f.anime_id, f.ep_key`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []KeptCopy
	for rows.Next() {
		var k KeptCopy
		var romaji string
		var english *string
		if err := rows.Scan(&k.AnimeID, &k.EpKey, &k.InfoHash, &k.Name, &k.Path, &romaji, &english, &k.Cover, &k.Size); err != nil {
			return nil, err
		}
		k.Title = PickTitle(mode, romaji, english)
		out = append(out, k)
	}
	return out, rows.Err()
}

func (s *Store) QueuedPins(ctx context.Context, animeID int) (map[string]string, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT ep_key, lower(info_hash) FROM download_queue
		WHERE anime_id = ? AND state IN ('pending', 'active', 'paused') AND info_hash IS NOT NULL AND info_hash <> ''`, animeID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]string{}
	for rows.Next() {
		var ep, hash string
		if err := rows.Scan(&ep, &hash); err != nil {
			return nil, err
		}
		out[ep] = hash
	}
	return out, rows.Err()
}

func (s *Store) BestGroups(ctx context.Context, animeID int) ([]string, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT DISTINCT release_group FROM seadex
		WHERE anime_id = ? AND is_best = 1 AND release_group IS NOT NULL AND release_group <> ''`,
		animeID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []string
	for rows.Next() {
		var g string
		if err := rows.Scan(&g); err != nil {
			return nil, err
		}
		out = append(out, g)
	}
	return out, rows.Err()
}

func (s *Store) SeaDexListed(ctx context.Context, animeID int, hash string) bool {
	if hash == "" {
		return false
	}
	var one int
	err := s.r.QueryRowContext(ctx, `
		SELECT 1 FROM seadex WHERE anime_id = ? AND lower(info_hash) = lower(?) LIMIT 1`, animeID, hash).Scan(&one)
	return err == nil
}

func (s *Store) SeaDexFor(ctx context.Context, animeID int) (byHash, byGroup map[string]SeaDexInfo, err error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT info_hash, coalesce(release_group, ''), is_best, dual_audio, coalesce(notes, ''), comparison, incomplete
		FROM seadex WHERE anime_id = ?`, animeID)
	if err != nil {
		return nil, nil, err
	}
	defer rows.Close()

	byHash = map[string]SeaDexInfo{}
	byGroup = map[string]SeaDexInfo{}

	for rows.Next() {
		var hash, group, notes, comparison string
		var best, dual, incomplete int
		if err := rows.Scan(&hash, &group, &best, &dual, &notes, &comparison, &incomplete); err != nil {
			return nil, nil, err
		}
		info := SeaDexInfo{IsBest: best == 1, DualAudio: dual == 1, Group: group, Notes: notes, Incomplete: incomplete == 1}
		json.Unmarshal([]byte(comparison), &info.Comparison)
		if hash != "" {
			byHash[strings.ToLower(hash)] = info
		}
		if group != "" {
			existing, seen := byGroup[strings.ToLower(group)]
			if !seen || (!existing.IsBest && info.IsBest) {
				byGroup[strings.ToLower(group)] = info
			}
		}
	}
	return byHash, byGroup, rows.Err()
}

func zeroToNull(v int) any {
	if v == 0 {
		return nil
	}
	return v
}
