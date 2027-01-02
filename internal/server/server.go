package server

import (
	"bytes"
	"compress/gzip"
	"context"
	"crypto/rand"
	"encoding/json"
	"log/slog"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/certs"
	"yoru/internal/config"
	"yoru/internal/deps"
	"yoru/internal/desktop"
	"yoru/internal/indexer"
	"yoru/internal/jimaku"
	"yoru/internal/jobs"
	"yoru/internal/library"
	"yoru/internal/mal"
	"yoru/internal/owner"
	"yoru/internal/power"
	"yoru/internal/push"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
	"yoru/internal/tunnel"
	"yoru/internal/tv"
	"yoru/internal/update"
	"yoru/web"
)

type Server struct {
	hydrating    sync.Mutex
	deriveFailed map[int]time.Time

	cfg              config.Config
	store            *store.Store
	anilist          *anilist.Client
	importer         *library.Importer
	finder           *library.Finder
	playback         *library.Playback
	watcher          *library.Watcher
	enricher         *library.Enricher
	relations        *library.Relations
	cache            *library.Cache
	streams          *transcode.Manager
	subtitles        *transcode.Subtitles
	thumbs           *transcode.Thumbnails
	jobs             *jobs.Scheduler
	mal              *mal.Client
	malSync          *library.MALSync
	scanner          *library.Scanner
	syncer           *library.Sync
	prefetch         *library.Prefetcher
	player           library.Player
	sites            *indexer.Sites
	push             *push.Sender
	deps             *deps.Manager
	downloader       *library.Downloader
	updater          *update.Updater
	engine           *torrent.Client
	presence         *library.Presence
	relaunch         func()
	movedTo          atomic.Pointer[string]
	moveMu           sync.Mutex
	moveLock         func()
	log              *slog.Logger
	exit, showWindow func()
	watchingMu       sync.Mutex
	watching         map[string]watching
	castSubsMu       sync.Mutex
	castSubs         map[string][]byte
	onMobile         atomic.Bool
	linkReads        atomic.Int32
	linkReadAt       atomic.Int64
	linkSentAt       atomic.Int64
	linkMu           sync.Mutex
	links            map[string]*linkRead
	leaving          map[string]bool

	fontsMu  sync.Mutex
	fonts    map[string][]transcode.FontFile
	fontJobs map[string]struct{}

	wholeMu    sync.Mutex
	wholeReads map[string]*wholeRead

	readyMu  sync.Mutex
	readying map[string]time.Time

	findMu    sync.Mutex
	finding   map[int]bool
	findTried map[string]time.Time
	markedAt  map[string]time.Time

	jimaku      *jimaku.Client
	jimakuMu    sync.Mutex
	jimakuFiles map[string]jimakuListing

	building sync.Map

	latestMu   sync.Mutex
	latestJobs map[string]time.Time

	counts      browseCounts
	showRefresh showRefreshes
	studioWorks studioLists

	systemMu sync.Mutex
	systemFF map[string]systemTool

	derivingMu sync.Mutex
	deriving   map[int]struct{}

	forYouMu sync.Mutex
	forYou   forYouPicks

	pairMu sync.Mutex
	pairs  map[string]*pairing
	paired map[string]*pairing
	carry  carrying

	togetherMu    sync.Mutex
	rooms         map[string]*togetherRoom
	tunnel        *tunnel.Tunnel
	roomMu        sync.Mutex
	roomLn        net.Listener
	roomSrv       *http.Server
	reopenMu      sync.Mutex
	tunnelWatched bool
	roomsOpening  int
	avatars       trackerAvatars
	arts          artCache
	undos         undoList
	changing      changeWatch

	starts       leaving
	tvMu         sync.Mutex
	tvHolds      map[*transcode.Session]bool
	tvOpens      map[string]*tvOpen
	tvSeen       map[string]*tvWatch
	pageReported map[string]time.Time
	pageOn       map[string]time.Time
	tvs          tvSet
	began        time.Time

	tokenMu     sync.RWMutex
	token       string
	owner       owner.Secret
	proxyMu     sync.Mutex
	proxy       proxySeen
	grantSecret []byte
	grantEpoch  atomic.Int64
	grantCuts   sync.Map
	rebind      func(addr string) error
	lanFailed   atomic.Bool
	certs       *certs.Source
	tlsProblem  string
	approvals   approvals
	remote      remoteRequests
	awake       atomic.Pointer[power.Keeper]
	vocab       vocabulary
	index       indexHolder
	rising      risingCache
	scanning    atomic.Bool
	rescan      atomic.Bool

	notInstalled atomic.Value

	desktop *desktop.App
	appLeft func() bool
}

