package deps

import (
	"context"
	"fmt"
	"os"
	"path/filepath"

	"golang.org/x/sync/singleflight"
)

const (
	japaneseFont    = "NotoSansJP-Regular.otf"
	japaneseFontURL = "https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/Sans/SubsetOTF/JP/" + japaneseFont
	japaneseFontSum = "dff723ba59d57d136764a04b9b2d03205544f7cd785a711442d6d2d085ac5073"
)

var fontFetch singleflight.Group

func (m *Manager) JapaneseFont(ctx context.Context) (string, error) {
	return m.font(ctx, japaneseFont, japaneseFontURL, japaneseFontSum)
}

func (m *Manager) font(ctx context.Context, name, url, sum string) (string, error) {
	kept := filepath.Join(m.binDir, "fonts", name)
	if info, err := os.Stat(kept); err == nil && info.Size() > 0 {
		return kept, nil
	}
	fetched := fontFetch.DoChan(kept, func() (any, error) {
		if err := os.MkdirAll(filepath.Dir(kept), 0o755); err != nil {
			return nil, err
		}
		staging, err := os.MkdirTemp(m.binDir, ".install-")
		if err != nil {
			return nil, err
		}
		defer os.RemoveAll(staging)
		fresh := filepath.Join(staging, name)
		if err := m.download(context.WithoutCancel(ctx), name, url, fresh, sum); err != nil {
			return nil, fmt.Errorf("fetch the Japanese font: %w", err)
		}
		return nil, install(fresh, kept)
	})
	select {
	case <-ctx.Done():
		return "", ctx.Err()
	case done := <-fetched:
		return kept, done.Err
	}
}
