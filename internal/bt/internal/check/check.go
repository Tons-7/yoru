package check

import (
	"flag"
	"sync"
)

var Enabled = sync.OnceValue(func() bool { return flag.Lookup("test.v") != nil })
