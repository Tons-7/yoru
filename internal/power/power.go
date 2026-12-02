package power

import (
	"log/slog"
	"sync"
)

type Keeper struct {
	mu      sync.Mutex
	release func()
	why     string
	refused string
	failed  error
	log     *slog.Logger
	hold    func(why string) (func(), error)
}

func New(log *slog.Logger) *Keeper { return &Keeper{log: log, hold: hold} }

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
	if k.failed == nil {
		return ""
	}
	return k.failed.Error()
}

func (k *Keeper) Awake() (bool, string) {
	k.mu.Lock()
	defer k.mu.Unlock()
	return k.release != nil, k.why
}
