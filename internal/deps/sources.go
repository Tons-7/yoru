package deps

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"time"
)

const userAgent = "Yoru"

type ghAsset struct {
	Name   string `json:"name"`
	URL    string `json:"browser_download_url"`
	Digest string `json:"digest"`
}

func sha256Of(digest string) string {
	if h, ok := strings.CutPrefix(digest, "sha256:"); ok {
		return h
	}
	return ""
}

type ghRelease struct {
	Tag    string    `json:"tag_name"`
	Assets []ghAsset `json:"assets"`
}

func (m *Manager) getJSON(ctx context.Context, url string, out any) error {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return err
	}
	req.Header.Set("User-Agent", userAgent)
	req.Header.Set("Accept", "application/vnd.github+json")

	res, err := m.http.Do(req)
	if err != nil {
		return err
	}
	defer res.Body.Close()
	if err := limitOf(res); err != nil {
		return err
	}
	if res.StatusCode != http.StatusOK {
		return fmt.Errorf("HTTP %d from %s", res.StatusCode, url)
	}
	return json.NewDecoder(res.Body).Decode(out)
}

type limited struct{ words string }

func (l limited) Error() string { return l.words }

func limitOf(res *http.Response) error {
	if res.StatusCode != http.StatusForbidden && res.StatusCode != http.StatusTooManyRequests {
		return nil
	}
	var wait time.Duration
	if secs, err := strconv.Atoi(res.Header.Get("Retry-After")); err == nil {
		wait = time.Duration(secs) * time.Second
	} else if res.Header.Get("X-RateLimit-Remaining") != "0" {
		return nil
	} else if at, err := strconv.ParseInt(res.Header.Get("X-RateLimit-Reset"), 10, 64); err == nil {
		wait = time.Until(time.Unix(at, 0))
	}
	if wait <= 0 {
		return limited{"GitHub is limiting downloads from this network. Try again later."}
	}
	return limited{fmt.Sprintf("GitHub is limiting downloads from this network. Try again in about %d min.", max(1, int(wait.Round(time.Minute).Minutes())))}
}

func resolveFfmpeg(ctx context.Context, m *Manager) (Release, error) {
	switch runtime.GOOS {
	case "windows":
		return resolveFfmpegWindows(ctx, m)
	case "linux":
		url, err := ffmpegLinuxURL()
		if err != nil {
			return Release{}, err
		}
		sum := m.sumForInstall(ctx, url+".md5", 32)
		rel := Release{Version: "static", URL: url, Archive: true}
		if sum != "" {
			rel.Digest = "md5:" + sum
		}
		return rel, nil
	default:
		return Release{}, manualInstall("ffmpeg")
	}
}

func resolveFfmpegWindows(ctx context.Context, m *Manager) (Release, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, m.gyan+"/release-version", nil)
	if err != nil {
		return Release{}, err
	}
	req.Header.Set("User-Agent", userAgent)

	res, err := m.http.Do(req)
	if err != nil {
		return Release{}, err
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return Release{}, fmt.Errorf("ffmpeg version: HTTP %d", res.StatusCode)
	}

	raw, err := io.ReadAll(io.LimitReader(res.Body, 128))
	if err != nil {
		return Release{}, err
	}
	url := m.gyan + "/ffmpeg-release-full.7z"
	sum := m.sumForInstall(ctx, url+".sha256", 64)
	return Release{
		Version: strings.TrimSpace(string(raw)),
		URL:     url,
		Archive: true,
		Digest:  sum,
	}, nil
}

type versionOnlyKey struct{}

func (m *Manager) sumForInstall(ctx context.Context, url string, size int) string {
	if ctx.Value(versionOnlyKey{}) != nil {
		return ""
	}
	sum := m.publishedSum(ctx, url, size)
	if sum == "" {
		select {
		case <-ctx.Done():
			return ""
		case <-time.After(2 * time.Second):
		}
		sum = m.publishedSum(ctx, url, size)
	}
	return sum
}

