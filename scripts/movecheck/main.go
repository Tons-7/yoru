package main

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"time"
)

type check struct {
	old, files, from, to, exe, lands, work string
	back                                   bool
	base                                   string
	env                                    []string
}

func main() {
	var c check
	var seed string
	flag.StringVar(&c.old, "old", "", "the older Yoru's server, built to trust the key of -seed")
	flag.StringVar(&c.files, "files", "", "the folder with the new release's files")
	flag.StringVar(&c.from, "from", "", "the older version")
	flag.StringVar(&c.to, "to", "", "the new version")
	flag.StringVar(&c.exe, "exe", "", "where the older Yoru runs; its folder gets the new one")
	flag.StringVar(&c.lands, "lands", "", "where the new server ends up, when that is another place")
	flag.StringVar(&c.work, "work", "", "an empty folder for its settings and data")
	flag.BoolVar(&c.back, "back", false, "the new version is broken, so the older one has to come back")
	flag.StringVar(&seed, "seed", "", "the test key's seed in hex; prints the public key when it is the only flag")
	flag.Parse()
	raw, err := hex.DecodeString(seed)
	if err != nil || len(raw) != ed25519.SeedSize {
		stop(errors.New("-seed has to be 32 bytes in hex"))
	}
	key := ed25519.NewKeyFromSeed(raw)
	if c.to == "" {
		fmt.Println(hex.EncodeToString(key.Public().(ed25519.PublicKey)))
		return
	}
	if err := c.run(key); err != nil {
		stop(err)
	}
}

func stop(err error) {
	fmt.Fprintln(os.Stderr, "movecheck:", err)
	os.Exit(1)
}

func freePort() (int, error) {
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	defer l.Close()
	return l.Addr().(*net.TCPAddr).Port, nil
}

func (c *check) run(key ed25519.PrivateKey) error {
	github, err := c.github(key)
	if err != nil {
		return err
	}
	defer github.Close()
	port, err := freePort()
	if err != nil {
		return err
	}
	c.base = fmt.Sprintf("http://127.0.0.1:%d", port)
	root, data := filepath.Join(c.work, "root"), filepath.Join(c.work, "data")
	inApp := strings.Contains(c.exe, ".app/")
	if runtime.GOOS == "darwin" {
		root = filepath.Dir(c.exe)
		if inApp {
			root = filepath.Join(data, "Library", "Application Support", "Yoru")
		}
	}
	if c.lands == "" {
		c.lands = c.exe
	}
	for _, dir := range []string{root, data, filepath.Dir(c.exe)} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			return err
		}
	}
	peers, err := freePort()
	if err != nil {
		return err
	}
	settings := fmt.Appendf(nil, "addr = \"127.0.0.1:%d\"\n\n[torrent]\nlisten_port = %d\nupnp = false\n", port, peers)
	if err := os.WriteFile(filepath.Join(root, "config.toml"), settings, 0o600); err != nil {
		return err
	}
	if err := copyProgram(c.old, c.exe); err != nil {
		return err
	}
	c.env = os.Environ()
	if runtime.GOOS != "darwin" {
		c.env = append(c.env, "YORU_ROOT="+root)
	}
	c.env = append(c.env, "HOME="+data, "LOCALAPPDATA="+data, "APPDATA="+data, "XDG_DATA_HOME="+filepath.Join(data, "share"),
		"YORU_NO_WINDOW=1", "YORU_HIDDEN=1", "YORU_UPDATE_API="+github.URL, "YORU_ANILIST_API="+github.URL+"/anilist")

	log, err := os.Create(filepath.Join(c.work, "output.txt"))
	if err != nil {
		return err
	}
	defer log.Close()
	cmd := exec.Command(c.exe)
	cmd.Dir, cmd.Env, cmd.Stdout, cmd.Stderr = filepath.Dir(c.exe), c.env, log, log
	if err := cmd.Start(); err != nil {
		return err
	}
	go cmd.Wait()
	defer c.ask("POST", "/api/app/exit", map[string]any{}, nil)
	if err := c.serves(c.from, time.Minute); err != nil {
		return err
	}
	fmt.Println("the older Yoru", c.from, "runs")
	if err := c.ask("POST", "/api/prefs", map[string]any{"key": "subtitle.raise", "value": "true"}, nil); err != nil {
		return err
	}
	before, err := c.settings()
	if err != nil {
		return err
	}
	if err := c.move(before); err != nil || !c.back {
		return err
	}
	fmt.Println("the same version is tried again")
	return c.move(before)
}

