package engine

import (
	"errors"
	"reflect"
	"sync"
	"testing"
	"time"
)

func stopped(en *entry, flag string) bool {
	v := reflect.ValueOf(en.t).Elem().FieldByName(flag)
	if v.Kind() == reflect.Struct {
		return v.FieldByName("state").FieldByName("v").Uint() != 0
	}
	return v.Bool()
}

func together(fs ...func()) {
	var wg sync.WaitGroup
	for _, f := range fs {
		wg.Go(f)
	}
	wg.Wait()
}

func TestCrossingChangesEndInOneState(t *testing.T) {
	f := newFixture(t, slowSeed)
	en := f.add(t, 0)
	pause := func(on bool) func() {
		return func() {
			f.engine.mu.Lock()
			en.paused = on
			f.engine.mu.Unlock()
			f.engine.apply(en)
		}
	}
	wrong := map[string]int{}
	for range 3000 {
		together(pause(true), pause(false))
		f.engine.mu.Lock()
		paused, quiet := en.paused, en.quiet
		f.engine.mu.Unlock()
		if stopped(en, "dataDownloadDisallowed") != paused {
			wrong["paused"]++
		}
		if stopped(en, "dataUploadDisallowed") != quiet {
			wrong["quiet"]++
		}

		pause(false)()
		together(pause(false), func() { f.engine.writeFailed(en, errors.New("disk full")) })
		f.engine.mu.Lock()
		failed := en.writeErr != ""
		f.engine.mu.Unlock()
		if stopped(en, "dataDownloadDisallowed") != failed {
			wrong["resumed after a disk error"]++
		}
		f.engine.retryWrites(en, time.Now().Add(writeRetry))
	}
	if len(wrong) > 0 {
		t.Errorf("switches that ended against what the download says, of 3000 tries: %v", wrong)
	}
}
