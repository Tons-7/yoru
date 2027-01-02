package server

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"io"
	"net/http"
	"strconv"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/library"
	"yoru/internal/store"
)

func (s *Server) anilistCreds(ctx context.Context) (id, secret string) {
	id, _ = s.store.Setting(ctx, "anilist.client_id")
	if id == "" {
		return s.cfg.AniList.ClientID, s.cfg.AniList.ClientSecret
	}
	secret, _ = s.store.Setting(ctx, "anilist.client_secret")
	return id, secret
}

const (
	askedSetting  = "anilist.asked"
	returnSetting = "anilist.return.token"
	askedFor      = 15 * time.Minute
)

func (s *Server) comesStraightBack(clientID string) bool {
	return clientID == "" && s.cfg.RedirectURI() == anilist.YoruReturnURI
}

func (s *Server) askedAniList(ctx context.Context) bool {
	at, err := s.store.SettingInt(ctx, askedSetting)
	since := time.Since(time.Unix(int64(at), 0))
	return err == nil && at > 0 && since >= 0 && since < askedFor
}

func (s *Server) authLogin(w http.ResponseWriter, r *http.Request) {
	if !sameOrigin(r) {
		send(w, http.StatusForbidden, map[string]any{"error": "Start the sign-in from Yoru itself."})
		return
	}
	clientID, _ := s.anilistCreds(r.Context())
	if s.comesStraightBack(clientID) {
		s.rememberBack(r)
		asked, state := strconv.FormatInt(time.Now().Unix(), 10), randomHex()
		err := s.store.SetSettings(r.Context(), map[string]string{askedSetting: asked, returnSetting: state, "anilist.state": ""})
		if err != nil {
			s.fail(w, "auth state", err)
			return
		}
		http.Redirect(w, r, s.anilist.AuthorizeTokenURL(anilist.YoruReturnClientID, state), http.StatusFound)
		return
	}
	if clientID == "" {
		send(w, http.StatusPreconditionFailed, map[string]any{
			"error":    "add your AniList client id and secret in Settings first",
			"register": "https://anilist.co/settings/developer",
			"redirect": s.cfg.RedirectURI(),
		})
		return
	}

	state := randomHex()
	s.rememberBack(r)
	if err := s.store.SetSetting(r.Context(), "anilist.state", state); err != nil {
		s.fail(w, "auth state", err)
		return
	}
	http.Redirect(w, r, s.anilist.AuthorizeURL(clientID, s.cfg.RedirectURI(), state), http.StatusFound)
}

func (s *Server) authCancel(w http.ResponseWriter, r *http.Request) {
	err := s.store.SetSettings(r.Context(), map[string]string{
		askedSetting: "", returnSetting: "", "anilist.state": "", "mal.state": "", "mal.verifier.token": "",
	})
	if err != nil {
		s.fail(w, "cancel the sign-in", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"ok": true})
}

func (s *Server) authCallback(w http.ResponseWriter, r *http.Request) {
	ctx := r.Context()

	want, _ := s.store.Setting(ctx, "anilist.state")
	if want == "" && s.askedAniList(ctx) {
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.Header().Set("Cache-Control", "no-store")
		w.Header().Set("Referrer-Policy", "no-referrer")
		io.WriteString(w, returnPage)
		return
	}
	if got := r.URL.Query().Get("state"); want == "" || got != want {
		s.connectFailed(w, r, "anilist", connectExpired)
		return
	}
	s.store.SetSetting(ctx, "anilist.state", "")

	code := r.URL.Query().Get("code")
	if code == "" {
		s.connectFailed(w, r, "anilist", connectDeclined)
		return
	}

	clientID, clientSecret := s.anilistCreds(ctx)
	token, err := s.anilist.Exchange(ctx, clientID, clientSecret, s.cfg.RedirectURI(), code)
	if err != nil {
		s.log.Error("token exchange", "err", err)
		why := connectRefused
		if errors.Is(err, anilist.ErrUnreachable) {
			why = connectAway
		}
		s.connectFailed(w, r, "anilist", why)
		return
	}
	if _, err := s.connectAniList(ctx, token); err != nil {
		s.log.Error("anilist connect", "err", err)
		s.connectFailed(w, r, "anilist", notConnected(err))
		return
	}
	http.Redirect(w, r, s.afterConnect(ctx, "anilist"), http.StatusFound)
}

