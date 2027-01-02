package oldwindow

import (
	"encoding/binary"
	"maps"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/klauspost/compress/snappy"
)

const origin = "_http://127.0.0.1:7777\x00"

type row struct {
	key, value string
	gone       bool
}

func plain(text string) string { return "\x01" + text }

func (r row) in(buf []byte) []byte {
	if r.gone {
		buf = append(buf, 0)
	} else {
		buf = append(buf, 1)
	}
	buf = append(binary.AppendUvarint(buf, uint64(len(r.key))), r.key...)
	if !r.gone {
		buf = append(binary.AppendUvarint(buf, uint64(len(r.value))), r.value...)
	}
	return buf
}

func logOf(order uint64, rows ...row) []byte {
	batch := binary.LittleEndian.AppendUint64(nil, order)
	batch = binary.LittleEndian.AppendUint32(batch, uint32(len(rows)))
	for _, row := range rows {
		batch = row.in(batch)
	}
	var out []byte
	for first := true; first || len(batch) > 0; first = false {
		room := block - len(out)%block
		if room < recordHead {
			out = append(out, make([]byte, room)...)
			room = block
		}
		part := batch[:min(len(batch), room-recordHead)]
		batch = batch[len(part):]
		kind := byte(3)
		switch {
		case first && len(batch) == 0:
			kind = 1
		case first:
			kind = 2
		case len(batch) == 0:
			kind = 4
		}
		out = append(out, 0, 0, 0, 0)
		out = append(binary.LittleEndian.AppendUint16(out, uint16(len(part))), kind)
		out = append(out, part...)
	}
	return out
}

func rowsOf(keys, values []string) []byte {
	var out []byte
	before := ""
	for i, key := range keys {
		shared := 0
		for shared < min(len(before), len(key)) && before[shared] == key[shared] {
			shared++
		}
		out = binary.AppendUvarint(out, uint64(shared))
		out = binary.AppendUvarint(out, uint64(len(key)-shared))
		out = binary.AppendUvarint(out, uint64(len(values[i])))
		out = append(append(out, key[shared:]...), values[i]...)
		before = key
	}
	out = binary.LittleEndian.AppendUint32(out, 0)
	return binary.LittleEndian.AppendUint32(out, 1)
}

func tableOf(order uint64, packed bool, keys, values []string) []byte {
	inside := make([]string, len(keys))
	for i, key := range keys {
		inside[i] = key + string(binary.LittleEndian.AppendUint64(nil, (order+uint64(i))<<8|1))
	}
	var out []byte
	put := func(part []byte) []byte {
		kind := byte(0)
		if packed {
			part, kind = snappy.Encode(nil, part), 1
		}
		at := binary.AppendUvarint(binary.AppendUvarint(nil, uint64(len(out))), uint64(len(part)))
		out = append(append(out, part...), kind, 0, 0, 0, 0)
		return at
	}
	rows := put(rowsOf(inside, values))
	index := put(rowsOf([]string{"z"}, []string{string(rows)}))
	end := append(append([]byte{0, 0}, index...), make([]byte, footer)...)[:footer-8]
	return binary.LittleEndian.AppendUint64(append(out, end...), tableMagic)
}

func profileOf(t *testing.T, files map[string][]byte) string {
	t.Helper()
	profile := t.TempDir()
	dir := filepath.Join(profile, "Default", "Local Storage", "leveldb")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for name, data := range files {
		if err := os.WriteFile(filepath.Join(dir, name), data, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	return profile
}

func TestWhatTheOldWindowKeptIsRead(t *testing.T) {
	long := strings.Repeat("x", 3*block)
	keys := []string{origin + plain("other"), origin + plain("yoru.keys"), origin + plain("yoru.smooth"), origin + plain("yoru.volume")}
	values := []string{plain("no"), plain(`{"keys":{}}`), plain("on"), plain("old")}
	files := map[string][]byte{
		"000005.ldb": tableOf(10, true, keys, values),
		"000006.ldb": tableOf(2, false, keys[1:2], []string{plain("older")}),
		"000007.log": logOf(50,
			row{key: origin + plain("yoru.volume"), value: plain("new")},
			row{key: origin + plain("yoru.smooth"), gone: true},
			row{key: origin + plain("yoru.long"), value: plain(long)},
			row{key: origin + plain("yoru.name"), value: "\x00\xe5\x65\x2c\x67"},
			row{key: "META:http://127.0.0.1:7777", value: "yoru."},
		),
		"CURRENT": []byte("MANIFEST-000001\n"),
	}
	got, err := Read(profileOf(t, files), "yoru.")
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]string{"yoru.keys": `{"keys":{}}`, "yoru.volume": "new", "yoru.long": long, "yoru.name": "日本"}
	if !maps.Equal(got, want) {
		t.Errorf("read %d values: %.200v", len(got), got)
	}
}

func TestTheNewestAddressWins(t *testing.T) {
	files := map[string][]byte{"000003.log": append(
		logOf(1, row{key: "_http://127.0.0.1:1\x00" + plain("yoru.a"), value: plain("first")}),
		logOf(9, row{key: "_http://127.0.0.1:2\x00" + plain("yoru.a"), value: plain("last")})...,
	)}
	if got, err := Read(profileOf(t, files), "yoru."); err != nil || got["yoru.a"] != "last" {
		t.Errorf("got %v, %v", got, err)
	}
}

func TestNoOldWindowIsNoTrouble(t *testing.T) {
	if got, err := Read(t.TempDir(), "yoru."); err != nil || len(got) != 0 {
		t.Errorf("got %v, %v", got, err)
	}
}

func TestBrokenFilesAreSaidAndNeverPanic(t *testing.T) {
	good := tableOf(1, true, []string{origin + plain("yoru.a")}, []string{plain("b")})
	if _, err := Read(profileOf(t, map[string][]byte{"1.ldb": good[:len(good)/2]}), "yoru."); err == nil {
		t.Error("half a table was read without a word")
	}
	for at := range good {
		broken := append([]byte(nil), good...)
		broken[at] ^= 0xff
		_ = kept{}.table(broken)
	}
	log := logOf(1, row{key: origin + plain("yoru.a"), value: plain("b")})
	for at := range log {
		broken := append([]byte(nil), log...)
		broken[at] ^= 0xff
		kept{}.log(broken)
		kept{}.log(log[:at])
	}
}
