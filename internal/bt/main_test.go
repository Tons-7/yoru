package bt

import (
	"log"
	"os"
	"testing"

	analog "github.com/anacrolix/log"
)

func init() {
	log.SetFlags(log.LstdFlags | log.Lshortfile)
	analog.DefaultTimeFormatter = analog.TimeFormatSecondsSinceInit
}

func TestMain(m *testing.M) {
	code := m.Run()
	os.Exit(code)
}
