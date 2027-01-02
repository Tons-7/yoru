package server

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/indexer"
	"yoru/internal/library"
	"yoru/internal/store"
)

const (
	setupKind    = "yoru.setup"
	setupVersion = 1

	partSites   = "sites"
	partAniList = "anilist"
	partProfile = "profile"
	partJimaku  = "jimaku"
	partChoices = "choices"
	partList    = "list"
)

var setupParts = []string{partSites, partAniList, partProfile, partJimaku, partChoices, partList}

type carriedAccount struct {
	ID        string `json:"id"`
	Name      string `json:"name"`
	Token     string `json:"token"`
	ExpiresAt int64  `json:"expiresAt"`
}

type carriedSetup struct {
	Kind     string              `json:"kind"`
	Version  int                 `json:"version"`
	From     string              `json:"from"`
	Sites    []indexer.Site      `json:"sites,omitempty"`
	AniList  *carriedAccount     `json:"anilist,omitempty"`
	Name     string              `json:"name,omitempty"`
	NameFrom string              `json:"nameFrom,omitempty"`
	Picture  string              `json:"picture,omitempty"`
	Jimaku   string              `json:"jimaku,omitempty"`
	Choices  map[string]string   `json:"choices,omitempty"`
	Entries  []store.ExportEntry `json:"entries,omitempty"`
}

type carriedPart struct {
	ID       string `json:"id"`
	Count    int    `json:"count,omitempty"`
	Name     string `json:"name,omitempty"`
	Replaces string `json:"replaces,omitempty"`
	Same     bool   `json:"same,omitempty"`
	Account  bool   `json:"account,omitempty"`
	Goes     string `json:"goes,omitempty"`
	GoesMAL  string `json:"goesMal,omitempty"`
	On       bool   `json:"on"`
}

var ownToEachDevice = []string{
	"autodownload.", "cache.", "cast.", "discord.", "downloads.", "power.", "seadex.", "settings.", "sync.", "update.",
	"window.", "playback.anime4k", "playback.boost", "playback.gpu_", "playback.headphones", "playback.mpv_",
	"playback.night", "playback.player", "playback.smooth", "playback.voice", "quality.codec", "notify.enabled",
}

func travels(key string) bool {
	_, known := store.Defaults[key]
	return known && !slices.ContainsFunc(ownToEachDevice, func(own string) bool { return strings.HasPrefix(key, own) })
}

func thisDevice() string {
	switch runtime.GOOS {
	case "android":
		return "Android device"
	case "darwin":
		return "Mac"
	case "windows":
		return "Windows PC"
	}
	return "Linux PC"
}

func (s *Server) setupSettings(ctx context.Context) (map[string]string, error) {
	values, err := s.store.Settings(ctx)
	if err != nil {
		return nil, err
	}
	for _, key := range []string{"anilist.token", "mal.token", jimakuKey} {
		if values[key], err = s.store.Setting(ctx, key); err != nil {
			return nil, err
		}
	}
	return values, nil
}

func signedInToAniList(values map[string]string) bool {
	expires, _ := strconv.ParseInt(values["anilist.expires_at"], 10, 64)
	return values["anilist.token"] != "" && values[library.AuthErrorSetting] == "" && (expires == 0 || expires > time.Now().Unix())
}

func (s *Server) ownSetup(ctx context.Context) (*carriedSetup, error) {
	values, err := s.setupSettings(ctx)
	if err != nil {
		return nil, err
	}
	out := &carriedSetup{Kind: setupKind, Version: setupVersion, From: thisDevice(), Jimaku: values[jimakuKey]}
	sites, _, err := LoadSites(ctx, s.store, s.cfg)
	if err != nil {
		s.log.Warn("release sites left out of the copied setup", "err", err)
	}
	for _, site := range sites {
		if _, err := indexer.Build(site.Type, site.URL, site.Adult); err == nil {
			out.Sites = append(out.Sites, site)
		}
	}
	if signedInToAniList(values) {
		expires, _ := strconv.ParseInt(values["anilist.expires_at"], 10, 64)
		out.AniList = &carriedAccount{
			ID: values["anilist.user_id"], Name: values["anilist.user_name"], Token: values["anilist.token"], ExpiresAt: expires,
		}
	}
	out.Name, out.NameFrom, out.Picture = values[nameSetting], values[nameFrom], values[avatarSetting]
	out.Choices = map[string]string{}
	for key, usual := range store.Defaults {
		if travels(key) {
			out.Choices[key] = cmp.Or(values[key], usual)
		}
	}
	if out.Entries, err = s.store.ExportLibrary(ctx); err != nil {
		return nil, err
	}
	return out, nil
}

