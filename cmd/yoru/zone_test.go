package main

import (
	"log/slog"
	"testing"
	"time"
)

func TestOnlyAndroidTakesItsTimeZoneFromTheApp(t *testing.T) {
	before := time.Local
	t.Cleanup(func() { time.Local = before })
	log := slog.New(slog.DiscardHandler)
	for _, system := range []string{"windows", "darwin", "linux"} {
		followZone(system, "Asia/Tokyo", log)
	}
	followZone("android", "", log)
	followZone("android", "Nowhere/Else", log)
	if time.Local != before {
		t.Fatalf("local time became %s", time.Local)
	}
	followZone("android", "Asia/Tokyo", log)
	if _, offset := time.Now().Zone(); offset != 9*3600 {
		t.Errorf("offset %d, want nine hours", offset)
	}
}
