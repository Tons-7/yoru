package transcode

import (
	"crypto/rand"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"
)

const (
	WatchIdle    = 2 * time.Minute
	LongestVideo = longestVideo
)

var errOriginal = errors.New("a watch session plays the original and converts nothing")

func (m *Manager) Watch(id, source string, info *MediaInfo) (*Session, error) {
	id = fmt.Sprintf("%s-watch-%s", id, strings.ToLower(rand.Text()))
	dir := filepath.Join(m.root, "hls", fmt.Sprintf("%s-%d", id, sessionDirs.Add(1)))
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return nil, err
	}
	s := m.original(id, source, dir, info)
	m.mu.Lock()
	m.sessions[id] = s
	m.mu.Unlock()
	m.log.Info("watch session opened", "id", id)
	return s, nil
}

func (m *Manager) original(id, source, dir string, info *MediaInfo) *Session {
	return &Session{
		ID: id, Source: source, Info: info, stamp: stampOf(source), dir: dir, log: m.log,
		headFrom: -1, touched: time.Now(), refs: 1, original: true,
	}
}

func (m *Manager) Describe(id string, info *MediaInfo) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	s, ok := m.sessions[id]
	if !ok || !s.original {
		return false
	}
	m.sessions[id] = m.original(id, s.Source, s.dir, info)
	return true
}

func (s *Session) Original() bool { return s.original }
