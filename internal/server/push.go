package server

import (
	"cmp"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strings"
	"time"

	"yoru/internal/push"
	"yoru/internal/store"
)

var pushHosts = []string{".fcm.googleapis.com", ".android.googleapis.com", ".push.services.mozilla.com", ".push.apple.com", ".notify.windows.com"}

func pushEndpointOK(endpoint string) bool {
	u, err := url.Parse(endpoint)
	if err != nil || u.Scheme != "https" || u.User != nil || u.Port() != "" {
		return false
	}
	host := "." + strings.ToLower(u.Hostname())
	for _, suffix := range pushHosts {
		if strings.HasSuffix(host, suffix) {
			return true
		}
	}
	return false
}

type pushBody struct {
	Endpoint string `json:"endpoint"`
	Keys     struct {
		P256dh string `json:"p256dh"`
		Auth   string `json:"auth"`
	} `json:"keys"`
}

func (s *Server) pushKey(w http.ResponseWriter, r *http.Request) {
	if s.push == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "alerts are not available"})
		return
	}
	send(w, http.StatusOK, map[string]any{"publicKey": s.push.PublicKey()})
}

func (s *Server) pushSubscribe(w http.ResponseWriter, r *http.Request) {
	var body pushBody
	if json.NewDecoder(http.MaxBytesReader(w, r.Body, 8<<10)).Decode(&body) != nil || !pushEndpointOK(body.Endpoint) {
		send(w, http.StatusBadRequest, map[string]any{"error": "not a browser push subscription"})
		return
	}
	p256dh, perr := base64.RawURLEncoding.DecodeString(strings.TrimRight(body.Keys.P256dh, "="))
	auth, aerr := base64.RawURLEncoding.DecodeString(strings.TrimRight(body.Keys.Auth, "="))
	if perr != nil || aerr != nil || len(p256dh) != 65 || len(auth) != 16 {
		send(w, http.StatusBadRequest, map[string]any{"error": "the subscription's keys are malformed"})
		return
	}
	sub := store.PushSubscription{
		Endpoint: body.Endpoint, Origin: requestOrigin(r),
		P256dh: base64.RawURLEncoding.EncodeToString(p256dh), Auth: base64.RawURLEncoding.EncodeToString(auth),
		Paired: !fromHost(r),
	}
	sub.Device = requestDevice(r)
	if err := s.store.SavePushSubscription(r.Context(), sub); err != nil {
		s.fail(w, "save push subscription", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"subscribed": true})
}

func (s *Server) pushUnsubscribe(w http.ResponseWriter, r *http.Request) {
	var body pushBody
	if json.NewDecoder(http.MaxBytesReader(w, r.Body, 8<<10)).Decode(&body) != nil || body.Endpoint == "" {
		send(w, http.StatusBadRequest, map[string]any{"error": "endpoint is required"})
		return
	}
	if err := s.store.DeletePushSubscription(r.Context(), body.Endpoint); err != nil {
		s.fail(w, "remove push subscription", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"subscribed": false})
}

const alertsAgain = "This device stopped getting alerts. Turn alerts off and on again on this device."

func (s *Server) pushTest(w http.ResponseWriter, r *http.Request) {
	var body pushBody
	if s.push == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "alerts aren't available here"})
		return
	}
	if json.NewDecoder(http.MaxBytesReader(w, r.Body, 8<<10)).Decode(&body) != nil {
		send(w, http.StatusBadRequest, map[string]any{"error": "endpoint is required"})
		return
	}
	subs, err := s.store.PushSubscriptions(r.Context())
	if err != nil {
		s.fail(w, "push subscriptions", err)
		return
	}
	for _, sub := range subs {
		if sub.Endpoint != body.Endpoint {
			continue
		}
		ctx, cancel := context.WithTimeout(r.Context(), 30*time.Second)
		defer cancel()
		if err := s.push.SendTo(ctx, sub, push.Alert{
			Title: "Yoru", Body: "Alerts reach this device, even with Yoru closed.", Tag: "yoru-test", Path: "/",
		}); err != nil {
			s.log.Warn("send a test alert", "err", err)
			why := "The alert couldn't be sent. Check the connection of the computer running Yoru and try again."
			if errors.Is(err, push.ErrGone) {
				why = alertsAgain
			}
			send(w, http.StatusBadGateway, map[string]any{"error": why})
			return
		}
		send(w, http.StatusOK, map[string]any{"sent": true})
		return
	}
	send(w, http.StatusNotFound, map[string]any{"error": alertsAgain})
}

func requestOrigin(r *http.Request) string {
	if o := r.Header.Get("Origin"); o != "" {
		if u, err := url.Parse(o); err == nil && u.Host != "" {
			return u.Scheme + "://" + u.Host
		}
	}
	scheme, host := "http", r.Host
	if secureRequest(r) {
		scheme = "https"
	}
	if isLoopback(r.RemoteAddr) && relayed(r) {
		forwarded, _, _ := strings.Cut(r.Header.Get("X-Forwarded-Host"), ",")
		host = cmp.Or(strings.TrimSpace(forwarded), host)
	}
	return scheme + "://" + host
}

func ReleaseAlert(ctx context.Context, st *store.Store, n store.Notification) (push.Alert, bool) {
	if n.AnimeID == nil {
		return push.Alert{}, false
	}
	switch n.Kind {
	case store.NotifyRelease:
	case store.NotifyDelay, store.NotifySeason:
		unread, _ := st.UnreadCount(ctx)
		a := push.Alert{
			Title: n.Title, Body: n.Body, Tag: fmt.Sprintf("yoru-%d", n.ID),
			Path: fmt.Sprintf("/anime/%d", *n.AnimeID), Image: st.BannerOf(ctx, *n.AnimeID), Badge: unread,
		}
		if n.Kind == store.NotifySeason {
			a.Actions, a.AnimeID = []string{"follow", "plan"}, *n.AnimeID
		}
		if at, ok := n.Payload["nowAt"].(int64); ok && n.Kind == store.NotifyDelay {
			a.NewDate = at
		}
		return a, true
	default:
		return push.Alert{}, false
	}
	episode := 1
	if n.Episode != nil && *n.Episode > 0 {
		episode = *n.Episode
	}
	title := st.ShownTitle(ctx, *n.AnimeID)
	if title == "" {
		title = "Yoru"
	}
	unread, _ := st.UnreadCount(ctx)
	return push.Alert{
		Title: title, Body: n.Title, Tag: fmt.Sprintf("yoru-%d", n.ID),
		Path:  fmt.Sprintf("/watch/%d/%d", *n.AnimeID, episode),
		Image: st.BannerOf(ctx, *n.AnimeID), Badge: unread,
		Actions: []string{"download", "upnext"}, AnimeID: *n.AnimeID, Episode: episode,
	}, true
}
