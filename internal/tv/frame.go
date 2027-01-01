package tv

import (
	"encoding/binary"
	"errors"
	"io"
)

const largestFrame = 1 << 20

type frame struct {
	from, to, space, body string
}

var errFrame = errors.New("not a cast message")

func appendText(b []byte, field byte, text string) []byte {
	b = append(b, field<<3|2)
	b = binary.AppendUvarint(b, uint64(len(text)))
	return append(b, text...)
}

func (f frame) encode() []byte {
	b := []byte{0, 0, 0, 0, 1 << 3, 0}
	b = appendText(b, 2, f.from)
	b = appendText(b, 3, f.to)
	b = appendText(b, 4, f.space)
	b = append(b, 5<<3, 0)
	b = appendText(b, 6, f.body)
	binary.BigEndian.PutUint32(b, uint32(len(b)-4))
	return b
}

func decodeFrame(b []byte) (frame, error) {
	var f frame
	for len(b) > 0 {
		tag, n := binary.Uvarint(b)
		if n <= 0 {
			return f, errFrame
		}
		b = b[n:]
		value, n := binary.Uvarint(b)
		if n <= 0 {
			return f, errFrame
		}
		b = b[n:]
		switch tag & 7 {
		case 0:
		case 2:
			if value > uint64(len(b)) {
				return f, errFrame
			}
			text := string(b[:value])
			b = b[value:]
			switch tag >> 3 {
			case 2:
				f.from = text
			case 3:
				f.to = text
			case 4:
				f.space = text
			case 6:
				f.body = text
			}
		default:
			return f, errFrame
		}
	}
	return f, nil
}

func readFrame(r io.Reader) (frame, error) {
	var head [4]byte
	if _, err := io.ReadFull(r, head[:]); err != nil {
		return frame{}, err
	}
	size := binary.BigEndian.Uint32(head[:])
	if size > largestFrame {
		return frame{}, errFrame
	}
	body := make([]byte, size)
	if _, err := io.ReadFull(r, body); err != nil {
		return frame{}, err
	}
	return decodeFrame(body)
}
