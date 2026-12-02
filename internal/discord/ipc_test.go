package discord

import (
	"encoding/binary"
	"encoding/json"
	"errors"
	"io"
	"net"
	"strings"
	"testing"
)

func fakeDiscord(t *testing.T, side net.Conn, frames chan<- map[string]any) {
	t.Helper()
	readFrame := func() (uint32, map[string]any) {
		var header [8]byte
		if _, err := io.ReadFull(side, header[:]); err != nil {
			return 0, nil
		}
		body := make([]byte, binary.LittleEndian.Uint32(header[4:]))
		io.ReadFull(side, body)
		var m map[string]any
		json.Unmarshal(body, &m)
		return binary.LittleEndian.Uint32(header[:4]), m
	}
	writeFrame := func(op uint32, v any) {
		body, _ := json.Marshal(v)
		var header [8]byte
		binary.LittleEndian.PutUint32(header[:4], op)
		binary.LittleEndian.PutUint32(header[4:], uint32(len(body)))
		side.Write(append(header[:], body...))
	}
	go func() {
		op, hello := readFrame()
		hello["op"] = float64(op)
		frames <- hello
		writeFrame(opFrame, map[string]any{"cmd": "DISPATCH", "evt": "READY"})
		for {
			op, m := readFrame()
			if m == nil {
				close(frames)
				return
			}
			m["op"] = float64(op)
			frames <- m
			writeFrame(opFrame, map[string]any{"cmd": "SET_ACTIVITY", "nonce": m["nonce"]})
		}
	}()
}

func answeringWith(op, size uint32, body string) net.Conn {
	ours, theirs := net.Pipe()
	go func() {
		theirs.Read(make([]byte, 4096))
		var header [8]byte
		binary.LittleEndian.PutUint32(header[:4], op)
		binary.LittleEndian.PutUint32(header[4:], size)
		theirs.Write(append(header[:], body...))
	}()
	return ours
}

func TestConnectMovesOnToTheNextPipe(t *testing.T) {
	const ready = `{"cmd":"DISPATCH","evt":"READY"}`
	frame := func(op uint32, body string) net.Conn { return answeringWith(op, uint32(len(body)), body) }
	pipes := map[int]net.Conn{
		1: frame(opClose, `{"code":4000,"message":"Invalid Client ID"}`),
		2: frame(opFrame, `{"cmd":"DISPATCH","evt":"ERROR"}`),
		3: frame(opFrame, `not json`),
		4: answeringWith(opFrame, 2<<20, ""),
		6: frame(opFrame, ready),
	}
	var tried []int
	c, err := connect(func(n int) (io.ReadWriteCloser, error) {
		tried = append(tried, n)
		if rw, ok := pipes[n]; ok {
			return rw, nil
		}
		return nil, errors.New("no pipe")
	})
	if err != nil || c.rw != pipes[6] || len(tried) != 7 {
		t.Fatalf("%v after trying %v", err, tried)
	}
	for n := 1; n <= 4; n++ {
		if _, err := pipes[n].Write([]byte("x")); err == nil {
			t.Errorf("pipe %d was left open", n)
		}
	}
	c.Close()

	_, err = connect(func(n int) (io.ReadWriteCloser, error) {
		if n == 9 {
			return frame(opClose, "Invalid Client ID"), nil
		}
		return nil, errors.New("no pipe")
	})
	if err == nil || !strings.Contains(err.Error(), "Invalid Client ID") {
		t.Errorf("refused everywhere: %v", err)
	}
}

func TestOversizedFramesAreRefused(t *testing.T) {
	ours, theirs := net.Pipe()
	defer theirs.Close()
	c := &conn{rw: ours}
	if err := c.write(opFrame, strings.Repeat("a", maxPayload)); err == nil || !strings.Contains(err.Error(), "too large") {
		t.Errorf("a payload past the limit: %v", err)
	}
	go io.Copy(io.Discard, theirs)
	if err := c.write(opFrame, strings.Repeat("a", maxPayload-2)); err != nil {
		t.Errorf("a payload at the limit: %v", err)
	}
	for size, ok := range map[uint32]bool{1 << 20: true, 1<<20 + 1: false} {
		rw := answeringWith(opFrame, size, strings.Repeat("a", int(min(size, 1<<20))))
		rw.Write([]byte("x"))
		_, body, err := (&conn{rw: rw}).read()
		if ok && (err != nil || len(body) != int(size)) || !ok && (err == nil || !strings.Contains(err.Error(), "oversized")) {
			t.Errorf("a frame of %d bytes: %d read, %v", size, len(body), err)
		}
		rw.Close()
	}
}

func TestIPCFrames(t *testing.T) {
	ours, theirs := net.Pipe()
	frames := make(chan map[string]any, 8)
	fakeDiscord(t, theirs, frames)

	c := &conn{rw: ours}
	if err := c.handshake(); err != nil {
		t.Fatal(err)
	}
	hello := <-frames
	if hello["op"] != float64(opHandshake) || hello["client_id"] != ClientID || hello["v"] != float64(1) {
		t.Errorf("handshake %v", hello)
	}
	go c.drain()

	card := card{w: Watching{Title: "Frieren", Episode: "Episode 5 of 28", Duration: 1440}}
	if err := c.setActivity(card.activity()); err != nil {
		t.Fatal(err)
	}
	got := <-frames
	args, _ := got["args"].(map[string]any)
	activity, _ := args["activity"].(map[string]any)
	if got["op"] != float64(opFrame) || got["cmd"] != "SET_ACTIVITY" || activity["details"] != "Frieren" || args["pid"] == nil {
		t.Errorf("activity frame %v", got)
	}
	if err := c.setActivity(nil); err != nil {
		t.Fatal(err)
	}
	cleared := <-frames
	if a := cleared["args"].(map[string]any); a["activity"] != nil {
		t.Errorf("clearing sent %v", a["activity"])
	}
	c.Close()
}