type Deps struct {
	Config     config.Config
	Store      *store.Store
	AniList    *anilist.Client
	Importer   *library.Importer
	Playback   *library.Playback
	Watcher    *library.Watcher
	Enricher   *library.Enricher
	Relations  *library.Relations
	Cache      *library.Cache
	Streams    *transcode.Manager
	Subtitles  *transcode.Subtitles
	Thumbs     *transcode.Thumbnails
	Jobs       *jobs.Scheduler
	MAL        *mal.Client
	MALSync    *library.MALSync
	Scanner    *library.Scanner
	Sync       *library.Sync
	Prefetch   *library.Prefetcher
	Player     library.Player
	Sites      *indexer.Sites
	Push       *push.Sender
	Finder     *library.Finder
	Deps       *deps.Manager
	Downloader *library.Downloader
	Updater    *update.Updater
	Engine     *torrent.Client
	Presence   *library.Presence
	Relaunch   func()
	Exit       func()
	ShowWindow func()
	Desktop    *desktop.App
	AppLeft    func() bool
	Token      string
	Owner      owner.Secret
	Log        *slog.Logger
}

func New(d Deps) *Server {
	s := &Server{
		cfg: d.Config, store: d.Store, anilist: d.AniList,
		importer: d.Importer,
		sites:    d.Sites, push: d.Push, log: d.Log,
		finder:       d.Finder,
		playback:     d.Playback,
		watcher:      d.Watcher,
		enricher:     d.Enricher,
		relations:    d.Relations,
		cache:        d.Cache,
		streams:      d.Streams,
		subtitles:    d.Subtitles,
		thumbs:       d.Thumbs,
		jobs:         d.Jobs,
		mal:          d.MAL,
		malSync:      d.MALSync,
		scanner:      d.Scanner,
		syncer:       d.Sync,
		prefetch:     d.Prefetch,
		player:       d.Player,
		deps:         d.Deps,
		downloader:   d.Downloader,
		updater:      d.Updater,
		engine:       d.Engine,
		presence:     d.Presence,
		relaunch:     d.Relaunch,
		exit:         d.Exit,
		showWindow:   d.ShowWindow,
		desktop:      d.Desktop,
		appLeft:      d.AppLeft,
		token:        d.Token,
		owner:        d.Owner,
		grantSecret:  randomBytes(32),
		fonts:        map[string][]transcode.FontFile{},
		fontJobs:     map[string]struct{}{},
		wholeReads:   map[string]*wholeRead{},
		readying:     map[string]time.Time{},
		finding:      map[int]bool{},
		findTried:    map[string]time.Time{},
		markedAt:     map[string]time.Time{},
		deriving:     map[int]struct{}{},
		pairs:        map[string]*pairing{},
		paired:       map[string]*pairing{},
		rooms:        map[string]*togetherRoom{},
		tvOpens:      map[string]*tvOpen{},
		tvSeen:       map[string]*tvWatch{},
		pageReported: map[string]time.Time{},
		pageOn:       map[string]time.Time{},
		tvs:          tvSet{play: tv.Play, home: tv.Home},
		began:        time.Now(),
		jimaku:       jimaku.New(),
		jimakuFiles:  map[string]jimakuListing{},
	}
	s.tvs.find = func(ctx context.Context) []tv.Device { return tv.Find(ctx, s.converts()) }
	s.tvs.grow = s.subtitlesGrow
	s.downloader.WhenArrived(s.watchedArrived)
	s.store.SkipInUpNext(s.onAPage)
	if s.playback != nil {
		s.playback.WithSkipFinder(s.findSkipsSoon).WithStreams(s.streaming)
	}
	s.refreshPinned()
	s.getAppParts(context.Background())
	if s.jobs != nil && s.deps != nil {
		s.jobs.Add(jobs.Job{Name: "pinned-tools", Every: 15 * time.Minute, Run: func(ctx context.Context) error {
			s.refreshPinned()
			s.getAppParts(ctx)
			return nil
		}})
	}
	s.dropHalfBackups()
	return s
}

func (s *Server) watchedArrived(ctx context.Context, id string) bool {
	if s.playback.OutsideArriving(ctx, id) {
		return false
	}
	if rec, onTV := s.fileOnTV(id); onTV {
		return s.torrentWhole(ctx, rec)
	}
	if s.streams == nil {
		return true
	}
	session, ok := s.streams.Peek(id)
	return !ok || s.sourceComplete(ctx, session)
}