func (s *Server) authReturned(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Token string `json:"token"`
		State string `json:"state"`
		Sure  bool   `json:"sure"`
	}
	if !decode(w, r, &body) {
		return
	}
	ctx := r.Context()
	asked := s.askedAniList(ctx)
	want, _ := s.store.Setting(ctx, returnSetting)
	token, ok := anilist.PastedToken(body.Token)
	var unknown error
	if asked && ok && body.State == "" && !body.Sure {
		viewer, err := s.anilist.ViewerWith(ctx, token.AccessToken)
		if err == nil {
			send(w, http.StatusOK, map[string]any{"ask": viewer.Name})
			return
		}
		unknown = err
	}
	if err := s.store.SetSettings(ctx, map[string]string{askedSetting: "", returnSetting: ""}); err != nil {
		s.fail(w, "auth state", err)
		return
	}
	why := ""
	switch {
	case !asked, body.State != "" && body.State != want:
		why = connectExpired
	case !ok:
		why = connectDeclined
	case unknown != nil:
		why = notConnected(unknown)
	default:
		if _, err := s.connectAniList(ctx, token); err != nil {
			s.log.Error("anilist connect", "err", err)
			why = notConnected(err)
		}
	}
	back := s.takeBack(ctx)
	next := s.connectedPlace(back, "anilist")
	if why != "" {
		s.log.Warn("sign-in failed", "provider", "anilist", "why", why)
		next = s.failedPlace(back, "anilist", why)
	}
	if back == "app" {
		next = signedInPlace("anilist", why)
	}
	send(w, http.StatusOK, map[string]any{"next": next})
}

const returnPage = `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="theme-color" content="#0b0c10">
<title>Yoru</title><style>
body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0c10;color:#d6dbe6;font:16px/1.5 system-ui,sans-serif}
main{max-width:22rem;padding:2rem;text-align:center}h1{font-size:1.25rem;margin:0 0 .5rem}p{margin:0;color:#8b93a7}
div{display:flex;gap:.75rem;justify-content:center;margin-top:1.5rem}
button{min-height:44px;padding:0 1.25rem;border:0;border-radius:10px;background:#1c2230;color:#d6dbe6;font:inherit;cursor:pointer}
button.main{background:#2f6fe4;color:#fff}button:focus-visible{outline:2px solid #9dc1ff;outline-offset:2px}
</style></head><body><main aria-live="polite"><h1>Signing you in</h1><p>One moment.</p></main>
<script>
const given=new URLSearchParams(location.hash.slice(1)),main=document.querySelector('main')
history.replaceState(null,'',location.pathname)
const say=(title,words)=>{document.querySelector('h1').textContent=title;document.querySelector('p').textContent=words}
const button=(words,act)=>{const made=document.createElement('button');made.textContent=words;made.onclick=act;return made}
const ask=name=>{
say('Connect '+name+'?','Only connect if you just signed in to AniList as '+name+'.')
const row=document.createElement('div')
const answered=sure=>{row.remove();say('Signing you in','One moment.');if(!sure)given.delete('access_token');give(sure)}
const yes=button('Connect',()=>answered(true));yes.className='main'
row.append(button('Cancel',()=>answered(false)),yes);main.append(row)}
const give=sure=>fetch('/callback',{method:'POST',headers:{'Content-Type':'application/json'},
body:JSON.stringify({token:given.get('access_token')||'',state:given.get('state')||'',sure})})
.then(answer=>{if(!answer.ok)throw 0;return answer.json()}).then(answer=>answer.ask?ask(answer.ask):location.replace(answer.next))
.catch(()=>say("Yoru isn't answering",'Go back to Yoru and connect again.'))
give(false)
</script></body></html>`

