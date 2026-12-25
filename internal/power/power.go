package power

import (
	"bytes"
	"fmt"
	"log/slog"
	"os/exec"
	"strings"
	"sync"
	"time"
)

type Keeper struct {
	mu      sync.Mutex
	release func()
	why     string
	refused string
	failed  error
	log     *slog.Logger
	hold    func(why string) (func(), error)
	lacks   func() bool
}

func New(log *slog.Logger) *Keeper { return &Keeper{log: log, hold: hold, lacks: lacksTool} }

func (k *Keeper) Set(why string) {
	k.mu.Lock()
	defer k.mu.Unlock()
	switch {
	case why != "" && (why == k.why || why == k.refused):
		return
	case why == "" && k.release == nil:
		k.failed, k.refused = nil, ""
		return
	case why == "":
		k.release()
		k.release, k.why, k.refused = nil, "", ""
		k.log.Info("this computer may sleep again")
		return
	case k.failed != nil:
		return
	}
	release, err := k.hold(why)
	if err != nil {
		k.refused = why
		if k.release == nil {
			k.failed = err
		}
		k.log.Warn("keep this computer awake", "while", why, "err", err)
		return
	}
	if k.release != nil {
		k.release()
	}
	k.release, k.why, k.refused = release, why, ""
	k.log.Info("keeping this computer awake", "while", why)
}

func (k *Keeper) Problem() string {
	k.mu.Lock()
	defer k.mu.Unlock()
	if k.failed == nil && !k.lacks() {
		return ""
	}
	return "turn off sleep in the system's power settings instead."
}

const settles = time.Second

func startLasting(cmd *exec.Cmd, settle time.Duration) error {
	var said bytes.Buffer
	cmd.Stderr, cmd.WaitDelay = &said, time.Second
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("%s: %w", cmd.Path, err)
	}
	ended := make(chan error, 1)
	go func() { ended <- cmd.Wait() }()
	select {
	case err := <-ended:
		return fmt.Errorf("%s ended at once: %s (%v)", cmd.Path, strings.TrimSpace(said.String()), err)
	case <-time.After(settle):
		return nil
	}
}

func (k *Keeper) Awake() (bool, string) {
	k.mu.Lock()
	defer k.mu.Unlock()
	return k.release != nil, k.why
}
