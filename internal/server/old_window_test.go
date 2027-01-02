package server

import (
	"encoding/binary"
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"testing"

	"yoru/internal/config"
)

func TestTheAppTakesOverWhatTheOldWindowKept(t *testing.T) {
	folder := t.TempDir()
	h := newHarness(t, config.Config{}.WithDataDir(folder), nil)
	dir := filepath.Join(folder, "window", "Default", "Local Storage", "leveldb")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	batch := binary.LittleEndian.AppendUint32(binary.LittleEndian.AppendUint64(nil, 1), 3)
	for _, key := range []string{"yoru.keys", "yoru.token", "yoru.episodes.newest.21"} {
		batch = append(batch, 1)
		for _, part := range []string{"_http://127.0.0.1:4321\x00\x01" + key, "\x01mine"} {
			batch = append(binary.AppendUvarint(batch, uint64(len(part))), part...)
		}
	}
	record := append(binary.LittleEndian.AppendUint16(make([]byte, 4), uint16(len(batch))), 1)
	if err := os.WriteFile(filepath.Join(dir, "000003.log"), append(record, batch...), 0o600); err != nil {
		t.Fatal(err)
	}
	rec := h.host(t, "GET", "/api/old-window", "")
	var told struct {
		Values  map[string]string
		Problem bool
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &told); err != nil || rec.Code != http.StatusOK || told.Problem {
		t.Fatalf("%d %s %v", rec.Code, rec.Body, err)
	}
	if len(told.Values) != 2 || told.Values["yoru.keys"] != "mine" || told.Values["yoru.episodes.newest.21"] != "mine" {
		t.Errorf("handed over %v", told.Values)
	}
	if rec := h.raw("192.168.1.20:5555", "/api/old-window"); rec.Code == http.StatusOK {
		t.Error("another device read what this PC's window kept")
	}
}