func randomBytes(n int) []byte {
	b := make([]byte, n)
	rand.Read(b)
	return b
}

func (s *Server) Handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /api/health", s.health)
	mux.HandleFunc("GET /api/search", s.search)
	mux.HandleFunc("GET /api/search/local", s.searchLocal)
	mux.HandleFunc("GET /api/library", s.library)
	mux.HandleFunc("GET /api/library/counts", s.libraryCounts)
	mux.HandleFunc("GET /api/library/all", s.wholeLibrary)
	mux.HandleFunc("GET /api/art/{id}", s.art)
	mux.HandleFunc("GET /api/changes", s.changes)
	mux.HandleFunc("GET /api/library/export", s.exportLibrary)
	mux.HandleFunc("POST /api/library/import", s.importLibrary)
	mux.HandleFunc("GET /api/episodes/downloads", s.downloadEpisodeFacts)
	mux.HandleFunc("GET /api/continue", s.continueWatching)
	mux.HandleFunc("GET /api/franchise", s.franchise)
	mux.HandleFunc("GET /api/seasons", s.seasonCount)
	mux.HandleFunc("POST /api/open-link", hostOnly(s.openOutside))
	mux.HandleFunc("GET /api/episodes", s.episodes)
	mux.HandleFunc("GET /api/episode/sources", s.episodeSources)
	mux.HandleFunc("POST /api/episode/sources", s.episodeSources)
	mux.HandleFunc("GET /api/schedule", s.schedule)
	mux.HandleFunc("GET /api/discover", s.discover)
	mux.HandleFunc("GET /api/home/sequels", s.homeSequels)
	mux.HandleFunc("GET /api/home/for-you", s.homeForYou)
	mux.HandleFunc("GET /api/random", s.random)
	mux.HandleFunc("GET /api/anime/{id}", s.anime)
	mux.HandleFunc("GET /api/anime/from-mal", s.animeFromMal)
	mux.HandleFunc("GET /api/anime/{id}/card", s.savedCard)
	mux.HandleFunc("GET /api/anime/{id}/characters", s.characters)
	mux.HandleFunc("POST /api/together", hostOnly(s.createTogether))
	s.roomRoutes(mux)
	mux.HandleFunc("GET /api/person/{id}", s.person)
	mux.HandleFunc("GET /api/character/{id}", s.character)
	mux.HandleFunc("GET /api/anime/{id}/extra", s.extra)
	mux.HandleFunc("GET /api/browse", s.browse)
	mux.HandleFunc("GET /api/browse/count", s.browseCount)
	mux.HandleFunc("GET /api/studios", s.studios)
	mux.HandleFunc("GET /api/filters", s.filters)
	mux.HandleFunc("GET /api/recommend", s.recommend)

	mux.HandleFunc("GET /api/local", s.localStats)
	mux.HandleFunc("GET /api/local/files", s.localFiles)
	mux.HandleFunc("POST /api/local/scan", s.localScan)
	mux.HandleFunc("POST /api/local/paths", hostOnly(s.setLibraryPaths))
	mux.HandleFunc("POST /api/local/assign", s.assignLocalFile)
	mux.HandleFunc("GET /api/local/{id}/folder", s.localFolder)
	mux.HandleFunc("POST /api/local/{id}/folder", s.assignLocalFolder)
	mux.HandleFunc("POST /api/local/forget", s.forgetMissing)
	mux.HandleFunc("GET /api/local/{id}/stream", s.localStream)
	mux.HandleFunc("GET /api/network", hostOnly(s.network))
	mux.HandleFunc("GET /api/old-window", hostOnly(s.oldWindow))
	mux.HandleFunc("POST /api/stream/external", s.externalLink)
	mux.HandleFunc("GET /api/stream/external", hostOnly(s.externalNow))
	mux.HandleFunc("POST /api/stream/{id}/cast", s.castLink)
	mux.HandleFunc("POST /api/stream/{id}/tv", s.tvWaits)
	mux.HandleFunc("GET /api/tv", s.listTVs)
	mux.HandleFunc("GET /api/tv/{tv}", s.tvNow)
	mux.HandleFunc("POST /api/tv/{tv}/play", s.playOnTV)
	mux.HandleFunc("POST /api/tv/{tv}/do", s.driveTV)
	mux.HandleFunc("POST /api/tv/airplay/told", hostOnly(s.tellAirPlay))
	mux.HandleFunc("GET /c/{grant}/{file}", s.castFile)
	mux.HandleFunc("OPTIONS /c/{grant}/{file}", s.castFile)
	mux.HandleFunc("GET /x/{grant}/{name}", s.externalStream)
	mux.HandleFunc("GET /api/jobs", s.jobStatus)
	mux.HandleFunc("POST /api/jobs/{name}", s.runJob)
	mux.HandleFunc("GET /api/corpus", s.corpusStats)
	mux.HandleFunc("GET /api/settings", hostOnly(s.settings))
	mux.HandleFunc("GET /api/trackers", s.trackers)
	mux.HandleFunc("GET /api/profile", s.profile)
	mux.HandleFunc("PUT /api/profile/name", hostOnly(s.setProfileName))
	mux.HandleFunc("GET /api/profile/avatar", s.profileAvatar)
	mux.HandleFunc("PUT /api/profile/avatar", hostOnly(s.setProfileAvatar))
	mux.HandleFunc("DELETE /api/profile/avatar", hostOnly(s.clearProfileAvatar))
	mux.HandleFunc("POST /api/trackers", hostOnly(s.setTracker))
	mux.HandleFunc("GET /api/sites", s.sitesList)
	mux.HandleFunc("PUT /api/sites", hostOnly(s.saveSites))
	mux.HandleFunc("POST /api/sites/test", hostOnly(s.testSite))
	mux.HandleFunc("GET /api/setup", s.setup)
	mux.HandleFunc("POST /api/setup/install/{name}", hostOnly(s.installComponent))
	mux.HandleFunc("GET /api/smooth", s.smoothStatus)
	mux.HandleFunc("GET /api/smooth/{file}", s.smoothFile)
	mux.HandleFunc("POST /api/setup/data-dir", hostOnly(s.setDataDir))
	mux.HandleFunc("POST /api/setup/show", hostOnly(s.showFolder))
	mux.HandleFunc("GET /api/setup/pick", s.pickStatus)
	mux.HandleFunc("POST /api/setup/pick", hostOnly(s.pick))
	mux.HandleFunc("GET /api/update", s.updateStatus)
	mux.HandleFunc("GET /api/update/since", s.updatedSince)
	mux.HandleFunc("POST /api/update/check", s.updateCheck)
	mux.HandleFunc("POST /api/update/download", hostOnly(s.updateDownload))
	mux.HandleFunc("POST /api/update/restart", hostOnly(s.updateRestart))
	mux.HandleFunc("GET /api/auth/login", hostOnly(s.authLogin))
	mux.HandleFunc("POST /api/auth/cancel", hostOnly(s.authCancel))
	mux.HandleFunc("POST /api/auth/logout", hostOnly(s.authLogout))
	mux.HandleFunc("POST /api/auth/token", hostOnly(s.authToken))
	mux.HandleFunc("GET /callback", s.signInOnly(s.authCallback))
	mux.HandleFunc("POST /callback", s.signInOnly(s.authReturned))
	mux.HandleFunc("GET /signed-in/{provider}", s.signInOnly(s.signedIn))
	mux.HandleFunc("POST /api/sync", s.sync)
	mux.HandleFunc("POST /api/play", s.play)
	mux.HandleFunc("POST /api/play/left", s.leavePlay)
	mux.HandleFunc("POST /api/play/automatic", s.playAutomatic)
	mux.HandleFunc("GET /api/play/stage", s.playStage)
	mux.HandleFunc("GET /api/play/again", s.lookAgain)
	mux.HandleFunc("POST /api/stop", s.stopPlayback)
	mux.HandleFunc("GET /api/player/external", s.externalPlayer)
	mux.HandleFunc("POST /api/progress", s.progress)
	mux.HandleFunc("POST /api/saved/progress", s.savedProgress)
	mux.HandleFunc("GET /api/saved/ready", s.savedReady)
	mux.HandleFunc("GET /api/saved/place", s.savedPlace)
	mux.HandleFunc("GET /api/app/files", s.appFiles)
	mux.HandleFunc("POST /api/playback/note", s.playerNote)
	mux.HandleFunc("GET /api/app", hostOnly(s.appPair))
	mux.HandleFunc("POST /api/app/closed", hostOnly(s.appClosed))
	mux.HandleFunc("POST /api/app/exit", hostOnly(s.appExit))
	mux.HandleFunc("POST /api/app/show", hostOnly(s.appShow))
	mux.HandleFunc("GET /api/app/activity", hostOnly(s.appActivity))
	mux.HandleFunc("GET /api/app/startup", hostOnly(s.appStartup))
	mux.HandleFunc("POST /api/app/startup", hostOnly(s.appStartup))
	mux.HandleFunc("POST /api/app/start-menu", hostOnly(s.appStartMenu))
	mux.HandleFunc("GET /api/log", hostOnly(s.logText))
	mux.HandleFunc("POST /api/client-error", s.clientError)
	mux.HandleFunc("POST /api/log/folder", hostOnly(s.logFolder))
	mux.HandleFunc("POST /api/prepare", s.prepare)
	mux.HandleFunc("GET /api/episode/skips", s.skips)
	mux.HandleFunc("POST /api/episode/skips/mark", s.markSkip)
	mux.HandleFunc("POST /api/episode/skips/forget", s.forgetSkipMarks)
	mux.HandleFunc("POST /api/episode/skips/vote", s.voteSkip)
	mux.HandleFunc("GET /api/episode/skips/finder", s.skipFinder)
	mux.HandleFunc("POST /api/watched", s.setWatched)
	mux.HandleFunc("POST /api/status", s.setStatus)
	mux.HandleFunc("DELETE /api/status/{id}", s.removeStatus)
	mux.HandleFunc("POST /api/anilist/recheck", s.anilistRecheck)
	mux.HandleFunc("POST /api/score", s.setScore)
	mux.HandleFunc("POST /api/continue/dismiss", s.dismissResume)
	mux.HandleFunc("GET /api/upnext", s.upNext)
	mux.HandleFunc("POST /api/upnext", s.addUpNext)
	mux.HandleFunc("DELETE /api/upnext", s.clearUpNext)
	mux.HandleFunc("DELETE /api/upnext/{anime}", s.removeUpNext)
	mux.HandleFunc("POST /api/upnext/move", s.moveUpNext)
	mux.HandleFunc("POST /api/upnext/fill", s.fillUpNext)
	mux.HandleFunc("GET /api/upnext/after", s.upNextAfter)
	mux.HandleFunc("POST /api/download", s.download)
	mux.HandleFunc("POST /api/download/episodes", s.downloadEpisodes)
	mux.HandleFunc("POST /api/download/release", s.downloadRelease)
	mux.HandleFunc("POST /api/download/later", s.downloadLater)
	mux.HandleFunc("DELETE /api/download/later/{anime}", s.dropLater)
	mux.HandleFunc("GET /api/download/queue", s.downloadQueue)
	mux.HandleFunc("POST /api/download/queue/now", s.prioritiseQueued)
	mux.HandleFunc("POST /api/download/queue/pause", s.pauseQueue)
	mux.HandleFunc("POST /api/download/queue/resume", s.resumeQueue)
	mux.HandleFunc("POST /api/download/queue/proceed", s.proceedQueue)
	mux.HandleFunc("POST /api/network/mobile", hostOnly(s.setMobile))
	mux.HandleFunc("DELETE /api/download/all/{anime}", s.cancelDownloadAll)
	mux.HandleFunc("GET /api/downloads", s.downloads)
	mux.HandleFunc("DELETE /api/downloads/{hash}", s.removeDownload)
	mux.HandleFunc("POST /api/downloads/{hash}/pause", s.pauseDownload)
	mux.HandleFunc("POST /api/downloads/{hash}/resume", s.resumeDownload)
	mux.HandleFunc("POST /api/downloads/{hash}/keep", s.keepDownload)
	mux.HandleFunc("POST /api/downloads/{hash}/unkeep", s.unkeepDownload)
	mux.HandleFunc("GET /api/downloads/{hash}/files", s.downloadFiles)
	mux.HandleFunc("POST /api/downloads/{hash}/reveal", hostOnly(s.revealDownload))
	mux.HandleFunc("POST /api/downloads/{hash}/files/{index}/keep", s.keepFile)
	mux.HandleFunc("POST /api/downloads/{hash}/files/{index}/unkeep", s.unkeepFile)
	mux.HandleFunc("POST /api/downloads/{hash}/files/{index}/pause", s.pauseFile)
	mux.HandleFunc("POST /api/downloads/{hash}/files/{index}/resume", s.resumeFile)
	mux.HandleFunc("DELETE /api/downloads/{hash}/files/{index}", s.removeFile)
	mux.HandleFunc("POST /api/download/queue/arrange", s.arrangeQueued)
	mux.HandleFunc("POST /api/downloads/clear", s.clearDownloads)
	mux.HandleFunc("GET /api/better-copies", s.betterCopies)
	mux.HandleFunc("POST /api/better-copies/{anime}/replace", s.replaceWithBetter)
	mux.HandleFunc("POST /api/better-copies/{anime}/dismiss", s.dismissBetter)
	mux.HandleFunc("GET /api/cache", s.cacheStatus)
	mux.HandleFunc("GET /api/cache/orphans", s.cleanOrphans)
	mux.HandleFunc("POST /api/cache/orphans", s.cleanOrphans)
	mux.HandleFunc("GET /api/cache/full", s.cacheFull)
	mux.HandleFunc("POST /api/cache/room", s.cacheMakeRoom)
	mux.HandleFunc("GET /api/cache/over", s.cacheOver)
	mux.HandleFunc("GET /api/cache/watched", s.watchedToGo)
	mux.HandleFunc("POST /api/cache/watched/keep", s.keepWatched)

	mux.HandleFunc("POST /api/watch/open", s.watchOpen)
	mux.HandleFunc("PUT /api/watch/{id}/media", s.watchDescribe)
	mux.HandleFunc("POST /api/stream/open", s.streamOpen)
	mux.HandleFunc("GET /api/stream/{id}/playlist.m3u8", s.streamPlaylist)
	mux.HandleFunc("GET /api/stream/{id}/init.mp4", s.streamInit)
	mux.HandleFunc("GET /api/stream/{id}/{segment}", s.streamSegment)
	mux.HandleFunc("GET /api/stream/{id}/subtitle/{track}", s.streamSubtitle)
	mux.HandleFunc("GET /api/stream/{id}/pgs/{track}", s.streamPictureSubtitle)
	mux.HandleFunc("GET /api/stream/{id}/jimaku", s.streamJimaku)
	mux.HandleFunc("GET /api/stream/{id}/jimaku/{n}", s.streamJimakuFile)
	mux.HandleFunc("GET /api/jimaku", s.jimakuState)
	mux.HandleFunc("POST /api/jimaku/key", hostOnly(s.setJimakuKey))
	mux.HandleFunc("GET /api/stream/{id}/fonts", s.streamFonts)
	mux.HandleFunc("GET /api/stream/{id}/thumbnails", s.streamThumbnails)
	mux.HandleFunc("GET /api/stream/{id}/thumbs.jpg", s.streamThumbSheet)
	mux.HandleFunc("GET /api/stream/{id}/health", s.streamHealth)
	mux.HandleFunc("GET /api/stream/{id}/loaded", s.streamLoaded)
	mux.HandleFunc("GET /api/font/{hash}/{font}", s.streamFont)
	mux.HandleFunc("GET /api/fonts/japanese", s.japaneseFont)
	mux.HandleFunc("POST /api/stream/{id}/audio", s.streamAudio)
	mux.HandleFunc("POST /api/stream/{id}/sound", s.streamSound)
	mux.HandleFunc("DELETE /api/stream/{id}", s.streamClose)

	mux.HandleFunc("GET /api/prefs", s.getPrefs)
	mux.HandleFunc("POST /api/prefs", s.setPref)
	mux.HandleFunc("POST /api/bookmarks", s.setBookmark)
	mux.HandleFunc("GET /api/hidden", s.hiddenShows)
	mux.HandleFunc("GET /api/history", s.history)
	mux.HandleFunc("GET /api/history/stats", s.watchStats)
	mux.HandleFunc("GET /api/stats", s.stats)
	mux.HandleFunc("GET /api/own-subtitle/{anime}/{episode}", s.getOwnSubtitle)
	mux.HandleFunc("PUT /api/own-subtitle/{anime}/{episode}", s.putOwnSubtitle)
	mux.HandleFunc("DELETE /api/own-subtitle/{anime}/{episode}", s.deleteOwnSubtitle)
	mux.HandleFunc("GET /api/backup/full", hostOnly(s.fullBackup))
	mux.HandleFunc("POST /api/backup/full", hostOnly(s.fullRestore))
	mux.HandleFunc("POST /api/history/forget", s.forgetHistory)
	mux.HandleFunc("GET /api/push", s.pushKey)
	mux.HandleFunc("POST /api/push/subscribe", s.pushSubscribe)
	mux.HandleFunc("POST /api/push/unsubscribe", s.pushUnsubscribe)
	mux.HandleFunc("POST /api/push/test", s.pushTest)
	mux.HandleFunc("GET /api/notifications", s.notifications)
	mux.HandleFunc("POST /api/notifications/read", s.markRead)
	mux.HandleFunc("DELETE /api/notifications", s.deleteNotification)
	mux.HandleFunc("GET /api/alerts", s.alertShows)
	mux.HandleFunc("POST /api/anime/{id}/notify", s.setNotify)
	mux.HandleFunc("POST /api/anime/{id}/want", s.wantEpisode)
	mux.HandleFunc("GET /api/releases/waiting", s.releaseWaits)
	mux.HandleFunc("POST /api/releases/preview", s.previewReleases)
	mux.HandleFunc("POST /api/releases/waiting/{anime}/{episode}", s.takeWaitingNow)

	mux.HandleFunc("GET /api/mal/auth/login", hostOnly(s.malLogin))
	mux.HandleFunc("POST /api/mal/auth/logout", hostOnly(s.malLogout))
	mux.HandleFunc("GET /mal/callback", s.signInOnly(s.malCallback))
	mux.HandleFunc("POST /api/mal/favourites/import", s.malFavouritesImport)

	mux.HandleFunc("GET /api/access", s.access)
	mux.HandleFunc("GET /api/access/qr.svg", s.accessQR)
	mux.HandleFunc("GET /api/access/me", s.accessMe)
	mux.HandleFunc("GET /api/access/devices", hostOnly(s.accessDevices))
	mux.HandleFunc("POST /api/access/devices/{id}", hostOnly(s.decideDevice))
	mux.HandleFunc("DELETE /api/access/devices/{id}", hostOnly(s.removeDevice))
	mux.HandleFunc("POST /api/access/approval", hostOnly(s.setApproval))
	mux.HandleFunc("POST /api/pair", s.pairApprove)
	mux.HandleFunc("POST /api/pair/ask", s.pairAsk)
	mux.HandleFunc("GET /api/pair/wait", s.pairWait)
	mux.HandleFunc("POST /api/carry/ask", s.carryAsked)
	mux.HandleFunc("POST /api/carry/key", s.carryMet)
	mux.HandleFunc("POST /api/carry/wait", s.carryWaited)
	mux.HandleFunc("POST /api/carry/give", s.carryGiven)
	mux.HandleFunc("GET /api/carry", hostOnly(s.carryNow))
	mux.HandleFunc("POST /api/carry", hostOnly(s.carryStart))
	mux.HandleFunc("DELETE /api/carry", hostOnly(s.carryCancel))
	mux.HandleFunc("POST /api/carry/apply", hostOnly(s.carryApply))
	mux.HandleFunc("GET /api/access/https", hostOnly(s.accessHTTPS))
	mux.HandleFunc("POST /api/access/https", hostOnly(s.setAccessHTTPS))
	mux.HandleFunc("POST /api/access/https/check", hostOnly(s.checkAccessHTTPS))
	mux.HandleFunc("POST /api/access/rotate", hostOnly(s.rotateAccess))
	mux.HandleFunc("POST /api/access/network", hostOnly(s.setAccessNetwork))
	mux.HandleFunc("GET /api/access/firewall", hostOnly(s.accessFirewall))
	mux.HandleFunc("POST /api/access/firewall", hostOnly(s.allowFirewall))
	mux.HandleFunc("POST /api/access/network-settings", hostOnly(s.openNetworkSettings))
	mux.HandleFunc("GET /api/torrent/firewall", hostOnly(s.peersFirewall))
	mux.HandleFunc("POST /api/torrent/firewall", hostOnly(s.allowPeersFirewall))

	app := apiOnly()
	if assets, ok := web.FS(); ok {
		app = spa(assets)
	}

	api := served(mux)
	root := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasPrefix(r.URL.Path, "/api/") {
			api.ServeHTTP(w, r)
			return
		}
		if _, pattern := mux.Handler(r); pattern != "" {
			mux.ServeHTTP(w, r)
			return
		}
		if r.Method != http.MethodGet && r.Method != http.MethodHead {
			http.Error(w, http.StatusText(http.StatusMethodNotAllowed), http.StatusMethodNotAllowed)
			return
		}
		if s.opensRoomInApp(w, r) {
			return
		}
		app.ServeHTTP(w, r)
	})
	return s.logging(s.judge(s.guard(root)))
}

