package library

import (
	"yoru/internal/store"
)

type standing struct {
	Status   string
	Progress int
	Score    int
	Repeat   int
	Undone   int
	Updated  int64
}

func (a standing) same(b standing) bool {
	return a.Status == b.Status && a.Progress == b.Progress && a.Score == b.Score && a.Repeat == b.Repeat
}

func standingOf(d store.DirtyEntry) standing {
	return standing{Status: d.Status, Progress: d.Progress, Score: d.Score, Repeat: d.Repeat, Undone: d.Undone, Updated: d.Changed}
}

func toldOf(e store.TrackerEntry) standing {
	return standing{Status: e.Status, Progress: e.Progress, Score: e.Score, Repeat: e.Repeat}
}

func settle(local, last standing, met bool, remote standing) standing {
	if remote.Status == "" {
		remote.Status = local.Status
	}
	out := local
	switch {
	case met && remote.Status == last.Status && remote.Progress == last.Progress:
	case met && local.Status == last.Status && local.Progress == last.Progress:
		out.Status, out.Progress = remote.Status, remote.Progress
	default:
		out.Status, out.Progress = further(local, last, met, remote)
	}
	switch {
	case met && local.Score != last.Score:
	case met, local.Score == 0, remote.Score > 0 && remote.Updated > local.Updated:
		out.Score = remote.Score
	}
	out.Repeat = rewatches(local, last, met, remote)
	return out
}

func rewatches(local, last standing, met bool, remote standing) int {
	known := met && last.Repeat >= 0
	switch {
	case known && remote.Repeat == last.Repeat, met && !known && remote.Repeat == local.Undone:
		return local.Repeat
	case known && remote.Repeat < last.Repeat && local.Repeat >= last.Repeat:
		return remote.Repeat + local.Repeat - last.Repeat
	}
	return max(local.Repeat, remote.Repeat)
}

func countToSend(here, there, undone int) (count int, lower bool, holds int) {
	switch {
	case here > there:
		return here, false, here
	case here < there && there == undone && here == undone-1:
		return here, true, here
	}
	return 0, false, there
}

func further(local, last standing, met bool, remote standing) (string, int) {
	most, newer := max(local.Progress, remote.Progress), remote.Updated > local.Updated
	switch {
	case local.Status == "REPEATING" && remote.Status == "COMPLETED":
		if met && last.Status == "REPEATING" {
			return remote.Status, remote.Progress
		}
		return local.Status, local.Progress
	case local.Status == "REPEATING":
		return local.Status, most
	case local.Status == "COMPLETED" && remote.Status == "REPEATING" && newer:
		return remote.Status, remote.Progress
	case local.Status == "COMPLETED":
		return local.Status, most
	case remote.Status == "COMPLETED":
		return remote.Status, most
	case local.Status == "" || local.Status == "PLANNING":
		return remote.Status, most
	case remote.Status == "PLANNING":
		return local.Status, most
	case local.Status == "CURRENT" && (remote.Status == "REPEATING" || remote.Progress > local.Progress), newer:
		return remote.Status, most
	}
	return local.Status, most
}
