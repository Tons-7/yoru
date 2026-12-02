package bencode

import (
	"bytes"
	"runtime"
	"strings"
	"testing"

	"github.com/stretchr/testify/require"
)

func TestBoolsFromInts(t *testing.T) {
	for in, want := range map[string]bool{"i0e": false, "i1e": true, "i7e": true, "i-1e": true} {
		var b bool
		require.NoError(t, Unmarshal([]byte(in), &b), in)
		require.Equal(t, want, b, in)
	}
	for _, in := range []string{"ie", "i-e", "ixe"} {
		require.Error(t, Unmarshal([]byte(in), new(bool)), in)
	}
}

func TestRawValuesKeepTheStringLimit(t *testing.T) {
	decode := func(s string) error {
		d := NewDecoder(strings.NewReader(s))
		d.MaxStrLen = 8
		var raw Bytes
		return d.Decode(&raw)
	}
	require.NoError(t, decode("l8:abcdefghe"))
	require.Error(t, decode("l9:abcdefghie"))
}

func TestHugeStringIsNotAllocatedUpFront(t *testing.T) {
	var before, after runtime.MemStats
	runtime.ReadMemStats(&before)
	for _, v := range []any{new(string), new([]byte), new(any)} {
		d := NewDecoder(bytes.NewReader([]byte("100000000:short")))
		d.MaxStrLen = 1 << 30
		require.Error(t, d.Decode(v))
	}
	runtime.ReadMemStats(&after)
	require.Less(t, after.TotalAlloc-before.TotalAlloc, uint64(64<<20))
}
