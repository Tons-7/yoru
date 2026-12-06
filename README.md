<div align="center">

# Yoru

**Self-hosted anime streaming.**

[![Latest release](https://img.shields.io/github/v/release/Tons-7/yoru?label=release)](https://github.com/Tons-7/yoru/releases/latest)
[![License: PolyForm Noncommercial](https://img.shields.io/badge/license-PolyForm%20Noncommercial-blue)](LICENSE.md)
[![Go](https://img.shields.io/badge/Go-1.26-00ADD8?logo=go&logoColor=white)](go.mod)

[Features](#features) · [Download](#download) · [Setup](#setup) · [Phones and TVs](#phones-and-tvs) · [For developers](#for-developers)

</div>

Search any anime, press play, and it streams from a torrent while it downloads,
with no waiting for a complete file. Progress syncs to AniList and MyAnimeList
as you watch.

Everything runs on your own machine: one binary with a built-in torrent engine,
a browser player and one config file.

![Yoru home page](docs/screenshots/home.jpg)

## Features

### Watching

- **Laid out like a streaming app.** Home leads with what you're watching and
  what just came out, in rows you can rearrange; Search answers as you type. On
  a phone, five tabs along the bottom; on a wide screen, more in every row. Six
  themes, or a colour of your own.
- **Streams while downloading.** Seeking into a part not yet downloaded jumps
  ahead of everything else queued; the rest is fetched in the background so the
  next episode is already there.
- **Plays anywhere.** In the browser with Anime4K upscaling, so a phone or TV on
  your network works like the laptop; in mpv (with Anime4K) or VLC; or cast to a
  Chromecast, Google TV or AirPlay device.
- **Smooth motion.** Optional frame generation in the browser player, with or
  without Anime4K, made on the watching device's graphics card; the sound is
  held back to match.
- **Sends each device what it can play.** HEVC, 10-bit, AV1 and E-AC-3 go as
  they are where the device decodes them, converted only where it can't.
- **Sub or dub**, chosen per show, with subtitle delay and size controls, a look
  of your own (outlined, yellow or boxed), Blu-ray picture subtitles, your own
  subtitle files, and Japanese subtitles from Jimaku.
- **Skips openings and endings**, with a Skip button or automatically, per show;
  recaps and previews too, and filler episodes are marked. The times come from
  the file's chapters, AniSkip or your own marks, or Yoru finds them in the sound.
- **Watches like a TV service:** autoplay asks *Still watching?*, a sleep timer,
  spoiler-free titles for episodes you haven't reached, and a finale leads on to
  the next season.
- **Player comforts:** picture-in-picture, media keys, seek-bar thumbnails,
  keyboard shortcuts you can change, and clearer voices. On a phone it stays
  pinned while you scroll and swipes down into a miniplayer.
- **Works with a keyboard and screen reader**, respects high-contrast mode, and
  can soften sudden bright flashes (off by default; not a guarantee).

### Finding and downloading

- **Built-in torrent engine.** Picks the best release (resolution, codec, group,
  seeders, SeaDex, TRaSH Guides' grades), skips groups you avoid, handles
  season packs, and needs nothing else installed.
- **Lets you choose the release** when you want to: every one found, best
  first, and why any was ruled out.
- **Knows 34,000+ anime**, including the ~11,700 that exist on MyAnimeList but
  not AniList. Shows you've seen open at once from Yoru's own copy.
- **Follows airing shows:** alerts you when a new episode can actually be
  played, and of delays and new seasons, and can download them, waiting a few
  hours for your preferred group. Alerts reach a phone even with Yoru closed.
- **Plays files you already have.** Point it at a folder and matched episodes
  play instantly with no torrent involved.
- **Downloads one at a time, or up to five at once**, and one held back by few
  seeders stops holding up the rest. Downloads stay within a size you set, and
  watched episodes can delete themselves.

### Your lists

- **Tracks progress** on AniList and MyAnimeList, in both directions, with
  scores, favourites and rewatches, and keeps a history and statistics of what
  you watched.
- **Up next list.** Line up episodes from any shows and they play one after
  another; watched ones leave the list by themselves. One button adds the next
  episode of everything you're watching.

### Friends and devices

- **Watch together.** Friends with their own Yoru join your room from a link,
  anywhere, with no router setup. Everyone plays, pauses and jumps in step, with
  chat and reactions beside the picture, even in full screen; friends can
  suggest what's next.
- **Careful with a phone's data.** On mobile data it asks first, with the
  episode's size, and offers data saver; each device can stream on Wi-Fi only,
  or at a quality of its own.
- **Saves episodes to a phone** to watch with the PC off, subtitles and all,
  and saves the next one when you finish an episode, if you like.
- **Shows what you're watching on Discord**, if you turn it on.

### The PC it runs on

- **Looks after it:** starts with Windows in the tray if you want, and keeps the
  PC awake while another device watches or a download runs.
- **Easy on your connection**, with an optional speed limit, sharing pieces only
  while an episode downloads (or never). On your VPN's network, torrents stop
  when the VPN drops instead of using your normal connection.

| Series page | Player |
| --- | --- |
| ![series page](docs/screenshots/series.jpg) | ![player](docs/screenshots/player.jpg) |

## Download

**Windows.** Get `yoru-<version>.zip` from the [latest release](https://github.com/Tons-7/yoru/releases/latest),
extract it to a folder of its own and run `yoru.exe`. Windows warns that the
app is unsigned: **More info → Run anyway**. It may also ask once whether
torrent peers can connect: allow it, or later under Settings → Downloads.

Yoru runs in the tray with no console window: click the icon to open it,
right-click it to exit (or **Exit Yoru** in the profile menu). Settings → This
computer can keep it running when the window closes and start it when you sign
in to Windows.

**Mac.** One line in Terminal installs `Yoru.app` and opens it, with no
security prompt to get past (fetched by `curl`, the app is not quarantined):

```sh
curl -fsSL https://github.com/Tons-7/yoru/releases/latest/download/install-mac.sh | sh
```

It checks the download against the release's checksums and stops a running
Yoru. ffmpeg comes from Homebrew (`brew install ffmpeg`).

**Linux**, and the plain Mac program, are on the same page as
`yoru-<version>-<os>-<arch>.zip`. Install ffmpeg (and mpv, if you want the
desktop player) with your package manager; Yoru finds them on `PATH`.

**Updates** download by themselves (unless **Update automatically** is off,
under Settings → About) and **Restart to update** installs them. Only the
program is replaced; your downloads, settings and history stay. When something
goes wrong, Settings → About copies or saves the log to send.

## Setup

The first start opens a setup guide (`/setup`). It fetches ffmpeg and any
extras, takes your torrent sites and list, and sets how Yoru runs.

- **Torrent sites.** Yoru ships with none. Add them in the guide or under
  Settings → Downloads → Release sites: the feed type the site serves (`nyaa` or
  `tokyotosho`), its address, and whether it is searched only for titles the
  catalogue marks adult. Test runs one search first.
- **AniList** connects in one step from the guide or Settings → Accounts.
  Registering your own AniList app (redirect `http://localhost:4321/callback`)
  is optional.
- **MyAnimeList** needs a client id of your own, from
  <https://myanimelist.net/apiconfig> with `http://localhost:4321/mal/callback`.
- **Peers** reach the torrent engine on port 4240 (TCP and UDP;
  `[torrent] listen_port` changes it), and Yoru asks the router to forward it
  over UPnP.

<details>
<summary><b>Torrent sites in config.toml</b></summary>

`config.toml`, written beside the binary on first run, takes the same as
blocks, read until a list is saved in the app (then restart after editing):

```toml
[[indexer]]
type = "nyaa"
url  = "https://…"

[[indexer]]
type = "tokyotosho"
url  = "https://…"
```

</details>

<details>
<summary><b>Folders: everything in one place</b></summary>

Watch history, settings and logins live in `%LOCALAPPDATA%\yoru` by default
(`~/.yoru` on macOS and Linux), where a synced or moved folder cannot corrupt
them. The Mac app keeps its program files, cache and config in
`~/Library/Application Support/Yoru`.

To keep Yoru self-contained (a folder you can extract anywhere and run), pick a
folder under **Setup → Where things go** (or set `data_dir` in `config.toml`).
Yoru copies the database there and uses it from the next start.

Every folder Yoru writes to is a `config.toml` setting; relative paths are
beside the binary, and a restart applies them:

```toml
data_dir = "data"        # database and window profile
cache_dir = "cache"      # downloaded episodes, transcodes, thumbnails, updates
bin_dir = "bin"          # ffmpeg, mpv, shaders
```

VLC is found on PATH or in Program Files. An install anywhere else (another
drive, a portable copy) is named with `vlc_path`, its folder or its binary:

```toml
vlc_path = 'E:\VideoLAN\VLC'
```

</details>

## Phones and TVs

Turn on **Settings → Devices → Allow other devices**; no restart needed.
Anything off this machine then needs a token, so the same page shows a QR code
to scan. Loopback stays open, so watching on the machine itself needs nothing.

<details>
<summary><b>Ask before letting a device in</b></summary>

On the same page, a device with the link can also be made to wait until you
accept it on this machine: *Once* remembers it, *Every time* asks again after
30 minutes away or a restart. Requests pop up on whatever Yoru page is open
here, and the list of devices is in Settings.

</details>

<details>
<summary><b>Opening an episode in a phone's video app</b></summary>

**Open or save** on the Watch page gives a phone's video app a link of its own:
one file, for 12 hours, ended by a restart or by resetting the pairing. It
never carries the access token.

</details>

<details>
<summary><b>Installing Yoru as an app on a phone</b></summary>

Android only installs a site as an app (its own window, no address bar) over
HTTPS, so Yoru needs a name and a certificate the phone trusts. Yoru gets both
itself from a free [DuckDNS](https://www.duckdns.org) name; nothing is installed
on the phone:

1. Sign in at duckdns.org, add a name (say `myyoru`) and copy the token.
2. In **Settings → Devices → Install as an app on a phone**, paste the name and
   the token.

A minute or two later the QR code leads to `https://myyoru.duckdns.org:4321`.
Open it on the phone and choose **Install app** (Brave, Chrome) or **Add to Home
Screen** (Safari). Yoru points the name at this machine's home address, fetches
a Let's Encrypt certificate and renews it. `http://localhost:4321` keeps working
on this machine, on the same port. Saving episodes to a phone and alerts with
Yoru closed need this address.

The name points at a private address, so this works on the home network only,
and a few routers refuse such names ("DNS rebinding protection"); Settings
checks yours and says so.

To use a certificate of your own instead (your domain, or `tailscale cert`),
point `config.toml` at the files; Yoru rereads them when they are renewed:

```toml
tls_cert = 'yoru.example.com.crt'
tls_key = 'yoru.example.com.key'
```

</details>

<details>
<summary><b>Behind a reverse proxy</b></summary>

Give Yoru a domain or subdomain of its own (a sub-path is not supported).
Forwarded client addresses are believed only from a proxy on this machine.

</details>

## Legal

Yoru is a media player and BitTorrent client. It hosts no content and ships
with none. What you search for, download and share is your responsibility;
make sure it is legal where you live. BitTorrent shares pieces while it
downloads; Settings → Downloads → Sharing can turn that off.

## License

[PolyForm Noncommercial 1.0.0](LICENSE.md): use, study and change Yoru freely for
personal, hobby, research or non-profit purposes. Commercial use of any kind,
including selling it or a modified version, is not permitted.

The torrent engine in `internal/bt` grew out of anacrolix/torrent and its DHT,
and those files stay under the [Mozilla Public License 2.0](internal/bt/LICENSE),
as that license requires.

### Credits

Where Yoru's anime information comes from (Yoru isn't affiliated with any of them):

- [AniList](https://anilist.co): show details, lists and schedules
- MyAnimeList, through [Tenrai](https://tenrai.org): missing English episode titles, filler
  and recap flags, cast and staff
- [TheTVDB](https://thetvdb.com) and [AniDB](https://anidb.net), through ani.zip: episode titles,
  numbering and pictures
- [AniSkip](https://aniskip.com): opening and ending times, and where you share yours
- [SeaDex](https://seadex.moe): the best release of a show
- [TRaSH Guides](https://trash-guides.info), under the MIT License: release group grades
- [AniFiller](https://github.com/AniraTeam/AniFiller) and [Anime Filler List](https://www.animefillerlist.com):
  filler episodes
- manami-project's [anime-offline-database](https://github.com/manami-project/anime-offline-database),
  under the [Open Database License](https://opendatacommons.org/licenses/odbl/1-0/): anime names and
  the links between sites' ids
- nattadasu's [animeApi](https://github.com/nattadasu/animeApi): the links between sites' ids
- [Jimaku](https://jimaku.cc): Japanese subtitles

Programs Yoru downloads when you turn on what needs them (not bundled):

- [FlyHigh Engine](https://github.com/getflyhigh/flyhigh-engine): smooth motion. Code under the
  Apache License 2.0, model weights under [CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/);
  Yoru fetches its web release, rebuilt with a movement check for scene cuts and flashes
  ([motion-check](https://github.com/Tons-7/flyhigh-engine/tree/motion-check))
- [FFmpeg](https://ffmpeg.org), under the LGPL/GPL: converting and reading episodes
- [mpv](https://mpv.io), under the GPL/LGPL, and [Anime4K](https://github.com/bloc97/Anime4K), under the
  MIT License: the desktop player and its upscaling
- [cloudflared](https://github.com/cloudflare/cloudflared), under the Apache License 2.0: hosting a
  watch-together room through Cloudflare's quick tunnel

## For developers

### Building from source

Needs Go 1.26 and Node.js with pnpm.

```powershell
# Build the frontend and the binary that embeds it
./scripts/build.ps1

./yoru.exe
```

It opens its own window (or go to <http://localhost:4321>); the setup guide
fetches the tools. Builds without `-Version` are `dev` and never update
themselves.

On **macOS and Linux** build with `scripts/build.sh` and run `./yoru`. The
first-run screen downloads what it can (ffmpeg on Linux) into `bin/`; what has
no clean prebuilt binary (ffmpeg on macOS, and mpv everywhere but Windows) is a
package-manager install Yoru then finds on `PATH` (`brew install ffmpeg mpv`,
`apt install ffmpeg mpv`). mpv is only the optional desktop player; the browser
player needs just ffmpeg.

### Development

```powershell
go test ./...                    # the whole suite
./scripts/build.ps1 -SkipWeb     # rebuild the binary only
./scripts/build.ps1 -Target linux/amd64
```

```powershell
cd web
pnpm dev                         # hot reload, proxying /api to :4321
pnpm typecheck                   # tsc, TypeScript's native compiler
pnpm lint
pnpm release-check               # Go suite, then every browser check on a throwaway Yoru
```

The dev server proxies `/api` to a running `yoru.exe`, so start the binary
first and edit the frontend against it. `pnpm release-check` needs no
running Yoru: each check gets its own instance, data and ports.

### Releasing

`./scripts/package.ps1 -Version 2026.08.27 -Publish -NotesFile notes.md`
(needs `gh auth login` once and the release signing key). It attaches the zips,
`SHA256SUMS.txt` and its signature, which the updater verifies before touching
anything. A packaged build checks GitHub releases on launch and every 6 hours.

### Layout

```
cmd/yoru          entrypoint and wiring
internal/
  anilist         AniList GraphQL: search, browse, schedule, list sync
  mal             MyAnimeList API v2, OAuth with PKCE
  corpus          the title database, from manami and animeApi
  match           filename to anime matching
  parse           release name parsing
  score           release ranking
  indexer         torrent search
  bt              Yoru's own BitTorrent engine, built for streaming
  engine          that engine behind a loopback API: sessions, streams, limits
  torrent         client for that API: add, select, stream
  transcode       ffmpeg, HLS, subtitle and font extraction
  skipfind        openings and endings found in the sound episodes share
  player          mpv over JSON IPC, Anime4K shader chains
  library         the domain: playback, sync, scanning, notifications
  store           every SQL statement
  db              connection setup and migrations
  server          HTTP handlers
  jobs            recurring background work
  update          self-update: check, download, verify, swap
  deps            fetching ffmpeg, mpv, FlyHigh and cloudflared
  tunnel, certs   watch-together tunnel; DuckDNS and Let's Encrypt
  push, discord   phone alerts; Discord presence
  metadata, film  episode titles and pictures; film series
  jimaku, sound   Japanese subtitles; audio filters
  tray, proc      Windows tray and OS helpers (also power, disk, firewall, shortcut)
web               the single-page app, embedded into the binary
scripts           dependency fetch, build and release
```

Handlers contain no SQL; `store` owns every statement;
`library` owns the decisions. The frontend is compiled into `web/dist` and
embedded by `web/embed.go`, which is why the build script does the frontend
first.
