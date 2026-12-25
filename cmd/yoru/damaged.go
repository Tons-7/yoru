package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"path/filepath"

	"yoru/internal/db"
)

const damagedTitle = "Yoru's data is damaged"

var errLeftDamaged = errors.New("the damaged database was left as it is")

type opened struct {
	conn         *db.DB
	copied, anew bool
}

func openDatabase(path string) (*db.DB, error) {
	conn, err := db.Open(path)
	if err != nil {
		return nil, err
	}
	if err := conn.Migrate(); err != nil {
		conn.Close()
		return nil, err
	}
	return conn, nil
}

func openOrRecover(ctx context.Context, path, downloads string, ask func(ctx context.Context, title, text, yes, no string) (chose, asked bool), log *slog.Logger) (opened, error) {
	conn, err := openDatabase(path)
	if err == nil || !db.Damaged(path, err) {
		return opened{conn: conn}, err
	}
	good := db.LastGoodCopy(path, downloads)
	log.Error("the database is damaged", "path", path, "good_copy", good.Path, "err", err)

	dir, date := filepath.Dir(path), good.At.Format("2 January 2006, 15:04")
	question := "Yoru can't open your history and settings, and found no good copy on this computer. Start with an empty Yoru?\n\n" +
		"If you have a backup file, you can restore it in the setup guide."
	choice := "Start with an empty Yoru"
	alone := fmt.Sprintf("Yoru can't open your history and settings in %s, and found no good copy on this computer. "+
		"Start Yoru with its window to start empty or restore a backup file.", dir)
	if good.Path != "" {
		question = fmt.Sprintf("Yoru can't open your history and settings. Use the last good copy, from %s?\n\nAnything newer will be missing.", date)
		choice = "Use that copy"
		alone = fmt.Sprintf("Yoru can't open your history and settings in %s. The last good copy is %s, from %s. "+
			"Start Yoru with its window to use it.", dir, good.Path, date)
	}
	yes, asked := ask(ctx, damagedTitle, question+fmt.Sprintf("\n\nThe damaged file is kept in %s.", dir), choice, "Close Yoru, change nothing")
	if !asked {
		return opened{}, told{title: damagedTitle, words: alone, cause: err}
	}
	if !yes {
		return opened{}, errLeftDamaged
	}

	aside := ""
	if good.Path != "" {
		aside, err = db.ReplaceDamaged(path, good.Path)
	} else {
		aside, err = db.SetDamagedAside(path)
	}
	if err != nil {
		return opened{}, told{title: damagedTitle, cause: err,
			words: fmt.Sprintf("Yoru couldn't change the files in %s. Check that its drive has room, then start Yoru again.", dir)}
	}
	log.Warn("the damaged database was set aside", "kept", aside, "copy_used", good.Path)
	conn, err = openDatabase(path)
	return opened{conn: conn, copied: good.Path != "", anew: good.Path == ""}, err
}
