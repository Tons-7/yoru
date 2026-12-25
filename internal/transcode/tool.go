package transcode

import "sync/atomic"

type tool struct{ at atomic.Pointer[string] }

func newTool(path string) *tool {
	t := &tool{}
	t.use(path)
	return t
}

func (t *tool) use(path string) { t.at.Store(&path) }
func (t *tool) path() string    { return *t.at.Load() }

func (m *Manager) UseTools(ffmpeg, ffprobe string) {
	m.ffmpeg.use(absolute(ffmpeg))
	m.prober.UseTool(absolute(ffprobe))
}

func (p *Prober) UseTool(ffprobe string)    { p.ffprobe.use(ffprobe) }
func (s *Subtitles) UseTool(ffmpeg string)  { s.ffmpeg.use(absolute(ffmpeg)) }
func (t *Thumbnails) UseTool(ffmpeg string) { t.ffmpeg.use(absolute(ffmpeg)) }