func (c *check) move(before map[string]any) error {
	if err := c.update(); err != nil {
		return err
	}
	want := c.to
	if c.back {
		time.Sleep(3 * time.Second)
		want = c.from
	}
	begun := time.Now()
	if err := c.serves(want, 45*time.Second); err != nil {
		return err
	}
	fmt.Printf("Yoru %s runs %.1f s after the restart was asked for\n", want, time.Since(begun).Seconds())
	after, err := c.settings()
	if err != nil {
		return err
	}
	for name, value := range before {
		if fmt.Sprint(after[name]) != fmt.Sprint(value) {
			return fmt.Errorf("the setting %s was %v and is %v", name, value, after[name])
		}
	}
	time.Sleep(time.Second)
	return c.look()
}

func copyProgram(from, to string) error {
	body, err := os.ReadFile(from)
	if err != nil {
		return err
	}
	return os.WriteFile(to, body, 0o755)
}

func (c *check) look() error {
	dir := filepath.Dir(c.lands)
	app := filepath.Join(dir, "yoru-desktop"+filepath.Ext(c.lands))
	_, missing := os.Stat(app)
	if c.back {
		if missing == nil {
			return errors.New("the older Yoru is back, but the new app is still there")
		}
		return c.leftovers(dir)
	}
	if missing != nil {
		return fmt.Errorf("the new app is missing: %w", missing)
	}
	said := exec.Command(app, "--version")
	said.Env = c.env
	out, err := said.Output()
	if err != nil || strings.TrimSpace(string(out)) != c.to {
		return fmt.Errorf("the new app says %q: %w", out, err)
	}
	fmt.Println("the new app", c.to, "is beside it and runs")
	return c.leftovers(dir)
}

func (c *check) leftovers(dir string) error {
	dirs := []string{dir, filepath.Dir(c.exe)}
	if at := strings.Index(filepath.ToSlash(dir), ".app/"); at >= 0 {
		dirs = append(dirs, filepath.Dir(dir[:at+len(".app")]))
	}
	for _, dir := range dirs {
		list, err := os.ReadDir(dir)
		if err != nil {
			return err
		}
		for _, e := range list {
			name := e.Name()
			for _, end := range []string{".old", ".new", ".failed", ".mover", ".pair", ".starts"} {
				if strings.HasSuffix(name, end) {
					return fmt.Errorf("left behind: %s", filepath.Join(dir, name))
				}
			}
			if strings.HasPrefix(name, ".yoru-") || strings.HasPrefix(name, ".Yoru") {
				return fmt.Errorf("left behind: %s", filepath.Join(dir, name))
			}
		}
	}
	fmt.Println("nothing is left behind")
	return nil
}

func (c *check) update() error {
	if err := c.ask("POST", "/api/update/check", map[string]any{}, nil); err != nil {
		return err
	}
	asked := false
	for end := time.Now().Add(2 * time.Minute); time.Now().Before(end); time.Sleep(200 * time.Millisecond) {
		var st struct {
			Stage, Error, CheckError string
			Available                bool
		}
		if err := c.ask("GET", "/api/update", nil, &st); err != nil {
			return err
		}
		switch {
		case st.Stage == "ready":
			fmt.Println("the update is downloaded and its signature is right")
			return c.ask("POST", "/api/update/restart", map[string]any{}, nil)
		case st.Stage == "failed" || st.CheckError != "" && !st.Available:
			return fmt.Errorf("the update failed: %s %s", st.Error, st.CheckError)
		case st.Available && !asked:
			asked = true
			if err := c.ask("POST", "/api/update/download", map[string]any{}, nil); err != nil {
				return err
			}
		}
	}
	return errors.New("the update never got ready")
}