var (
	errNotASetup = errors.New("That device sent something Yoru can't read. Update Yoru on both devices and try again.")
	errNewSetup  = errors.New("That device has a newer Yoru. Update Yoru here first.")
)

func readSetup(raw []byte) (*carriedSetup, error) {
	var setup carriedSetup
	if json.Unmarshal(raw, &setup) != nil || setup.Kind != setupKind {
		return nil, errNotASetup
	}
	if setup.Version > setupVersion {
		return nil, errNewSetup
	}
	setup.From, setup.Name = cleanName(setup.From, ""), cleanName(setup.Name, "")
	setup.Jimaku = strings.TrimSpace(setup.Jimaku)
	if _, _, ok := parseAvatar(setup.Picture); !ok {
		setup.Picture = ""
	}
	if setup.AniList != nil {
		setup.AniList.Name = cleanName(setup.AniList.Name, "")
	}
	return &setup, nil
}

func siteKey(site indexer.Site) string {
	return strings.ToLower(strings.TrimRight(site.Type+" "+site.URL, "/")) + " " + strconv.FormatBool(site.Adult)
}

func (s *Server) newSites(ctx context.Context, setup *carriedSetup) (now, added []indexer.Site, err error) {
	now, _, err = LoadSites(ctx, s.store, s.cfg)
	if err != nil && !unreadableSites(err) {
		return nil, nil, err
	}
	known := map[string]bool{}
	for _, site := range now {
		known[siteKey(site)] = true
	}
	for _, site := range setup.Sites {
		cleaned, err := cleanSites([]indexer.Site{site})
		if err != nil || known[siteKey(cleaned[0])] {
			continue
		}
		known[siteKey(cleaned[0])] = true
		added = append(added, cleaned[0])
	}
	return now, added, nil
}

func (s *Server) newChoices(ctx context.Context, setup *carriedSetup) (changes map[string]string, replaced int, err error) {
	prefs, err := s.store.Prefs(ctx, 0)
	if err != nil {
		return nil, 0, err
	}
	changes = map[string]string{}
	for key, value := range setup.Choices {
		if !travels(key) || value == "" && store.Defaults[key] != "" || value == prefs.String(key) || len(value) > listSettingMax || s.badPref(key, value) != nil {
			continue
		}
		changes[key] = value
		if prefs.String(key) != store.Defaults[key] {
			replaced++
		}
	}
	return changes, replaced, nil
}

