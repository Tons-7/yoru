package library

import (
	"errors"
	"fmt"
	"path/filepath"

	"yoru/internal/config"
	"yoru/internal/torrent"
)

var (
	errNoPeers   = errors.New("no peers answered")
	errStalled   = errors.New("stalled")
	errNotInside = errors.New("the episode is not in the release")
	errTooLarge  = errors.New("the episode's file is larger than the automatic size limit")
	errDisk      = errors.New("the download could not be written to disk")
)

type undelivered struct {
	message string
	cause   error
	disk    bool
}

func (e *undelivered) Error() string { return e.message }

func (e *undelivered) Unwrap() error { return e.cause }

const manyListed = 50

func notDelivered(episode int, picked bool, causes []error, listed int) error {
	var last error
	counts := map[error]int{}
	for _, err := range causes {
		if errors.Is(err, torrent.ErrUnavailable) {
			return err
		}
		last = err
		for _, kind := range []error{errDisk, errStalled, errNoPeers, torrent.ErrNoFileList, errNotInside, errTooLarge} {
			if errors.Is(err, kind) {
				counts[kind]++
			}
		}
	}
	what, other := fmt.Sprintf("episode %d", episode), "try again later, or pick a release by hand"
	if picked {
		what, other = "that release", "try again later, or pick another one"
	}
	out := &undelivered{cause: last, disk: counts[errDisk] > 0}
	switch {
	case counts[errDisk] > 0:
		out.message = fmt.Sprintf("the download drive can't be written to, so episode %d can't be loaded: check that it is connected and has room", episode)
	case counts[errTooLarge] > 0 && counts[errTooLarge]+counts[errNotInside] == len(causes):
		out.message = tooLargeInPack(episode)
	case counts[errNotInside] == len(causes) && picked:
		out.message = fmt.Sprintf("that release does not hold episode %d: pick another one", episode)
	case counts[errNotInside] == len(causes):
		out.message = fmt.Sprintf("none of the releases found holds episode %d: %s", episode, other)
	case counts[errStalled] > 0:
		out.message = fmt.Sprintf("the people sharing %s are sending nothing right now: %s", what, other)
	case len(causes) > 1 && listed >= manyListed && counts[errNoPeers]+counts[torrent.ErrNoFileList] == len(causes):
		out.message = fmt.Sprintf("none of the %d people listed for %s answered. This network may block torrents: try another network or a VPN, or try again later", listed, what)
	case counts[errNoPeers]+counts[torrent.ErrNoFileList]+counts[errNotInside] == len(causes):
		out.message = fmt.Sprintf("nobody is sharing %s right now: %s", what, other)
	default:
		out.message = fmt.Sprintf("%s could not be started: %s", what, other)
	}
	return out
}

const fullBelow = 512 << 20

func namingDrive(err error, dir string, episode int) error {
	out, ok := errors.AsType[*undelivered](err)
	if !ok || !out.disk {
		return err
	}
	if free, _, ferr := freeSpace(dir); ferr != nil || free >= fullBelow {
		return err
	}
	where := "the drive with the episodes"
	if config.OnPhone {
		where = "this device's storage"
	} else if drive := filepath.VolumeName(dir); drive != "" {
		where = "drive " + drive + " on the PC"
	}
	out.message = fmt.Sprintf("%s is full, so episode %d can't be loaded: free some space, then try again", where, episode)
	return out
}

func tooLargeInPack(episode int) string {
	return fmt.Sprintf("episode %d is only in a season pack, and its file is larger than the automatic size limit: "+
		"pick it by hand or change the limit", episode)
}

func writeProblem(s torrent.Stats) error {
	switch {
	case s.Warning != "":
		return fmt.Errorf("%w: %s", errDisk, s.Warning)
	case s.Error != "":
		return errors.New(s.Error)
	}
	return nil
}
