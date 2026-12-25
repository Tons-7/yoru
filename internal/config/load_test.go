package config

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func inTempDir(t *testing.T) string {
	t.Helper()
	dir := t.TempDir()
	t.Setenv("YORU_ROOT", dir)
	t.Setenv("LOCALAPPDATA", filepath.Join(dir, "appdata"))
	return dir
}

func TestLoadWritesTemplateOnFirstRun(t *testing.T) {
	dir := inTempDir(t)

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}

	written, err := os.ReadFile(filepath.Join(dir, "config.toml"))
	if err != nil {
		t.Fatalf("template not written: %v", err)
	}
	if len(written) == 0 {
		t.Fatal("template is empty")
	}
	if text := string(written); !strings.Contains(text, "MyAnimeList, an optional second list, connects in one step") || strings.Contains(text, "Register at https://myanimelist.net") {
		t.Error("the template asks for a MyAnimeList app nobody needs")
	}

	if cfg.Addr != "127.0.0.1:4321" {
		t.Errorf("addr = %q", cfg.Addr)
	}
	if cfg.AniList.ClientID != "" {
		t.Errorf("template should not ship credentials, got %q", cfg.AniList.ClientID)
	}
}

func TestFolderSettingsResolveAgainstTheExe(t *testing.T) {
	dir := inTempDir(t)
	abs := filepath.Join(dir, "elsewhere", "tools")
	toml := "cache_dir = \"store\"\nbin_dir = '" + abs + "'\ndata_dir = \"data\"\nvlc_path = 'E:\\VideoLAN\\VLC'\n"
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte(toml), 0o600); err != nil {
		t.Fatal(err)
	}

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range [][2]string{
		{cfg.CacheDir, filepath.Join(dir, "store")},
		{cfg.BinDir, abs},
		{cfg.DataDir(), filepath.Join(dir, "data")},
		{cfg.VLCPath(), `E:\VideoLAN\VLC`},
	} {
		if c[0] != c[1] {
			t.Errorf("got %s, want %s", c[0], c[1])
		}
	}
}

func TestTemplateSettingsAreNotInsideATable(t *testing.T) {
	dir := inTempDir(t)
	body := strings.NewReplacer(
		`# data_dir = ""`, `data_dir = "data"`,
		`# cache_dir = "cache"`, `cache_dir = "store"`,
		`# bin_dir = "bin"`, `bin_dir = "tools"`,
		`# vlc_path = 'E:\VideoLAN\VLC'`, `vlc_path = 'E:\VLC'`,
	).Replace(template)
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range [][2]string{
		{cfg.DataDir(), filepath.Join(dir, "data")},
		{cfg.CacheDir, filepath.Join(dir, "store")},
		{cfg.BinDir, filepath.Join(dir, "tools")},
		{cfg.VLCPath(), `E:\VLC`},
	} {
		if c[0] != c[1] {
			t.Errorf("got %s, want %s", c[0], c[1])
		}
	}
}

func TestLoadStartsFromAReadOnlyFolder(t *testing.T) {
	dir := inTempDir(t)
	was := writeTemplate
	writeTemplate = func(string, []byte, os.FileMode) error { return os.ErrPermission }
	t.Cleanup(func() { writeTemplate = was })

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if cfg.UnwrittenConfig() == nil {
		t.Error("the failed write is not reported")
	}
	if want := filepath.Join(dir, "appdata", Name, "cache"); cfg.CacheDir != want {
		t.Errorf("cache = %q, want %q", cfg.CacheDir, want)
	}
	if want := filepath.Join(dir, "appdata", Name, "bin"); cfg.BinDir != want {
		t.Errorf("bin = %q, want %q", cfg.BinDir, want)
	}
}

func TestLoadCreatesDataAndCacheDirs(t *testing.T) {
	inTempDir(t)

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}

	for _, dir := range []string{cfg.DataDir(), cfg.CacheDir} {
		info, err := os.Stat(dir)
		if err != nil {
			t.Errorf("%s not created: %v", dir, err)
			continue
		}
		if !info.IsDir() {
			t.Errorf("%s is not a directory", dir)
		}
	}
}

func TestLoadReadsExistingFile(t *testing.T) {
	dir := inTempDir(t)

	const contents = `
addr = "0.0.0.0:9000"

[anilist]
client_id = "abc"
client_secret = "shh"
`
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte(contents), 0o600); err != nil {
		t.Fatal(err)
	}

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if cfg.Addr != "0.0.0.0:9000" {
		t.Errorf("addr = %q", cfg.Addr)
	}
	if cfg.AniList.ClientID != "abc" || cfg.AniList.ClientSecret != "shh" {
		t.Errorf("credentials = %+v", cfg.AniList)
	}
	if cfg.RedirectURI() != "http://localhost:9000/callback" {
		t.Errorf("redirect = %q, should follow the configured port", cfg.RedirectURI())
	}
}