const (
	connectDeclined = "declined"
	connectExpired  = "expired"
	connectRefused  = "refused"
	connectAway     = "away"
)

func notConnected(err error) string {
	if refused, ok := errors.AsType[anilist.Errors](err); ok && refused.Unauthorized() {
		return connectRefused
	}
	return connectAway
}

func (s *Server) connectFailed(w http.ResponseWriter, r *http.Request, provider, why string) {
	s.log.Warn("sign-in failed", "provider", provider, "why", why)
	http.Redirect(w, r, s.failedPlace(s.takeBack(r.Context()), provider, why), http.StatusFound)
}

func (s *Server) failedPlace(back, provider, why string) string {
	place := "/settings?tab=Accounts"
	switch back {
	case "app":
		return s.backToApp(provider, why)
	case "setup":
		place = "/setup?step=account"
	}
	return place + "&failed=" + provider + "&why=" + why
}

func (s *Server) rememberBack(r *http.Request) {
	back := ""
	if from := r.URL.Query().Get("from"); from == "setup" || from == "app" {
		back = from
	}
	s.store.SetSetting(r.Context(), "auth.back", back)
}

func (s *Server) takeBack(ctx context.Context) string {
	back, _ := s.store.Setting(ctx, "auth.back")
	s.store.SetSetting(ctx, "auth.back", "")
	if s.owner.Needed() {
		return "app"
	}
	return back
}

func (s *Server) afterConnect(ctx context.Context, provider string) string {
	return s.connectedPlace(s.takeBack(ctx), provider)
}

func (s *Server) connectedPlace(back, provider string) string {
	switch back {
	case "app":
		return s.backToApp(provider, "")
	case "setup":
		return "/setup?step=account"
	}
	return "/settings?connected=" + provider
}

func (s *Server) signedIn(w http.ResponseWriter, r *http.Request) {
	provider := r.PathValue("provider")
	name, known := map[string]string{"anilist": "AniList", "mal": "MyAnimeList"}[provider]
	if !known {
		http.NotFound(w, r)
		return
	}
	title, detail, link := "You're signed in to "+name, "Go back to Yoru. You can close this tab.", "yoru://signed-in/"+provider
	switch why := r.URL.Query().Get("why"); why {
	case "":
	case connectDeclined, connectExpired, connectRefused, connectAway:
		title, detail = name+" didn't sign you in", "Go back to Yoru to see why and try again."
		link += "?why=" + why
	default:
		http.NotFound(w, r)
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.Write([]byte(signedInPage(title, detail, link)))
}

func signedInPage(title, detail, link string) string {
	return `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="theme-color" content="#0b0c10">
<title>Yoru</title><style>
body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0c10;color:#d6dbe6;font:16px/1.5 system-ui,sans-serif}
main{max-width:22rem;padding:2rem;text-align:center}h1{font-size:1.25rem;margin:0 0 .5rem}p{margin:0;color:#8b93a7}
a{display:inline-flex;align-items:center;min-height:44px;margin-top:1.25rem;padding:0 1.25rem;border-radius:.75rem;background:#d6dbe6;color:#0b0c10;font-weight:600;text-decoration:none}
a:focus-visible{outline:2px solid #fff;outline-offset:3px}
</style></head><body><main><h1>` + title + `</h1><p>` + detail + `</p><a href="` + link + `">Open Yoru</a></main>
<script>location.href=document.querySelector('a').href</script></body></html>`
}

func (s *Server) authToken(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Token string `json:"token"`
	}
	if !decode(w, r, &body) {
		return
	}
	token, ok := anilist.PastedToken(body.Token)
	if !ok {
		send(w, http.StatusBadRequest, map[string]any{"error": "That isn't a token. Copy the whole code AniList shows."})
		return
	}
	viewer, err := s.connectAniList(r.Context(), token)
	if err != nil {
		s.log.Warn("anilist token", "err", err)
		if notConnected(err) == connectAway {
			send(w, http.StatusBadGateway, map[string]any{"error": "AniList isn't answering right now. Try the same code again in a minute."})
			return
		}
		send(w, http.StatusBadRequest, map[string]any{"error": "AniList didn't accept that code. Ask for a new one and paste it again."})
		return
	}
	send(w, http.StatusOK, map[string]any{"connected": true, "user": viewer.Name})
}

