package db

import (
	"database/sql"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
)

var subtitleFile = regexp.MustCompile(`^-?\d+-\d+\.json$`)

func PackSubtitles(backup, dir string) error {
	files, err := os.ReadDir(dir)
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	conn, err := sql.Open("sqlite", backup+"?_pragma=journal_mode(MEMORY)")
	if err != nil {
		return err
	}
	defer conn.Close()
	if _, err := conn.Exec(`CREATE TABLE IF NOT EXISTS backup_subtitle (name TEXT PRIMARY KEY, body BLOB NOT NULL)`); err != nil {
		return err
	}
	for _, f := range files {
		if !subtitleFile.MatchString(f.Name()) {
			continue
		}
		body, err := os.ReadFile(filepath.Join(dir, f.Name()))
		if errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err != nil {
			return err
		}
		if _, err := conn.Exec(`INSERT OR REPLACE INTO backup_subtitle (name, body) VALUES (?, ?)`, f.Name(), body); err != nil {
			return err
		}
	}
	return conn.Close()
}

func (d *DB) UnpackSubtitles(dir string) error {
	var packed int
	if err := d.R.QueryRow(`SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'backup_subtitle'`).Scan(&packed); err != nil || packed == 0 {
		return err
	}
	if err := d.writeSubtitles(dir); err != nil {
		return err
	}
	_, err := d.W.Exec(`DROP TABLE backup_subtitle`)
	return err
}

func (d *DB) writeSubtitles(dir string) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	rows, err := d.R.Query(`SELECT name, body FROM backup_subtitle`)
	if err != nil {
		return err
	}
	defer rows.Close()
	for rows.Next() {
		var name string
		var body []byte
		if err := rows.Scan(&name, &body); err != nil {
			return err
		}
		path := filepath.Join(dir, name)
		if _, err := os.Lstat(path); !subtitleFile.MatchString(name) || err == nil {
			continue
		}
		tmp := path + ".tmp"
		if err := os.WriteFile(tmp, body, 0o600); err != nil {
			os.Remove(tmp)
			return err
		}
		if err := os.Rename(tmp, path); err != nil {
			os.Remove(tmp)
			return err
		}
	}
	return rows.Err()
}
