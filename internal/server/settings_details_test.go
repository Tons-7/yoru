package server

import (
	"errors"
	"net/http"
	"strings"
	"testing"
	"time"
)

func TestAcceptedDevicesSayWhenTheyWereLastUsed(t *testing.T) {
	h := approvalHarness(t, approvalOnce)
	d := newDevice(t, h)
	d.get("/?token=s3cret", true)
	waiting := h.devices(t)[0]
	if _, told := waiting["seenAt"]; told {
		t.Errorf("a device that waits was used at %v", waiting["seenAt"])
	}
	id := waiting["id"].(string)
	h.host(t, "POST", "/api/access/devices/"+id, `{"status":"approved"}`)
	if got, told := h.devices(t)[0]["seenAt"]; told {
		t.Errorf("a device accepted while it is off was used at %v", got)
	}

	before := time.Now().Add(-3 * time.Hour)
	h.server.approvals.mu.Lock()
	h.server.approvals.used[id] = before
	h.server.approvals.mu.Unlock()
	if got := h.devices(t)[0]["seenAt"]; got != float64(before.Unix()) {
		t.Errorf("last used at %v, want %d", got, before.Unix())
	}

	if res := d.get("/api/health", false); res.StatusCode != http.StatusOK {
		t.Fatalf("accepted: %d", res.StatusCode)
	}
	if got, _ := h.devices(t)[0]["seenAt"].(float64); time.Since(time.Unix(int64(got), 0)) > time.Minute {
		t.Errorf("last used at %v after a visit just now", got)
	}

	h.server.approvals.mu.Lock()
	delete(h.server.approvals.used, id)
	h.server.approvals.mu.Unlock()
	if got, told := h.devices(t)[0]["seenAt"]; told {
		t.Errorf("a device not seen since the start was used at %v", got)
	}

	h.host(t, "POST", "/api/access/approval", `{"mode":"off"}`)
	d.get("/api/health", false)
	if got, told := h.devices(t)[0]["seenAt"]; told {
		t.Errorf("last used at %v while nothing keeps track", got)
	}
}

func TestAFullBackupWithoutRoomSaysSo(t *testing.T) {
	h, dir, _ := restoreHarness(t)
	was := backupSpace
	t.Cleanup(func() { backupSpace = was })
	size, err := h.store.SnapshotSize(t.Context())
	if err != nil || size <= 0 {
		t.Fatalf("size = %d, %v", size, err)
	}

	for name, c := range map[string]struct {
		free, total int64
		err         error
		want        int
	}{
		"too little":       {size - 1, 1 << 40, nil, http.StatusInsufficientStorage},
		"just enough":      {size, 1 << 40, nil, http.StatusOK},
		"a silent drive":   {0, 0, nil, http.StatusOK},
		"an unknown drive": {0, 0, errors.New("gone"), http.StatusOK},
	} {
		backupSpace = func(asked string) (int64, int64, string, error) {
			if asked != dir {
				t.Errorf("%s: asked about %q, want %q", name, asked, dir)
			}
			return c.free, c.total, "C:", c.err
		}
		code, body := h.call(t, "GET", "/api/backup/full?check=1", "")
		if code != c.want {
			t.Errorf("%s: check answered %d %v, want %d", name, code, body, c.want)
		}
		if why, _ := body["error"].(string); (c.want != http.StatusOK) != strings.Contains(why, "MB free there") {
			t.Errorf("%s: %q", name, why)
		}
		if code, _, _ := h.fetch(t, "GET", "/api/backup/full"); code != c.want {
			t.Errorf("%s: the backup answered %d, want %d", name, code, c.want)
		}
		if left := leftovers(t, dir); len(left) != 0 {
			t.Errorf("%s left behind: %v", name, left)
		}
	}
}
