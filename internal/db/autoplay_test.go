package db

import "testing"

func autoPlay(t *testing.T, conn *DB) string {
	t.Helper()
	var value string
	if err := conn.R.QueryRow(`SELECT value FROM setting WHERE key = 'playback.autoplay'`).Scan(&value); err != nil {
		t.Fatal(err)
	}
	return value
}

func TestAutoPlayIsOnOnlyInANewYoru(t *testing.T) {
	fresh := open(t)
	if err := fresh.Migrate(); err != nil {
		t.Fatal(err)
	}
	if got := autoPlay(t, fresh); got != "true" {
		t.Errorf("a new Yoru has auto play %q, want it on", got)
	}
	if _, err := fresh.W.Exec(`UPDATE setting SET value = 'false' WHERE key = 'playback.autoplay'`); err != nil {
		t.Fatal(err)
	}
	if err := fresh.Migrate(); err != nil {
		t.Fatal(err)
	}
	if got := autoPlay(t, fresh); got != "false" {
		t.Errorf("the next start changed auto play to %q", got)
	}
}

func TestAnUpdateLeavesAutoPlayAlone(t *testing.T) {
	for name, one := range map[string]struct{ change, want string }{
		"never touched": {`SELECT 1`, "false"},
		"turned on":     {`UPDATE setting SET value = 'true' WHERE key = 'playback.autoplay'`, "true"},
		"turned off":    {`UPDATE setting SET value = 'false' WHERE key = 'playback.autoplay'`, "false"},
		"put back":      {`UPDATE setting SET value = '' WHERE key = 'playback.autoplay'`, "false"},
		"no row":        {`DELETE FROM setting WHERE key = 'playback.autoplay'`, "false"},
	} {
		t.Run(name, func(t *testing.T) {
			conn := open(t)
			if err := conn.MigrateTo(68); err != nil {
				t.Fatal(err)
			}
			if _, err := conn.W.Exec(one.change); err != nil {
				t.Fatal(err)
			}
			if err := conn.Migrate(); err != nil {
				t.Fatal(err)
			}
			if got := autoPlay(t, conn); got != one.want {
				t.Errorf("auto play is %q after the update, want %q", got, one.want)
			}
		})
	}
}
