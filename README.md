<div align="center">

<img src="web/public/icon.svg" width="112" height="112" alt="">

# Yoru

**Your own anime streaming app, for Windows, Mac, Linux and Android.**

[![Latest release](https://img.shields.io/github/v/release/Tons-7/yoru?label=release)](https://github.com/Tons-7/yoru/releases/latest)
[![License: PolyForm Noncommercial](https://img.shields.io/badge/license-PolyForm%20Noncommercial-blue)](LICENSE.md)
[![Go](https://img.shields.io/badge/Go-1.26-00ADD8?logo=go&logoColor=white)](go.mod)
[![Rust](https://img.shields.io/badge/Rust-2024-B7410E?logo=rust&logoColor=white)](desktop/Cargo.toml)

[Features](#features) · [Download](#download) · [Setup](#setup) · [Phones and TVs](#phones-and-tvs) · [For developers](#for-developers)

</div>

Search any anime, press play, and it streams from a torrent while it downloads,
with no waiting for a complete file. Progress syncs to AniList and MyAnimeList
as you watch.

Everything runs on your own machine:

- An app with its own player for Windows, Mac (macOS 13 or later), 64-bit Linux
  and Android 12 or later.
- The same Yoru as a web page, for friends, iPhones, TVs and anything else with a
  browser.
- A built-in torrent engine and one config file.

![Yoru home page](docs/screenshots/home.jpg)

## Features

### Watching

- **Laid out like a streaming app.** Home leads with what you're watching and
  what just came out, in rows you can rearrange; Search answers as you type. On
  a phone, five tabs along the bottom; on a wide screen, more in every row. Six
  themes, or a colour of your own.
- **Streams while downloading.** Seeking into a part not yet downloaded jumps
  ahead of everything else queued; the rest is fetched in the background, and
  the next episode's start is loaded near the end so it begins at once.
- **Its own player.** The app plays every episode as it is, without converting it
  first, with Anime4K upscaling.
- **Plays anywhere.** In the browser, also with Anime4K, so a phone or TV on your
  network works like the laptop; in mpv (with Anime4K) or VLC; or cast to a
  Chromecast, Google TV, DLNA TV or AirPlay device.
- **Smooth motion.** Optional frame generation in the app and in the browser, with
  or without Anime4K, made on the watching device's graphics card.
- **Uses your graphics card's own upscaling** in mpv and VLC on Windows, and RTX
  HDR on NVIDIA RTX cards, also in Yoru's own player.
- **Sends each browser what it can play.** HEVC, 10-bit, AV1 and E-AC-3 go as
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
- **Works with a keyboard and screen reader** on a PC, respects high-contrast mode,
  and can soften sudden bright flashes (off by default; not a guarantee).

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
  hours for your preferred group. Alerts reach a phone even with the app closed
  there, while Yoru runs on the PC.
- **Downloads for a date.** Going away in four weeks? Pick the episodes and the day,
  and Yoru has them ready by then.
- **Plays files you already have.** Point it at a folder and matched episodes
  play instantly with no torrent involved.
- **Downloads one at a time, or up to five at once**, and one held back by few
  seeders stops holding up the rest. What you stream stays within a size you
  set, and watched episodes can delete themselves.

### Your lists

- **No account needed.** Yoru keeps your list, scores and history itself; connect
  AniList or MyAnimeList to sync them.
- **Tracks progress** on AniList and MyAnimeList, in both directions, with
  scores and rewatches (favourites too on AniList), and keeps a history and
  statistics of what you watched.
- **Up next list.** Line up episodes from any shows and they play one after
  another; watched ones leave the list by themselves. One button adds the next
  episode of everything you're watching.

### Friends and devices

- **Watch together.** Friends with their own Yoru join your room from a link,
  anywhere, with no router setup. Everyone plays, pauses and jumps in step, with
  chat, replies and reactions beside the picture, even in full screen; friends can
  suggest what's next.
- **Sets up a phone in one scan.** Scan the code on your PC and the phone is
  paired; your sites, accounts and choices come along if you want.
- **Careful with a phone's data.** On mobile data it asks first, with the
  episode's size, and offers data saver; each device can stream on Wi-Fi only,
  or at a quality of its own.
- **Saves episodes to a phone** to watch with the PC off, subtitles and all,
  and saves the next one when you finish an episode, if you like.
- **Shows what you're watching on Discord**, if you turn it on.

### The PC it runs on

- **Looks after it:** starts when you sign in, if you want, and keeps the PC
  awake while another device watches or a download runs.
- **Backs up to one file:** history, lists, settings and sign-ins, to restore
  here or on a new PC.
- **Easy on your connection**, with an optional speed limit, sharing pieces only
  while an episode downloads (or never). On your VPN's network, torrents stop
  when the VPN drops instead of using your normal connection.

| Series page | Player |
| --- | --- |
| ![series page](docs/screenshots/series.jpg) | ![player](docs/screenshots/player.jpg) |

<p align="center">
  <img src="docs/screenshots/phone-home.jpg" width="240" alt="Home on a phone">
  <img src="docs/screenshots/phone-series.jpg" width="240" alt="Series page on a phone">
  <img src="docs/screenshots/phone-browse.jpg" width="240" alt="Browse on a phone">
</p>

## Download

**Windows.** Get `yoru-<version>.zip` from the [latest release](https://github.com/Tons-7/yoru/releases/latest),
extract it to a folder of its own and run `yoru.exe`. Windows warns that the
app is unsigned: **More info → Run anyway**. It may also ask once whether other
devices can connect (torrent peers, your phone): allow it, or later in Settings.

With Smart App Control on, Windows 11 blocks unsigned apps with no such button;
the only way is to turn it off under Windows Security → App & browser control.
If your antivirus removes `yoru.exe`, restore it and allow Yoru's folder.

Yoru runs in the tray with no console window: click the icon (maybe behind the
**^** arrow by the clock) to open it, right-click it to exit (or **Exit Yoru**
in the profile menu). Settings → This
computer can keep it running when the window closes and start it when you sign
in to Windows, and the setup guide can add it to the Start menu.

**Mac.** One line in Terminal installs `Yoru.app` and opens it, with no
security prompt to get past (fetched by `curl`, the app is not quarantined):

```sh
curl -fsSL https://github.com/Tons-7/yoru/releases/latest/download/install-mac.sh | sh
```

It checks the download against the release's checksums and stops a running
Yoru. It needs macOS 13 or later.

`Yoru-native-mac-arm64.zip` (Apple chip) and `Yoru-native-mac-amd64.zip` (Intel)
on the release page are the same app without the installer. macOS blocks it
because it is unsigned, and may call it damaged: move `Yoru.app` to Applications,
then run `xattr -dr com.apple.quarantine /Applications/Yoru.app` once in Terminal.

**Linux.** `yoru-native-linux-x86_64.tar.gz`, for 64-bit Intel and AMD PCs:

- Unpack it and run `./install.sh`. It needs no sudo and puts Yoru in your app
  menu.
- It is made on Ubuntu 22.04. The oldest systems it fits are Ubuntu 22.04 and
  Debian 12.
- On an older system `./yoru` in the same folder still works, in your browser.
- Have an older Yoru in another folder? Exit it, then run
  `./install.sh /folder/of/the/older/yoru`. It takes the settings along and keeps
  using the episodes in that folder.
- ARM PCs get `yoru-<version>-linux-arm64.zip`, which opens Yoru in your browser.

**Android.** `yoru-phone.apk`, for 64-bit ARM phones and tablets with Android 12 or
later. Open it on the phone and allow your browser to install apps when asked.
It pairs with Yoru on your PC by a six-letter code, and works without a PC too.

**iPhone and iPad.** There is no app. They open Yoru's web page from your PC; see
[Phones and TVs](#phones-and-tvs).

The setup guide gets what Yoru uses:

- **Yoru's player** (85 MB), which the app on Windows needs to play. On a Mac, Linux
  and Android it is already inside.
- **ffmpeg**, for playing on other devices, previews and finding openings: a download
  on Windows and Linux, Homebrew on a Mac (`brew install ffmpeg-full`). Finding
  openings by sound needs an ffmpeg with chromaprint; Settings → Playback says when
  yours lacks it.
- mpv and VLC are optional players.

On a Mac or Linux there is no tray icon. Closing Yoru's own window on Linux, or
quitting it on a Mac, stops Yoru, unless Settings → This computer keeps it
running; closing a browser tab doesn't. Open Yoru again,
or go to <http://localhost:4321>, to get back to it. **Exit Yoru** in the profile
menu also stops it. If you run Yoru as a systemd service, give the service
`Restart=always`, or it stays off after an update.

**Updates** download by themselves (unless **Update automatically** is off,
under Settings → About) and **Restart to update** installs them. Only the
program is replaced; your downloads, settings and history stay. The version you
had is removed once the new one runs, and comes back if it doesn't. When something
goes wrong, Settings → About copies or saves the log to send. On Android, Yoru
tells you about a new version and you install it over the old one.

<details>
<summary><b>Removing Yoru</b></summary>

1. In Yoru, turn off starting at sign-in, and the Start menu entry in the setup
   guide, and choose **Exit Yoru**.
2. Remove the program:
   - Windows: delete Yoru's folder.
   - Mac: delete `Yoru.app`.
   - Linux: run `uninstall.sh` in Yoru's folder (`~/.local/share/yoru` if you used
     `install.sh`). It leaves your episodes, settings and history, and names the
     folders they are in.
   - Android: uninstall Yoru like any other app.
3. Delete what is left, if you don't want it any more. This deletes your history
   too:
   - Windows: `%LOCALAPPDATA%\yoru` and `%LOCALAPPDATA%\yoru-desktop`.
   - Mac: `~/.yoru`, `~/Library/Application Support/Yoru`,
     `~/Library/Application Support/yoru-desktop` and `~/Library/Caches/yoru-desktop`.
   - Linux: `~/.yoru`, `~/.local/share/yoru`, `~/.local/share/yoru-desktop`,
     `~/.config/yoru-desktop` and `~/.cache/yoru-desktop`.
   - Any folder you picked yourself; see [Setup](#setup).
4. On Windows, delete the inbound rules whose names start with *Yoru* in Windows
   Defender Firewall.
5. If you connected them, remove Yoru in your AniList and MyAnimeList account
   settings, and delete your DuckDNS name.

</details>

## Setup

The first start opens a setup guide (`/setup`). It fetches ffmpeg and any
extras, takes your torrent sites and list, and sets how Yoru runs.

- **Torrent sites.** Yoru ships with none. Add them in the guide or under
  Settings → Quality and releases: the feed type the site serves (`nyaa` or
  `tokyotosho`), its address, and whether it is searched only for titles the
  catalogue marks adult. Test runs one search first.
- **AniList and MyAnimeList** connect in one step from the guide or Settings →
  Accounts. Only on a port other than 4321 does MyAnimeList need
  [an app of your own](https://myanimelist.net/apiconfig), with
  `http://localhost:<port>/mal/callback` as its redirect.
- **Japanese subtitles** from Jimaku need a key from <https://jimaku.cc>,
  pasted in Settings → Audio and subtitles on this machine.
- **Peers** reach the torrent engine on port 4240 (TCP and UDP;
  `[torrent] listen_port` in `config.toml` changes it), and Yoru asks the router
  to forward it over UPnP (`upnp = false` in the same section stops that).

<details>
<summary><b>Torrent sites in config.toml</b></summary>

`config.toml`, written on first run beside the binary (the Mac app:
`~/Library/Application Support/Yoru`), takes the same as blocks; restart after
editing. Once a list is saved in the app, these blocks are ignored.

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
Picked in the guide, Yoru copies the database there and restarts to use it.

Every folder Yoru writes to is a `config.toml` setting; relative paths are
beside `config.toml`, and a restart applies them:

```toml
data_dir = "data"        # database and window profile
cache_dir = "cache"      # downloaded episodes, transcodes, thumbnails, updates
bin_dir = "bin"          # ffmpeg, mpv, shaders
```

VLC is found on PATH, in Program Files or in the Mac's Applications folder. An
install anywhere else (another drive, a portable copy) is named with `vlc_path`,
its folder or its binary:

```toml
vlc_path = 'E:\VideoLAN\VLC'
```

</details>

## Phones and TVs

Turn on **Settings → Phones and TVs → Allow other devices**; no restart needed.
Anything off this machine then needs a token, so the same page shows a QR code
to scan. A TV or console shows a short code instead: open Yoru's address on it
and type that code under **Pair a device**. Loopback stays open, so watching on
the machine itself needs nothing.

Yoru has to stay running on the PC; on Windows, Settings → This computer can keep
it in the tray when the window closes. Away from home, a phone needs a VPN into
your network (Tailscale, WireGuard) or a reverse proxy with your own domain.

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
one file, for 12 hours. A restart, **Sign out all devices** or removing an
accepted device ends it sooner. It never carries the access token.

</details>

<details>
<summary><b>Installing Yoru as an app on a phone</b></summary>

Android only installs a site as an app (its own window, no address bar) over
HTTPS, so Yoru needs a name and a certificate the phone trusts. Yoru gets both
itself from a free [DuckDNS](https://www.duckdns.org) name; nothing is installed
on the phone:

1. Sign in at duckdns.org, add a name (say `myyoru`) and copy the token.
2. In **Settings → Phones and TVs → Install as an app on a phone**, paste the name and
   the token.

A minute or two later the QR code leads to `https://myyoru.duckdns.org:4321`.
Open it on the phone and choose **Install app** (Brave, Chrome) or **Add to Home
Screen** (Safari). Yoru points the name at this machine's home address, fetches
a Let's Encrypt certificate and renews it. `http://localhost:4321` keeps working
on this machine, on the same port.

On any device but this machine, these need that address: saving episodes, alerts
with the app closed, casting to a Chromecast, Anime4K and smooth motion.

The name points at a private address, so this works on the home network only,
and a few routers refuse such names ("DNS rebinding protection"); Settings
checks yours and says so.

To use a certificate of your own instead (your domain, or `tailscale cert`),
point `config.toml` at the files; Yoru rereads them when they are renewed:

```toml
tls_cert = 'yoru.example.com.crt'
tls_key = 'yoru.example.com.key'
```

After moving to a new PC, make a new certificate there: the old one's name still
leads phones to the old PC.

</details>

<details>
<summary><b>Behind a reverse proxy</b></summary>

Give Yoru a domain or subdomain of its own (a sub-path is not supported).
Forwarded client addresses are believed only from a proxy on this machine. Open
your domain on the device, then finish pairing on the PC under Settings → Phones and
TVs.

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

The torrent engine in `internal/bt` grew out of anacrolix/torrent, its DHT and its uTP
library, and those files stay under the [Mozilla Public License 2.0](internal/bt/LICENSE),
as that license requires.

### Credits

Where Yoru's anime information comes from (Yoru isn't affiliated with any of them):

- [AniList](https://anilist.co): show details, lists and schedules
- MyAnimeList, through [Tenrai](https://tenrai.org): missing English episode titles, filler
  and recap flags, cast and staff
- [TheTVDB](https://thetvdb.com) and [AniDB](https://anidb.net), through ani.zip: episode titles,
  numbering and pictures
- [AniSkip](https://github.com/aniskip): opening and ending times, and where you share yours
- [SeaDex](https://seadex.moe): the best release of a show
- [TRaSH Guides](https://trash-guides.info), under the MIT License: release group grades
- [AniFiller](https://github.com/AniraTeam/AniFiller) and [Anime Filler List](https://www.animefillerlist.com):
  filler episodes
- manami-project's [anime-offline-database](https://github.com/manami-project/anime-offline-database),
  under the [Open Database License](https://opendatacommons.org/licenses/odbl/1-0/): anime names and
  the links between sites' ids
- nattadasu's [animeApi](https://github.com/nattadasu/animeApi): the links between sites' ids
- [Jimaku](https://jimaku.cc): Japanese subtitles

The Windows, Mac and Linux downloads come with the licenses of everything inside them,
in `THIRD-PARTY.txt` and, where the app is in it, `THIRD-PARTY-APP.txt`.

Built into the app:

- [GPUI](https://github.com/zed-industries/zed), [GPUI Fast](https://github.com/longbridge/gpui-fast)
  and [GPUI Kit](https://github.com/longbridge/gpui-kit), under the Apache License 2.0: the app's windows
  and controls
- [FFmpeg](https://ffmpeg.org), under the LGPL: Yoru's own player (on Windows a download)
- [FlyHigh Engine](https://github.com/getflyhigh/flyhigh-engine), under the Apache License 2.0: smooth
  motion on Mac and Linux (on Windows a download); its code is in the Android app too
- [libass](https://github.com/libass/libass), under the ISC License: styled subtitles
- [Anime4K](https://github.com/bloc97/Anime4K), under the MIT License: upscaling
- [Lucide](https://lucide.dev), under the ISC License: icons

Built into Yoru's web page:

- [JASSUB](https://github.com/ThaUnknown/jassub) (libass), under the LGPL: styled subtitles
- [hls.js](https://github.com/video-dev/hls.js), under the Apache License 2.0: playing in the browser
- [libpgs](https://github.com/Arcus92/libpgs-js), under the MIT License: Blu-ray picture subtitles
- [Anime4K-WebGPU](https://github.com/Anime4KWebBoost/Anime4K-WebGPU), under the MIT License: upscaling
  in the browser
- [React](https://react.dev), under the MIT License, and the [Inter](https://github.com/rsms/inter) and
  [Outfit](https://github.com/Outfitio/Outfit-Fonts) fonts, under the SIL Open Font License

Programs Yoru downloads when you turn on what needs them (not bundled):

- [FlyHigh Engine](https://github.com/getflyhigh/flyhigh-engine): smooth motion. Code under the
  Apache License 2.0, model weights under [CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/);
  Yoru fetches its web release, unmodified, from [a mirror](https://github.com/Tons-7/flyhigh-engine/releases)
- [FFmpeg](https://ffmpeg.org), under the LGPL/GPL: converting and reading episodes
- [mpv](https://mpv.io), under the GPL/LGPL, and [Anime4K](https://github.com/bloc97/Anime4K), under the
  MIT License: the optional separate player and its upscaling
- [cloudflared](https://github.com/cloudflare/cloudflared), under the Apache License 2.0: hosting a
  watch-together room through Cloudflare's quick tunnel

## For developers

### Building from source

Needs Go 1.26 and Node.js 24 with pnpm.

```powershell
# Build the frontend and the binary that embeds it
./scripts/build.ps1

./yoru.exe
```

That is the server with the web page. On its own it opens in a browser window (or go
to <http://localhost:4321>); the setup guide fetches the tools. Builds without
`-Version` are `dev` and never update themselves.

On **macOS and Linux** build with `scripts/build.sh` and run `./yoru`. The
first-run screen downloads what it can (ffmpeg on Linux) into `bin/`; what has
no clean prebuilt binary (ffmpeg on macOS, and mpv everywhere but Windows) is a
package-manager install Yoru then finds on `PATH` (`brew install ffmpeg-full mpv`,
`apt install ffmpeg mpv`). mpv is only the optional separate player; the browser
player needs just ffmpeg.

**The app** is in `desktop/` and needs Rust from <https://rustup.rs> and FFmpeg 9.1
with its libraries:

- **Windows:** Visual Studio's C++ build tools, and FFmpeg from
  `winget install Gyan.FFmpeg.Shared` or a folder named in `YORU_FFMPEG`. Then
  `./scripts/build-desktop.ps1` puts `yoru-desktop.exe` beside `yoru.exe`, and
  `yoru.exe` opens it.
- **Mac and Linux:** `desktop/pack/ffmpeg.sh` builds FFmpeg from its source. With
  `YORU_FFMPEG` set to its folder, `desktop/pack/mac.sh <version>` or
  `desktop/pack/linux.sh <version>` builds the app, the server and the package.
  `desktop/pack/linux/Dockerfile` lists the libraries the app needs on Linux.
- **Android:** `phone/ffmpeg.sh`, then `phone/build.ps1`, with the Android SDK and NDK.

### Development

Run `./scripts/build.ps1` once first: it installs the web packages and builds
`web/dist`, which the Go code embeds.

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
pnpm release-check               # Go suite, then the browser checks on a throwaway Yoru
```

The dev server proxies `/api` to a running `yoru.exe`, so start the binary
first and edit the frontend against it. `pnpm release-check` needs no
running Yoru: each check gets its own instance, data and ports.

### Releasing

`./scripts/package.ps1 -Version 2026.08.27 -Publish -NotesFile notes.md`
(needs `gh auth login` once and the release signing key). It builds the Windows
app, takes the Mac and Linux apps (from the *Native app* run on GitHub, started
with the same version) and the phone app (`phone/build.ps1 -Ship`) from
`dist/native`, and attaches them with `SHA256SUMS.txt` and its signature, which
the updater verifies before touching anything. A packaged build checks GitHub
releases on launch and every 6 hours.

Copies from before the native app download `yoru-<version>-update.zip` or
`yoru-<version>-<os>-<arch>.zip`. These hold `cmd/mover`, which puts the whole
new package in place. `scripts/movecheck` updates a real older copy this way.

### Layout

```
cmd/yoru          entrypoint and wiring
cmd/mover         takes copies from before the native app to it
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
  config          config.toml, folders and defaults
  server          HTTP handlers
  jobs            recurring background work
  update          self-update: check, download, verify, swap
  install         puts a whole new package in place of the old one
  desktop         starts the app and talks to it
  deps            fetching the player, ffmpeg, mpv, FlyHigh and cloudflared
  tunnel, certs   watch-together tunnel; DuckDNS and Let's Encrypt
  push, discord   phone alerts; Discord presence
  metadata, film  episode titles and pictures; film series
  jimaku, sound   Japanese subtitles; audio filters
  tray, proc      Windows tray and OS helpers (also power, disk, firewall, shortcut)
desktop           the app for Windows, Mac and Linux, in Rust on GPUI
  src/video       Yoru's own player: decoding, picture, subtitles, sound
  pack            the Mac and Linux packages
phone             the Android app: the same Rust code with a Java shell
web               the single-page app, embedded into the binary
scripts           build, release, dependency version bumps and test helpers
```

Handlers contain no SQL; `store` owns every statement;
`library` owns the decisions. The frontend is compiled into `web/dist` and
embedded by `web/embed.go`, which is why the build script does the frontend
first.
