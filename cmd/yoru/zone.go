package main

import (
	"log/slog"
	"time"
)

func followZone(system, name string, log *slog.Logger) {
	if system != "android" || name == "" {
		return
	}
	place, err := time.LoadLocation(name)
	if err != nil {
		log.Warn("this time zone is unknown; times are in UTC", "zone", name, "err", err)
		return
	}
	time.Local = place
}