func (s *Server) continueWatching(w http.ResponseWriter, r *http.Request) {
	page, err := s.store.ContinueWatching(r.Context(), store.ParsePaging(r.URL.Query(), 20, 100))
	if err != nil {
		s.fail(w, "continue watching", err)
		return
	}
	send(w, http.StatusOK, page)
}

func (s *Server) health(w http.ResponseWriter, r *http.Request) {
	count, err := s.store.CountSettings(r.Context())
	send(w, http.StatusOK, map[string]any{
		"ok":       err == nil,
		"settings": count,
		"anilist":  s.anilist.Authenticated(),
		"version":  update.Version,
		"up":       time.Since(s.began).Seconds(),
	})
}

func (s *Server) search(w http.ResponseWriter, r *http.Request) {
	q := strings.TrimSpace(r.URL.Query().Get("q"))
	if len(q) < 2 {
		send(w, http.StatusOK, map[string]any{"results": []any{}})
		return
	}

	limit, _ := strconv.Atoi(r.URL.Query().Get("limit"))
	results, err := s.anilist.Search(r.Context(), q, limit)
	if err != nil {
		s.fail(w, "search", err)
		return
	}
	s.remember(r, results)
	send(w, http.StatusOK, map[string]any{"results": results})
}

func (s *Server) library(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	var years []int
	for _, word := range csv(q.Get("year")) {
		if year, err := strconv.Atoi(word); err == nil && year > 0 {
			years = append(years, year)
		}
	}
	page, err := s.store.Library(r.Context(), store.LibraryFilter{
		Status: q.Get("status"), Query: q.Get("q"), Sort: q.Get("sort"),
		Favourite:  q.Get("fav") == "1" || q.Get("fav") == "true",
		Formats:    csv(q.Get("format")),
		Airing:     q.Get("airing") == "1",
		Downloaded: q.Get("disk") == "1",
		Years:      years,
		Seasons:    csv(q.Get("season")),
		Genres:     csv(q.Get("genre")),
	}, store.ParsePaging(q, 60, 200))
	if err != nil {
		s.fail(w, "library", err)
		return
	}
	send(w, http.StatusOK, page)
}