func (s *Server) setupView(ctx context.Context, setup *carriedSetup) ([]carriedPart, error) {
	values, err := s.setupSettings(ctx)
	if err != nil {
		return nil, err
	}
	parts := []carriedPart{}
	if len(setup.Sites) > 0 {
		_, added, err := s.newSites(ctx, setup)
		if err != nil {
			return nil, err
		}
		parts = append(parts, carriedPart{ID: partSites, Count: len(added), Same: len(added) == 0, On: len(added) > 0})
	}
	account := setup.AniList
	if account != nil {
		part := carriedPart{ID: partAniList, Name: account.Name}
		switch {
		case values["anilist.token"] == "":
		case values["anilist.user_id"] == account.ID:
			part.Same = signedInToAniList(values)
		default:
			part.Replaces = cmp.Or(values["anilist.user_name"], "the account you have")
		}
		part.On = !part.Same && part.Replaces == ""
		parts = append(parts, part)
	}
	if setup.Name != "" || setup.Picture != "" {
		part := carriedPart{ID: partProfile, Name: setup.Name}
		newName := setup.Name != "" && setup.Name != values[nameSetting]
		newPicture := setup.Picture != "" && setup.Picture != values[avatarSetting]
		part.Same = !newName && !newPicture
		var replaced []string
		if newName && values[nameSetting] != "" {
			replaced = append(replaced, values[nameSetting])
		}
		if newPicture && values[avatarSetting] != "" {
			replaced = append(replaced, "your picture")
		}
		part.Replaces = strings.Join(replaced, " and ")
		part.On = !part.Same && part.Replaces == ""
		parts = append(parts, part)
	}
	if setup.Jimaku != "" {
		held := values[jimakuKey]
		part := carriedPart{ID: partJimaku, Same: held == setup.Jimaku, On: held == ""}
		if held != "" && !part.Same {
			part.Replaces = "the key you have"
		}
		parts = append(parts, part)
	}
	if len(setup.Choices) > 0 {
		changes, replaced, err := s.newChoices(ctx, setup)
		if err != nil {
			return nil, err
		}
		part := carriedPart{ID: partChoices, Count: len(changes), Same: len(changes) == 0}
		if replaced > 0 {
			part.Replaces = strconv.Itoa(replaced)
		}
		part.On = !part.Same && replaced == 0
		parts = append(parts, part)
	}
	if len(setup.Entries) > 0 {
		_, fresh, err := s.mergedEntries(ctx, setup)
		if err != nil {
			return nil, err
		}
		toMAL := connectedAs(values, "mal", "MyAnimeList")
		goes := connectedAs(values, "anilist", "AniList")
		if goes != "" && toMAL != "" {
			goes += " and "
		}
		goes += toMAL
		parts = append(parts, carriedPart{
			ID: partList, Count: len(setup.Entries), Same: fresh == 0, Account: account != nil, Goes: goes, GoesMAL: toMAL,
			On: account == nil && goes == "" && fresh > 0,
		})
	}
	return parts, nil
}

func connectedAs(values map[string]string, account, site string) string {
	if values[account+".token"] == "" {
		return ""
	}
	if name := values[account+".user_name"]; name != "" {
		return name + "'s " + site
	}
	return "your " + site
}

func (s *Server) takeSetup(ctx context.Context, setup *carriedSetup, parts []string) map[string]string {
	take := map[string]func(context.Context, *carriedSetup) error{
		partSites: s.takeSites, partAniList: s.takeAniList, partProfile: s.takeProfile,
		partJimaku: s.takeJimaku, partChoices: s.takeChoices, partList: s.takeList,
	}
	failed := map[string]string{}
	for _, part := range setupParts {
		if !slices.Contains(parts, part) {
			continue
		}
		if err := take[part](ctx, setup); err != nil {
			s.log.Warn("copied setup", "part", part, "err", err)
			failed[part] = partFault(err)
			continue
		}
		s.log.Info("setup copied from another device", "part", part)
	}
	return failed
}

type partError string

func (e partError) Error() string { return string(e) }

func partFault(err error) string {
	if words, ok := errors.AsType[partError](err); ok {
		return string(words)
	}
	return "Yoru couldn't save this. Try again."
}

func (s *Server) takeSites(ctx context.Context, setup *carriedSetup) error {
	now, added, err := s.newSites(ctx, setup)
	if err != nil || len(added) == 0 {
		return err
	}
	if len(now)+len(added) > maxSites {
		return partError(fmt.Sprintf("Yoru holds at most %d sites. Remove some here first.", maxSites))
	}
	return s.keepSites(ctx, slices.Concat(now, added))
}

func (s *Server) takeAniList(ctx context.Context, setup *carriedSetup) error {
	account := setup.AniList
	if account == nil {
		return nil
	}
	token, ok := anilist.PastedToken(account.Token)
	if account.ExpiresAt > 0 {
		token.ExpiresIn = int(account.ExpiresAt - time.Now().Unix())
	}
	if !ok || token.ExpiresIn <= 0 {
		return partError("That sign-in has run out. Connect AniList here instead.")
	}
	ctx, cancel := context.WithTimeout(ctx, carryAccount)
	defer cancel()
	if _, err := s.connectAniList(ctx, token); err != nil {
		if refused, ok := errors.AsType[anilist.Errors](err); ok && refused.Unauthorized() {
			return partError("AniList didn't accept that sign-in. Connect AniList here instead.")
		}
		s.log.Warn("copied anilist account", "err", err)
		return partError("AniList isn't answering right now. Try again in a minute.")
	}
	return nil
}