func (m *Manager) publishedSum(ctx context.Context, url string, size int) string {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return ""
	}
	req.Header.Set("User-Agent", userAgent)

	res, err := m.http.Do(req)
	if err != nil {
		return ""
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return ""
	}

	raw, err := io.ReadAll(io.LimitReader(res.Body, 256))
	if err != nil {
		return ""
	}
	sum, _, _ := strings.Cut(strings.TrimSpace(string(raw)), " ")
	if _, err := hex.DecodeString(sum); err != nil || len(sum) != size {
		return ""
	}
	return sum
}

var mpvAsset = regexp.MustCompile(`^mpv-x86_64-\d{8}-git-[0-9a-f]+\.7z$`)

func resolveMpv(ctx context.Context, m *Manager) (Release, error) {
	if runtime.GOOS != "windows" {
		return Release{}, manualInstall("mpv")
	}
	return mpvBuild(ctx, m)
}

func mpvBuild(ctx context.Context, m *Manager) (Release, error) {
	var release ghRelease
	if err := m.getJSON(ctx, m.github+"/repos/shinchiro/mpv-winbuild-cmake/releases/latest", &release); err != nil {
		return Release{}, err
	}

	for _, a := range release.Assets {
		if mpvAsset.MatchString(a.Name) {
			version := strings.TrimSuffix(strings.TrimPrefix(a.Name, "mpv-x86_64-"), ".7z")
			return Release{
				Version: version, URL: a.URL, Archive: true, Digest: sha256Of(a.Digest),
			}, nil
		}
	}
	return Release{}, fmt.Errorf("no plain x86_64 mpv build in %s", release.Tag)
}

const (
	FlyHighVersion = "0.26.0"
	flyhighDigest  = "047014abce48ca29bc51a6b5ed63af476340615382e52511a0f468062ba805ae"
	FlyHighDir     = "flyhigh"
)

var FlyHighFiles = []string{"flyhigh_web.js", "flyhigh_web_bg.wasm", "flyhighfg.bin", "flyhighfg.json", "graph.json"}

func resolveFlyHigh(context.Context, *Manager) (Release, error) {
	v := FlyHighVersion
	return Release{
		Version: v,
		URL:     fmt.Sprintf("https://github.com/Tons-7/flyhigh-engine/releases/download/v%s/flyhigh-v%s-web.tar.gz", v, v),
		Archive: true,
		Digest:  flyhighDigest,
	}, nil
}

const (
	playerVersion = "9.1"
	motionDigest  = "29aed0d93d928f75cce78edf98135892a1e291e224e3dccc47291f12f2442b05"
	MotionDir     = "motion"
)

var (
	PlayerFiles = []string{"avutil-61.dll", "swresample-7.dll", "swscale-10.dll", "avcodec-63.dll", "avformat-63.dll"}
	MotionFiles = []string{"flyhigh.dll", "dxcompiler.dll", "dxil.dll", "flyhighfg.bin", "flyhighfg.json", "graph.json"}
)

var playerAsset = regexp.MustCompile(`^ffmpeg-n` + regexp.QuoteMeta(playerVersion) + `-\S+-win64-lgpl-shared-` + regexp.QuoteMeta(playerVersion) + `\.zip$`)

func AppParts() bool { return runtime.GOOS == "windows" && runtime.GOARCH == "amd64" }

var errNoApp = errors.New("Yoru's own app is only for Windows on a 64-bit PC so far")

func resolvePlayer(ctx context.Context, m *Manager) (Release, error) {
	if !AppParts() {
		return Release{}, errNoApp
	}
	return playerBuild(ctx, m)
}

func playerBuild(ctx context.Context, m *Manager) (Release, error) {
	var release ghRelease
	if err := m.getJSON(ctx, m.github+"/repos/BtbN/FFmpeg-Builds/releases/tags/latest", &release); err != nil {
		return Release{}, err
	}
	want := fmt.Sprintf("ffmpeg-n%[1]s-latest-win64-lgpl-shared-%[1]s.zip", playerVersion)
	for _, a := range release.Assets {
		if a.Name == want {
			return Release{Version: playerVersion, URL: a.URL, Archive: true, Digest: sha256Of(a.Digest)}, nil
		}
	}
	var older []ghRelease
	if err := m.getJSON(ctx, m.github+"/repos/BtbN/FFmpeg-Builds/releases?per_page=50", &older); err != nil {
		return Release{}, err
	}
	for _, release := range older {
		for _, a := range release.Assets {
			if playerAsset.MatchString(a.Name) && sha256Of(a.Digest) != "" {
				return Release{Version: playerVersion, URL: a.URL, Archive: true, Digest: sha256Of(a.Digest)}, nil
			}
		}
	}
	return Release{}, fmt.Errorf("no %s in %s", want, release.Tag)
}

