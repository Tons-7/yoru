package oldwindow

import (
	"bytes"
	"encoding/binary"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"unicode/utf16"

	"github.com/klauspost/compress/snappy"
)

const (
	block       = 32 << 10
	recordHead  = 7
	footer      = 48
	tableMagic  = 0xdb4775248b80fb57
	largestFile = 32 << 20
	largestPart = 8 << 20
	mostFiles   = 200
	mostValue   = 1 << 20
)

var errBroken = errors.New("the saved page data cannot be read")

type entry struct {
	order uint64
	value []byte
	gone  bool
}

type kept map[string]entry

func (k kept) add(key, value []byte, order uint64, gone bool) {
	if !bytes.HasPrefix(key, []byte("_")) || len(value) > mostValue {
		return
	}
	if before, ok := k[string(key)]; !ok || order >= before.order {
		k[string(key)] = entry{order, bytes.Clone(value), gone}
	}
}

func Read(profile, prefix string) (map[string]string, error) {
	dir := filepath.Join(profile, "Default", "Local Storage", "leveldb")
	files, err := os.ReadDir(dir)
	if errors.Is(err, fs.ErrNotExist) {
		return map[string]string{}, nil
	}
	if err != nil {
		return nil, err
	}
	all, read, failed := kept{}, 0, error(nil)
	for _, file := range files {
		ending := filepath.Ext(file.Name())
		if ending != ".log" && ending != ".ldb" && ending != ".sst" || read >= mostFiles {
			continue
		}
		about, err := file.Info()
		if err != nil || about.Size() > largestFile {
			failed = errors.Join(failed, err)
			continue
		}
		read++
		data, err := os.ReadFile(filepath.Join(dir, file.Name()))
		if err == nil {
			if ending == ".log" {
				all.log(data)
			} else {
				err = all.table(data)
			}
		}
		failed = errors.Join(failed, err)
	}
	return all.words(prefix), failed
}

func (k kept) words(prefix string) map[string]string {
	words, orders := map[string]string{}, map[string]uint64{}
	for whole, entry := range k {
		_, name, ok := strings.Cut(whole, "\x00")
		if !ok || entry.gone {
			continue
		}
		key, known := text([]byte(name))
		if !known || !strings.HasPrefix(key, prefix) {
			continue
		}
		value, known := text(entry.value)
		if before, twice := orders[key]; known && (!twice || entry.order > before) {
			words[key], orders[key] = value, entry.order
		}
	}
	return words
}

func text(raw []byte) (string, bool) {
	if len(raw) == 0 {
		return "", false
	}
	kind, raw := raw[0], raw[1:]
	switch {
	case kind == 1:
		letters := make([]rune, len(raw))
		for i, b := range raw {
			letters[i] = rune(b)
		}
		return string(letters), true
	case kind == 0 && len(raw)%2 == 0:
		units := make([]uint16, len(raw)/2)
		for i := range units {
			units[i] = binary.LittleEndian.Uint16(raw[2*i:])
		}
		return string(utf16.Decode(units)), true
	}
	return "", false
}

func (k kept) log(data []byte) {
	var batch []byte
	open := false
	for start := 0; start < len(data); start += block {
		page := data[start:min(start+block, len(data))]
		for len(page) >= recordHead {
			size, kind := int(binary.LittleEndian.Uint16(page[4:])), page[6]
			if kind < 1 || kind > 4 || recordHead+size > len(page) {
				batch, open = nil, false
				break
			}
			part := page[recordHead : recordHead+size]
			page = page[recordHead+size:]
			if kind == 1 || kind == 2 {
				batch, open = nil, true
			}
			batch = append(batch, part...)
			if len(batch) > largestFile {
				return
			}
			if (kind == 1 || kind == 4) && open {
				k.batch(batch)
				batch, open = nil, false
			}
		}
	}
}

func (k kept) batch(data []byte) {
	if len(data) < 12 {
		return
	}
	order, count := binary.LittleEndian.Uint64(data), binary.LittleEndian.Uint32(data[8:])
	data = data[12:]
	for range count {
		if len(data) == 0 {
			return
		}
		kind := data[0]
		key, rest, ok := sized(data[1:])
		if !ok || kind > 1 {
			return
		}
		var value []byte
		if kind == 1 {
			if value, rest, ok = sized(rest); !ok {
				return
			}
		}
		k.add(key, value, order, kind == 0)
		data = rest
		order++
	}
}

func sized(data []byte) ([]byte, []byte, bool) {
	size, used := binary.Uvarint(data)
	if used <= 0 || size > uint64(len(data)-used) {
		return nil, nil, false
	}
	return data[used : used+int(size)], data[used+int(size):], true
}

func (k kept) table(data []byte) error {
	if len(data) < footer || binary.LittleEndian.Uint64(data[len(data)-8:]) != tableMagic {
		return errBroken
	}
	handles := data[len(data)-footer : len(data)-8]
	_, rest, ok := handle(handles)
	if !ok {
		return errBroken
	}
	index, _, ok := handle(rest)
	if !ok {
		return errBroken
	}
	list, err := part(data, index)
	if err != nil {
		return err
	}
	failed := error(nil)
	err = entries(list, func(_, value []byte) {
		at, _, ok := handle(value)
		if !ok {
			failed = errBroken
			return
		}
		rows, err := part(data, at)
		if err == nil {
			err = entries(rows, k.row)
		}
		failed = errors.Join(failed, err)
	})
	return errors.Join(err, failed)
}

func (k kept) row(key, value []byte) {
	if len(key) < 8 {
		return
	}
	tail := binary.LittleEndian.Uint64(key[len(key)-8:])
	k.add(key[:len(key)-8], value, tail>>8, tail&0xff == 0)
}

type place struct{ from, size uint64 }

func handle(data []byte) (place, []byte, bool) {
	from, one := binary.Uvarint(data)
	if one <= 0 {
		return place{}, nil, false
	}
	size, two := binary.Uvarint(data[one:])
	if two <= 0 {
		return place{}, nil, false
	}
	return place{from, size}, data[one+two:], true
}

func part(data []byte, at place) ([]byte, error) {
	whole := uint64(len(data))
	if at.size >= whole || at.from >= whole-at.size {
		return nil, errBroken
	}
	raw := data[at.from : at.from+at.size]
	switch data[at.from+at.size] {
	case 0:
		return raw, nil
	case 1:
		if size, err := snappy.DecodedLen(raw); err != nil || size > largestPart {
			return nil, errBroken
		}
		return snappy.Decode(nil, raw)
	}
	return nil, errBroken
}

func entries(data []byte, each func(key, value []byte)) error {
	if len(data) < 4 {
		return errBroken
	}
	restarts := uint64(binary.LittleEndian.Uint32(data[len(data)-4:]))
	if restarts > uint64(len(data)-4)/4 {
		return errBroken
	}
	data = data[:len(data)-4-4*int(restarts)]
	var key []byte
	for len(data) > 0 {
		var sizes [3]uint64
		for i := range sizes {
			size, used := binary.Uvarint(data)
			if used <= 0 {
				return errBroken
			}
			sizes[i], data = size, data[used:]
		}
		shared, fresh, value := sizes[0], sizes[1], sizes[2]
		left := uint64(len(data))
		if shared > uint64(len(key)) || fresh > left || value > left-fresh {
			return errBroken
		}
		key = append(key[:shared:shared], data[:fresh]...)
		each(key, data[fresh:fresh+value])
		data = data[fresh+value:]
	}
	return nil
}