func (c *check) settings() (map[string]any, error) {
	var out struct{ Effective map[string]any }
	err := c.ask("GET", "/api/prefs", nil, &out)
	if err == nil && fmt.Sprint(out.Effective["subtitle.raise"]) != "true" {
		err = errors.New("the setting changed before the update is not there")
	}
	return out.Effective, err
}

func (c *check) serves(version string, within time.Duration) error {
	said := ""
	for end := time.Now().Add(within); time.Now().Before(end); time.Sleep(200 * time.Millisecond) {
		var health struct{ Version string }
		if c.ask("GET", "/api/health", nil, &health) == nil {
			if said = health.Version; said == version {
				return nil
			}
		}
	}
	return fmt.Errorf("Yoru %s doesn't run; what answers is %q", version, said)
}

func (c *check) ask(method, route string, body, into any) error {
	var send io.Reader
	if body != nil {
		raw, err := json.Marshal(body)
		if err != nil {
			return err
		}
		send = bytes.NewReader(raw)
	}
	req, err := http.NewRequest(method, c.base+route, send)
	if err != nil {
		return err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Origin", c.base)
	res, err := (&http.Client{Timeout: 40 * time.Second}).Do(req)
	if err != nil {
		return err
	}
	defer res.Body.Close()
	raw, err := io.ReadAll(res.Body)
	if err != nil {
		return err
	}
	if res.StatusCode/100 != 2 {
		return fmt.Errorf("%s %s: HTTP %d %s", method, route, res.StatusCode, raw)
	}
	if into == nil {
		return nil
	}
	return json.Unmarshal(raw, into)
}

type server struct {
	URL string
	*http.Server
}

func (c *check) github(key ed25519.PrivateKey) (*server, error) {
	list, err := os.ReadDir(c.files)
	if err != nil {
		return nil, err
	}
	var sums strings.Builder
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return nil, err
	}
	url := "http://" + l.Addr().String()
	type asset struct {
		Name string `json:"name"`
		URL  string `json:"browser_download_url"`
	}
	var assets []asset
	for _, e := range list {
		body, err := os.ReadFile(filepath.Join(c.files, e.Name()))
		if err != nil {
			return nil, err
		}
		sum := sha256.Sum256(body)
		fmt.Fprintf(&sums, "%s  %s\n", hex.EncodeToString(sum[:]), e.Name())
		assets = append(assets, asset{e.Name(), url + "/dl/" + e.Name()})
	}
	signed := []byte(sums.String())
	assets = append(assets, asset{"SHA256SUMS.txt", url + "/sums"}, asset{"SHA256SUMS.txt.sig", url + "/sig"})
	release := map[string]any{"tag_name": "v" + c.to, "body": "A test.", "published_at": time.Now(), "assets": assets}
	answer := func(w http.ResponseWriter, v any) {
		w.Header().Set("Content-Type", "application/json")
		json.NewEncoder(w).Encode(v)
	}
	mux := http.NewServeMux()
	mux.HandleFunc("/repos/Tons-7/yoru/releases/latest", func(w http.ResponseWriter, _ *http.Request) { answer(w, release) })
	mux.HandleFunc("/repos/Tons-7/yoru/releases", func(w http.ResponseWriter, _ *http.Request) { answer(w, []any{release}) })
	mux.HandleFunc("/sums", func(w http.ResponseWriter, _ *http.Request) { w.Write(signed) })
	mux.HandleFunc("/sig", func(w http.ResponseWriter, _ *http.Request) { w.Write(ed25519.Sign(key, signed)) })
	mux.Handle("/dl/", http.StripPrefix("/dl/", http.FileServer(http.Dir(c.files))))
	s := &http.Server{Handler: mux}
	go s.Serve(l)
	return &server{url, s}, nil
}