func resolveMotion(context.Context, *Manager) (Release, error) {
	if !AppParts() {
		return Release{}, errNoApp
	}
	v := FlyHighVersion
	return Release{
		Version: v,
		URL:     fmt.Sprintf("https://github.com/Tons-7/flyhigh-engine/releases/download/v%s/flyhigh-v%s-windows-x86_64.zip", v, v),
		Archive: true,
		Digest:  motionDigest,
	}, nil
}

const CloudflaredVersion = "2026.12.2"

type pinnedAsset struct{ name, digest string }

var cloudflaredAssets = map[string]pinnedAsset{
	"windows/amd64": {"cloudflared-windows-amd64.exe", "6957105acaf646bd45a85f651057bde93738a7124dc41d6324f8abfe530a7264"},
	"windows/arm64": {"cloudflared-windows-amd64.exe", "6957105acaf646bd45a85f651057bde93738a7124dc41d6324f8abfe530a7264"},
	"windows/386":   {"cloudflared-windows-386.exe", "017709a6d7e6bebb1e6691a0e856002a78ba1431531a31495ce85a04c69305b1"},
	"darwin/arm64":  {"cloudflared-darwin-arm64.tgz", "9a01239dc2fbdb1af4b7ea7230db612069ae2e6a2ca4466ee70e18b04b7156e3"},
	"darwin/amd64":  {"cloudflared-darwin-amd64.tgz", "f64432dc7b116f78f70853900cc2bb2fd8bc2d9b38acd704b23dcdce2cacfa97"},
	"linux/amd64":   {"cloudflared-linux-amd64", "758796d8fdea3c095a6899865e50a7a80b99d12d63a6e0e881ac14dcb1da51c2"},
	"linux/arm64":   {"cloudflared-linux-arm64", "4dcab96c353485a9b7f3919c2762f2875560553469460c821a696b6f16e2d947"},
	"linux/arm":     {"cloudflared-linux-arm", "e175a36a85d351d0eb2078bd1f7b7b1ce65330644ab85ce30849244f4eb60010"},
	"linux/386":     {"cloudflared-linux-386", "ebd67ce26bd6853563b4c1d54ab08f9a48dae125a5de07fd3274c9e1dccc85a2"},
}

func resolveCloudflared(context.Context, *Manager) (Release, error) {
	a, ok := cloudflaredAssets[runtime.GOOS+"/"+runtime.GOARCH]
	if !ok {
		return Release{}, fmt.Errorf("no cloudflared build for %s/%s", runtime.GOOS, runtime.GOARCH)
	}
	return Release{
		Version: CloudflaredVersion,
		URL:     "https://github.com/cloudflare/cloudflared/releases/download/" + CloudflaredVersion + "/" + a.name,
		Archive: strings.HasSuffix(a.name, ".tgz"),
		Digest:  a.digest,
	}, nil
}

var anime4kSums = map[string]string{"v4.0.1": "139cd282086457c5adc79caf7b75b8b825091d71c9b54958c18745fea62d7ed7"}

func resolveAnime4K(ctx context.Context, m *Manager) (Release, error) {
	var release ghRelease
	if err := m.getJSON(ctx, m.github+"/repos/bloc97/Anime4K/releases/latest", &release); err != nil {
		return Release{}, err
	}

	for _, a := range release.Assets {
		if strings.HasSuffix(a.Name, ".zip") {
			digest := sha256Of(a.Digest)
			if digest == "" {
				digest = anime4kSums[release.Tag]
			}
			return Release{
				Version: strings.TrimPrefix(release.Tag, "v"),
				URL:     a.URL,
				Archive: true,
				Digest:  digest,
			}, nil
		}
	}
	return Release{}, fmt.Errorf("no zip in Anime4K release %s", release.Tag)
}