func (s *Server) takeProfile(ctx context.Context, setup *carriedSetup) error {
	values := map[string]string{}
	if setup.Name != "" {
		values[nameSetting] = setup.Name
		if slices.Contains([]string{"own", "anilist", "mal"}, setup.NameFrom) {
			values[nameFrom] = setup.NameFrom
		}
	}
	if setup.Picture != "" {
		values[avatarSetting] = setup.Picture
	}
	return s.store.SetSettings(ctx, values)
}

func (s *Server) takeJimaku(ctx context.Context, setup *carriedSetup) error {
	if setup.Jimaku == "" {
		return nil
	}
	return s.store.SetSetting(ctx, jimakuKey, setup.Jimaku)
}

func (s *Server) takeChoices(ctx context.Context, setup *carriedSetup) error {
	changes, _, err := s.newChoices(ctx, setup)
	if err != nil || len(changes) == 0 {
		return err
	}
	if err := s.store.SetSettings(ctx, changes); err != nil {
		return err
	}
	rules := slices.ContainsFunc(slices.Collect(maps.Keys(changes)), releaseRule)
	if rules && s.prefetch != nil {
		s.prefetch.PrefsChanged()
	}
	if rules && s.watcher != nil {
		s.watcher.RulesChanged()
	}
	return nil
}

func releaseRule(key string) bool {
	return key == "audio.prefer" || strings.HasPrefix(key, "release.") || strings.HasPrefix(key, "quality.")
}

func (s *Server) mergedEntries(ctx context.Context, setup *carriedSetup) (merged []store.ExportEntry, fresh int, err error) {
	own, err := s.store.ExportLibrary(ctx)
	if err != nil {
		return nil, 0, err
	}
	here := make(map[int]store.ExportEntry, len(own))
	for _, entry := range own {
		here[entry.AnimeID] = entry
	}
	for _, entry := range setup.Entries {
		if !store.ValidStatus(entry.Status) {
			entry.Status = ""
		}
		entry.Progress, entry.Repeat, entry.Score = max(entry.Progress, 0), max(entry.Repeat, 0), min(max(entry.Score, 0), 100)
		if entry.AnimeID < 0 && entry.MalID != nil {
			id, known, err := s.store.AnimeIDByMAL(ctx, *entry.MalID)
			if err != nil {
				return nil, 0, err
			}
			if known {
				entry.AnimeID = id
			}
		}
		held, known := here[entry.AnimeID]
		if entry.AnimeID == 0 || known && !addsTo(held, &entry) {
			continue
		}
		merged = append(merged, entry)
	}
	return merged, len(merged), nil
}

func addsTo(held store.ExportEntry, entry *store.ExportEntry) bool {
	if held.Score > 0 {
		entry.Score = 0
	}
	if held.Note != "" {
		entry.Note = ""
	}
	entry.Favourite = entry.Favourite && !held.Favourite
	if keepsStatus(held, *entry) {
		entry.Status = ""
	}
	further := entry.Progress > held.Progress && (held.Status != store.StatusRepeating || entry.Repeat > held.Repeat)
	return further || entry.Status != "" || entry.Score > 0 || entry.Note != "" || entry.Favourite || entry.Repeat > held.Repeat
}

func keepsStatus(held, entry store.ExportEntry) bool {
	switch {
	case held.Status == "":
		return false
	case held.Status == entry.Status, held.Status == "COMPLETED" && entry.Status != store.StatusRepeating:
		return true
	case entry.Status == store.StatusRepeating:
		return entry.Repeat < held.Repeat
	case held.Status == store.StatusRepeating:
		return entry.Repeat <= held.Repeat
	case entry.Progress < held.Progress:
		return true
	case entry.Progress > held.Progress:
		return false
	}
	return held.Status != "PLANNING" && entry.Status != "COMPLETED"
}

func (s *Server) takeList(ctx context.Context, setup *carriedSetup) error {
	entries, fresh, err := s.mergedEntries(ctx, setup)
	if err != nil || fresh == 0 {
		return err
	}
	if _, err := s.store.ImportEntries(ctx, entries); err != nil {
		return err
	}
	s.hydrateEntries(entries)
	return nil
}