func TestLoadKnowsATemporaryRoot(t *testing.T) {
	dir := inTempDir(t)
	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if !cfg.Temporary() {
		t.Errorf("%s is under %s and should count as temporary", dir, os.TempDir())
	}
	if cfg.ConfigPath() != filepath.Join(dir, "config.toml") {
		t.Errorf("config path = %q", cfg.ConfigPath())
	}
	if cfg.StrayConfig() != "" {
		t.Errorf("no stray file, got %q", cfg.StrayConfig())
	}
	if err := os.WriteFile(filepath.Join(dir, "config.toml.txt"), []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	if cfg.StrayConfig() != filepath.Join(dir, "config.toml.txt") {
		t.Errorf("stray = %q", cfg.StrayConfig())
	}
}

func TestMisspeltKeysAreReported(t *testing.T) {
	dir := inTempDir(t)
	body := "addr = \"127.0.0.1:4321\"\ncache-dir = \"x\"\n\n[torrent]\nlisten-port = 1\n"
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	got := strings.Join(cfg.UnknownKeys(), ",")
	if !strings.Contains(got, "cache-dir") || !strings.Contains(got, "torrent.listen-port") || strings.Contains(got, "addr") {
		t.Fatalf("unknown keys = %q", got)
	}
}

func TestDataDirIsChosenAndWrittenBack(t *testing.T) {
	dir := inTempDir(t)
	cfg, err := Load()
	if err != nil || cfg.DataDir() != filepath.Join(dir, "appdata", "yoru") {
		t.Fatalf("default data dir = %q (%v)", cfg.DataDir(), err)
	}

	const withTable = "addr = \"127.0.0.1:4321\"\n\n[[indexer]]\ntype = \"nyaa\"\nurl = \"https://a.example\"\n"
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte(withTable), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := cfg.SetDataDir("data"); err != nil {
		t.Fatal(err)
	}
	cfg, err = Load()
	if err != nil {
		t.Fatal(err)
	}
	if cfg.DataDir() != filepath.Join(dir, "data") || cfg.DatabasePath() != filepath.Join(dir, "data", "yoru.db") {
		t.Errorf("data dir = %q", cfg.DataDir())
	}
	if len(cfg.Indexers) != 1 {
		t.Errorf("the indexer table was disturbed: %+v", cfg.Indexers)
	}

	if err := cfg.SetDataDir(""); err != nil {
		t.Fatal(err)
	}
	raw, _ := os.ReadFile(filepath.Join(dir, "config.toml"))
	if strings.Count(string(raw), "data_dir") != 1 {
		t.Errorf("data_dir written more than once:\n%s", raw)
	}
	if cfg, _ = Load(); cfg.DataDir() != filepath.Join(dir, "appdata", "yoru") {
		t.Errorf("empty should mean the default, got %q", cfg.DataDir())
	}
}

func TestLoadReadsIndexersInOrder(t *testing.T) {
	dir := inTempDir(t)
	if cfg, err := Load(); err != nil || len(cfg.Indexers) != 0 {
		t.Fatalf("fresh config: indexers=%v err=%v", cfg.Indexers, err)
	}

	const contents = `
[[indexer]]
type = "tokyotosho"
url = "https://b.example"

[[indexer]]
type = "nyaa"
url = "https://a.example"
adult = true
`
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte(contents), 0o600); err != nil {
		t.Fatal(err)
	}
	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	want := []Indexer{
		{Type: "tokyotosho", URL: "https://b.example"},
		{Type: "nyaa", URL: "https://a.example", Adult: true},
	}
	if len(cfg.Indexers) != 2 || cfg.Indexers[0] != want[0] || cfg.Indexers[1] != want[1] {
		t.Errorf("indexers = %+v, want %+v", cfg.Indexers, want)
	}
}

func TestLoadDoesNotOverwriteExistingFile(t *testing.T) {
	dir := inTempDir(t)
	path := filepath.Join(dir, "config.toml")

	const contents = "addr = \"127.0.0.1:5555\"\n"
	os.WriteFile(path, []byte(contents), 0o600)

	if _, err := Load(); err != nil {
		t.Fatal(err)
	}

	after, _ := os.ReadFile(path)
	if string(after) != contents {
		t.Fatalf("config.toml was rewritten:\n%s", after)
	}
}

func TestLoadRejectsMalformedToml(t *testing.T) {
	dir := inTempDir(t)
	os.WriteFile(filepath.Join(dir, "config.toml"), []byte("addr = = ="), 0o600)

	if _, err := Load(); err == nil {
		t.Fatal("expected a parse error rather than silent defaults")
	}
}

func TestDatabaseLivesUnderLocalAppData(t *testing.T) {
	dir := inTempDir(t)

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}

	want := filepath.Join(dir, "appdata", "yoru", "yoru.db")
	if cfg.DatabasePath() != want {
		t.Fatalf("database at %q, want %q", cfg.DatabasePath(), want)
	}
}

func TestALinkIntoTheEpisodesFolderIsKnown(t *testing.T) {
	dir := t.TempDir()
	c := Config{CacheDir: filepath.Join(dir, "episodes")}
	if err := os.Mkdir(c.CacheDir, 0o755); err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(dir, "link")
	if err := os.Symlink(c.CacheDir, link); err != nil {
		t.Skip(err)
	}
	if !c.InDownloads(filepath.Join(link, "yoru", "data")) {
		t.Error("a folder reached through a link into the episodes folder was accepted")
	}
	if c.InDownloads(filepath.Join(dir, "elsewhere")) {
		t.Error("a folder outside the episodes folder was refused")
	}
}

func TestPathResolvesAgainstBinDir(t *testing.T) {
	inTempDir(t)

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if got := cfg.Path("mpv.exe"); got != filepath.Join(cfg.BinDir, "mpv.exe") {
		t.Fatalf("got %q", got)
	}
}

func TestAReadOnlyFolderFallsBackToTheChosenDataFolder(t *testing.T) {
	dir := inTempDir(t)
	mine := filepath.Join(dir, "mine")
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte("data_dir = \"mine\"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	was := writeProbe
	writeProbe = func(string) error { return os.ErrPermission }
	t.Cleanup(func() { writeProbe = was })

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if want := filepath.Join(mine, "cache"); cfg.CacheDir != want {
		t.Errorf("cache = %q, want %q", cfg.CacheDir, want)
	}
	if want := filepath.Join(mine, "bin"); cfg.BinDir != want {
		t.Errorf("bin = %q, want %q", cfg.BinDir, want)
	}
}