func (s *Server) libraryCounts(w http.ResponseWriter, r *http.Request) {
	counts, err := s.store.LibraryCounts(r.Context())
	if err != nil {
		s.fail(w, "library counts", err)
		return
	}
	send(w, http.StatusOK, counts)
}

func (s *Server) searchLocal(w http.ResponseWriter, r *http.Request) {
	limit, _ := strconv.Atoi(r.URL.Query().Get("limit"))
	results, err := s.store.SearchLocal(r.Context(), r.URL.Query().Get("q"), limit)
	if err != nil {
		s.fail(w, "search", err)
		return
	}
	titles := s.store.TitleMode(r.Context(), 0)
	for i := range results {
		results[i].Title = store.PickTitle(titles, results[i].Romaji, results[i].English)
	}
	send(w, http.StatusOK, map[string]any{"results": results})
}

func (s *Server) settings(w http.ResponseWriter, r *http.Request) {
	values, err := s.store.Settings(r.Context())
	if err != nil {
		s.fail(w, "settings", err)
		return
	}
	send(w, http.StatusOK, values)
}

func (s *Server) fail(w http.ResponseWriter, op string, err error) {
	s.log.Error(op, "err", err)
	if anilist.Down(err) {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "Couldn't reach AniList. Try again in a minute.", "anilistDown": true})
		return
	}
	if full := s.fullDrive(err); full != "" {
		send(w, http.StatusInsufficientStorage, map[string]any{
			"error": full + ", so Yoru couldn't save this. Free some space on it, then try again.", "fullDrive": full,
		})
		return
	}
	send(w, http.StatusBadGateway, map[string]any{"error": engineWords(err)})
}

func (s *Server) logging(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		next.ServeHTTP(w, r)
		s.log.Debug("request", "method", r.Method, "path", r.URL.Path, "took", time.Since(start))
	})
}

func send(w http.ResponseWriter, status int, body any) {
	var out bytes.Buffer
	if err := json.NewEncoder(&out).Encode(body); err != nil {
		status = http.StatusInternalServerError
		out.Reset()
		out.WriteString(`{"error":"Yoru couldn't put the answer together."}` + "\n")
	}
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	if sw, ok := w.(*servedWriter); ok && sw.gzip && out.Len() >= gzipFrom {
		w.Header().Set("Content-Encoding", "gzip")
		w.Header().Add("Vary", "Accept-Encoding")
		w.WriteHeader(status)
		zw := gzipWriters.Get().(*gzip.Writer)
		zw.Reset(w)
		zw.Write(out.Bytes())
		zw.Close()
		gzipWriters.Put(zw)
		return
	}
	w.WriteHeader(status)
	w.Write(out.Bytes())
}
