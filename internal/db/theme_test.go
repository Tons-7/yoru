package db

import "testing"

func theme(t *testing.T, conn *DB) string {
	t.Helper()
	var value string
	if err := conn.R.QueryRow(`SELECT value FROM setting WHERE key = 'display.theme'`).Scan(&value); err != nil {
		t.Fatal(err)
	}
	return value
}

func TestANewYoruIsMoonBlue(t *testing.T) {
	fresh := open(t)
	if err := fresh.Migrate(); err != nil {
		t.Fatal(err)
	}
	if got := theme(t, fresh); got != "moon" {
		t.Errorf("a new Yoru wears %q, want moon", got)
	}
	if got := autoPlay(t, fresh); got != "true" {
		t.Errorf("a new Yoru has auto play %q, want it on", got)
	}
}

func TestAnUpdateKeepsTheTheme(t *testing.T) {
	for name, one := range map[string]struct{ change, want string }{
		"never touched": {`SELECT 1`, "blurple"},
		"put back":      {`INSERT INTO setting (key, value) VALUES ('display.theme', '')`, "blurple"},
		"picked":        {`INSERT INTO setting (key, value) VALUES ('display.theme', 'sakura')`, "sakura"},
	} {
		t.Run(name, func(t *testing.T) {
			conn := open(t)
			if err := conn.MigrateTo(71); err != nil {
				t.Fatal(err)
			}
			if _, err := conn.W.Exec(one.change); err != nil {
				t.Fatal(err)
			}
			if err := conn.Migrate(); err != nil {
				t.Fatal(err)
			}
			if got := theme(t, conn); got != one.want {
				t.Errorf("the theme is %q after the update, want %q", got, one.want)
			}
		})
	}
}