func (s *Server) connectAniList(ctx context.Context, token anilist.Token) (anilist.Viewer, error) {
	viewer, err := s.anilist.ViewerWith(ctx, token.AccessToken)
	if err != nil {
		return viewer, err
	}
	last := s.lastAniListUser(ctx)
	if last != "" && last != strconv.Itoa(viewer.ID) {
		if err := s.store.KeepFavourites(ctx); err != nil {
			return viewer, err
		}
		if err := s.store.ForgetPushed(ctx, store.AniListTracker); err != nil {
			return viewer, err
		}
	}
	err = s.store.SetSettings(ctx, map[string]string{
		"anilist.last_user":      strconv.Itoa(viewer.ID),
		"anilist.token":          token.AccessToken,
		"anilist.expires_at":     strconv.FormatInt(token.ExpiresAt().Unix(), 10),
		"anilist.user_id":        strconv.Itoa(viewer.ID),
		"anilist.user_name":      viewer.Name,
		"anilist.avatar":         viewer.Avatar.Medium,
		"anilist.score_fmt":      viewer.MediaListOptions.ScoreFormat,
		library.AuthErrorSetting: "",
	})
	if err != nil {
		return viewer, err
	}
	s.anilist.SetToken(token.AccessToken)
	s.log.Info("anilist connected", "user", viewer.Name, "id", viewer.ID)

	if s.importer != nil {
		go func() {
			ctx, cancel := context.WithTimeout(anilist.Background(context.Background()), 5*time.Minute)
			defer cancel()
			if _, err := s.importer.Run(ctx, viewer.ID, store.ImportMerge); err != nil {
				s.log.Warn("anilist import", "err", err)
			}
		}()
	}
	return viewer, nil
}

func (s *Server) lastAniListUser(ctx context.Context) string {
	if id, _ := s.store.Setting(ctx, "anilist.user_id"); id != "" {
		return id
	}
	id, _ := s.store.Setting(ctx, "anilist.last_user")
	return id
}

func (s *Server) authLogout(w http.ResponseWriter, r *http.Request) {
	err := s.store.SetSettings(r.Context(), map[string]string{
		"anilist.last_user":      s.lastAniListUser(r.Context()),
		"anilist.token":          "",
		"anilist.expires_at":     "",
		"anilist.user_id":        "",
		"anilist.user_name":      "",
		"anilist.avatar":         "",
		"anilist.score_fmt":      "",
		"anilist.state":          "",
		askedSetting:             "",
		library.AuthErrorSetting: "",
	})
	if err != nil {
		s.fail(w, "anilist logout", err)
		return
	}

	s.anilist.SetToken("")

	s.log.Info("anilist disconnected")
	send(w, http.StatusOK, map[string]any{"connected": false})
}

func (s *Server) sync(w http.ResponseWriter, r *http.Request) {
	ctx := r.Context()
	userID, err := s.store.SettingInt(ctx, "anilist.user_id")
	if err != nil || userID == 0 {
		send(w, http.StatusPreconditionFailed, map[string]any{"error": "not connected to anilist"})
		return
	}

	mode := store.ImportMode(r.URL.Query().Get("mode"))
	if mode == "" {
		mode = store.ImportMerge
	}

	result, err := s.importer.Run(ctx, userID, mode)
	if err != nil {
		s.fail(w, "import", err)
		return
	}
	send(w, http.StatusOK, result)
}

func randomHex() string {
	b := make([]byte, 16)
	rand.Read(b)
	return hex.EncodeToString(b)
}
