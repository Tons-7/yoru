use super::{carry, own, pc};
use crate::here::alone;
use crate::parts::on_phone;
use crate::rules::options::Kind;
pub use crate::rules::options::NEXT;
use crate::state::places::Tab;
use crate::system::motion;

const HOW_PHONES_PLAY: &str = if cfg!(target_os = "android") { "How this device plays" } else { "How phones play" };

pub struct Group {
    pub tab: Tab,
    pub title: &'static str,
    pub about: &'static str,
    pub words: &'static str,
    pub folds: bool,
    pub rows: &'static [Named],
}

pub struct Named {
    pub id: &'static str,
    pub name: &'static str,
    pub words: &'static str,
    pub about: &'static str,
}

pub struct OwnRow {
    pub id: &'static str,
    pub key: &'static str,
    pub kind: Kind,
    pub default: &'static str,
    pub choices: &'static [(&'static str, &'static str)],
    pub title: &'static str,
    pub about: &'static str,
    pub words: &'static str,
}

impl OwnRow {
    pub fn usual(&self) -> &'static str {
        if self.key == own::SIZE { self.nearest(motion::text()) } else { self.default }
    }

    fn nearest(&self, wanted: f32) -> &'static str {
        let far = |value: &str| value.parse().map_or(f32::MAX, |value: f32| (value - wanted).abs());
        let values = self.choices.iter().map(|(value, _)| *value);
        values.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(self.default)
    }

    pub fn takes(&self, value: &str) -> bool {
        match self.kind {
            Kind::Switch => matches!(value, "true" | "false"),
            _ => self.choices.iter().any(|(known, _)| *known == value),
        }
    }
}

const fn it(id: &'static str) -> Named {
    Named { id, name: "", words: "", about: "" }
}

const fn called(id: &'static str, name: &'static str, words: &'static str) -> Named {
    Named { id, name, words, about: "" }
}

const fn helped(id: &'static str, about: &'static str) -> Named {
    Named { id, name: "", words: "", about }
}

const fn group(tab: Tab, title: &'static str, about: &'static str, rows: &'static [Named]) -> Group {
    Group { tab, title, about, words: "", folds: false, rows }
}

const fn folded(tab: Tab, title: &'static str, about: &'static str, rows: &'static [Named]) -> Group {
    Group { folds: true, ..group(tab, title, about, rows) }
}

const fn own_switch(id: &'static str, key: &'static str, title: &'static str, about: &'static str) -> OwnRow {
    OwnRow { id, key, kind: Kind::Switch, default: "true", choices: &[], title, about, words: "" }
}

pub const LEFT_LIST: [(&str, &[Tab]); 3] = [
    ("Watching", &[Tab::Playback, Tab::Language, Tab::Sound, Tab::Quality]),
    ("You", &[Tab::Appearance, Tab::Accounts, Tab::Library, Tab::Notifications]),
    (here!(This), &[Tab::Downloads, Tab::Storage, Tab::Devices, Tab::Computer, Tab::About]),
];

pub fn listed(tabs: &'static [Tab]) -> impl Iterator<Item = Tab> {
    tabs.iter().copied().filter(|tab| !on_phone() || *tab != Tab::Computer)
}

pub fn icon(tab: Tab) -> &'static str {
    match tab {
        Tab::New => "sparkles",
        Tab::Playback => "play",
        Tab::Language => "languages",
        Tab::Sound => "sliders-horizontal",
        Tab::Quality => "gauge",
        Tab::Appearance => "palette",
        Tab::Accounts => "user",
        Tab::Library => "library",
        Tab::Notifications => "bell",
        Tab::Downloads => "download",
        Tab::Storage => "hard-drive",
        Tab::Devices => "smartphone",
        Tab::Computer => "monitor",
        Tab::About => "info",
    }
}

pub const OWN: [OwnRow; 8] = [
    OwnRow {
        id: pc::ROW,
        key: pc::ROW,
        kind: Kind::Action,
        default: "",
        choices: &[],
        title: "Yoru on your PC",
        about: "",
        words: "computer connect pair wifi server address remote",
    },
    OwnRow {
        id: "own.menu",
        key: own::MENU,
        kind: Kind::Choice,
        default: "bottom",
        choices: &[("bottom", "Bottom"), ("side", "Side")],
        title: "Main menu",
        about: "",
        words: "sidebar floating bar dock navigation position",
    },
    own_switch(
        "own.player_left",
        own::PLAYER_LEFT,
        "Open the player as I left it",
        "In full screen again when the last episode was.",
    ),
    own_switch("own.letters", own::LETTERS, "Single letter keys outside the player", "Like D for Downloads."),
    OwnRow {
        id: "own.size",
        key: own::SIZE,
        kind: Kind::Choice,
        default: "1",
        choices: &[
            ("0.8", "80%"),
            ("0.9", "90%"),
            ("1", "100%"),
            ("1.1", "110%"),
            ("1.25", "125%"),
            ("1.5", "150%"),
            ("1.75", "175%"),
            ("2", "200%"),
        ],
        title: "Size of everything",
        about: if cfg!(target_os = "android") {
            ""
        } else if cfg!(target_os = "macos") {
            "Also with \u{2318} and plus, minus or 0."
        } else {
            "Also with Ctrl and plus, minus or 0."
        },
        words: "zoom scale text bigger smaller font large",
    },
    OwnRow {
        id: "own.covers",
        key: own::COVERS,
        kind: Kind::Choice,
        default: "large",
        choices: &[("small", "Small"), ("medium", "Medium"), ("large", "Large")],
        title: "Cover size",
        about: "",
        words: "poster grid columns",
    },
    OwnRow {
        id: "own.motion",
        key: own::MOTION,
        kind: Kind::Choice,
        default: "system",
        choices: &[("system", "Like the system"), ("on", "On"), ("off", "Off")],
        title: "Reduce motion",
        about: "",
        words: "animation still accessibility",
    },
    own_switch(
        "own.info_card",
        own::REST,
        "Info card when resting on a cover",
        "Off, the card opens with I or from the ⋯ menu.",
    ),
];

const SHARPER_HERE: &str = "Sharpens the picture with Anime4K. Uses more battery.";
const SHARPER_THERE: &str =
    "Sharpens the picture on computers. This device has its own switch in the player, under Sharper picture.";

pub const SAID: [(&str, &str); 23] = [
    ("Starts as soon as the page opens.", "Starts as soon as the episode opens."),
    ("untouched, Auto next stops and asks.", "untouched, Yoru stops and asks."),
    ("Needs Auto next episode.", "Needs Play next by itself."),
    (
        "mpv and VLC play on this computer only; phones and TVs use the browser.",
        concat!("mpv and VLC play on ", here!(), " only. Other devices use Yoru's own player."),
    ),
    ("Change the player's keys on this device.", "Change the player's keys."),
    (
        "Sharpens the picture. Needs mpv or a browser with WebGPU; phones keep it off unless turned on there.",
        if cfg!(target_os = "android") {
            SHARPER_HERE
        } else {
            "Sharpens the picture with Anime4K, in Yoru and mpv. Phones keep it off unless turned on there."
        },
    ),
    (
        "Adds frames for smoother motion. Phones stay off unless turned on there.",
        if cfg!(target_os = "android") {
            "Adds frames for smoother motion, on computers."
        } else {
            "Adds frames for smoother motion. Phones don't have it yet."
        },
    ),
    (
        "Dims sudden bright flashes, on every device, and in mpv from the next episode. Not in VLC, and not in \
         episodes already saved on a device: save those again. Not a guarantee against photosensitive epilepsy. \
         Episodes are converted while it's on.",
        if cfg!(target_os = "android") {
            "Dims sudden bright flashes, except in VLC. No guarantee against photosensitive epilepsy."
        } else {
            "Dims sudden bright flashes, except in VLC and in episodes saved in a phone's browser. No guarantee \
             against photosensitive epilepsy."
        },
    ),
    ("Nothing alerts you until New episode alerts is on.", "Needs New episode alerts."),
    (
        "Your profile shows the show, episode and time left. Needs the Discord desktop app here; adult titles and \
         shows marked private on AniList never show.",
        concat!("Needs the Discord app on ", here!(), ". Adult titles and shows private on AniList never show."),
    ),
    ("On every device. Reorder them with Edit Home, at the top of Home.", "Reorder them with Edit Home."),
    ("Yoru ships with no torrent sites. Add one below: its feed type and address.", ""),
    ("No release sites yet. Add one on the computer Yoru runs on.", ""),
    ("Watched episodes stay until the budget is full.", "They stay until the room is full."),
    ("Episodes you keep go too, once watched.", ""),
    ("Yoru starts when you open it.", ""),
    ("This computer stays awake until downloads finish.", ""),
    ("Development build: updates aren't checked.", ""),
    ("From the next start. F11 switches either way.", "Changes at once. F11 switches either way."),
    ("From the next start.", "Changes at once."),
    ("A DuckDNS name below avoids that.", "In a browser, a DuckDNS name avoids that."),
    ("Use mpv or the browser.", "Use Yoru's own player or mpv."),
    ("Until then the QR code uses the plain link.", "Until then the code uses the plain link."),
];

pub static GROUPS: [Group; 46] = [
    group(
        Tab::Playback,
        "When an episode ends",
        "",
        &[
            called("playback.autonext", "Play next by itself", "auto next episode"),
            it("playback.still_watching"),
            it("playback.ask_score"),
            it("sync.progress_at"),
        ],
    ),
    group(
        Tab::Playback,
        "Player",
        "",
        &[
            it("playback.player"),
            called("playback.autoplay", "Start playing when opened", "auto play autoplay"),
            called("own.player_left", "", "full screen remember window"),
        ],
    ),
    group(
        Tab::Playback,
        "Skipping",
        "Auto skips for you, with Undo. Each show can have its own choice.",
        &[
            it("playback.autoskip_op"),
            it("playback.autoskip_ed"),
            it("playback.skip_keep_bookends"),
            it("playback.autoskip_recap"),
            it("playback.autoskip_preview"),
            it("playback.skip_chapters"),
            it("playback.skip_filler"),
            it("skip-finder"),
            it("skips.share"),
        ],
    ),
    group(
        Tab::Playback,
        "Keys",
        "",
        &[it("keyboard-shortcuts"), called("own.letters", "", "shortcuts hotkeys keyboard accessibility")],
    ),
    group(Tab::Playback, "Casting", "To a TV at home, from the player's menu.", &[it("cast.burn_subtitles")]),
    group(
        Tab::Language,
        "Languages",
        "",
        &[
            called("audio.prefer", "Audio", "sound voices audio preference"),
            it("subtitle.languages"),
            it("subtitle.with_dub"),
            it("jimaku"),
        ],
    ),
    group(Tab::Language, "Subtitle style", "", &[it("subtitle.look"), it("subtitle.raise")]),
    Group {
        tab: Tab::Sound,
        title: "Picture",
        about: "",
        words: "in yoru",
        folds: false,
        rows: &[
            called("playback.anime4k", "Sharper picture", "anime4k upscaling"),
            called("playback.anime4k_mode", "Sharpening mode", "sharper picture"),
            it("playback.smooth"),
            called("playback.smooth_rate", "Smooth motion frame rate", "60fps"),
            it("playback.smooth_held"),
            it("playback.gpu_hdr"),
            it("playback.soften_flashing"),
        ],
    },
    group(
        Tab::Sound,
        "Sound",
        "Also in the player, under Settings, Sound.",
        &[
            it("playback.voice"),
            it("playback.night"),
            it("playback.headphones"),
            it("playback.mono"),
            it("playback.boost"),
        ],
    ),
    folded(
        Tab::Sound,
        "Only in mpv and VLC",
        "Yoru's own player doesn't use these.",
        &[it("playback.gpu_upscale"), it("playback.anime4k_size"), it("playback.mpv_hwdec"), it("playback.mpv_deband")],
    ),
    group(
        Tab::Quality,
        "Quality",
        "What Yoru picks when it finds an episode.",
        &[it("quality.prefer"), it("quality.codec"), it("quality.max_auto_bytes"), it("quality.allow_hi10p")],
    ),
    group(
        Tab::Quality,
        "Release groups",
        "",
        &[it("release.prefer_groups"), it("release.avoid_groups"), it("release.exclude_terms"), it("release.avoid_lq")],
    ),
    group(Tab::Quality, "Release sites", "Where Yoru looks for episodes.", &[it("release-sites")]),
    group(Tab::Appearance, "Colours", "", &[it("display.theme"), it("display.black")]),
    group(
        Tab::Appearance,
        "Layout",
        "",
        &[
            it("own.menu"),
            it("own.size"),
            it("own.covers"),
            it("own.motion"),
            called("own.info_card", "", "hover details popup"),
        ],
    ),
    group(Tab::Appearance, "Names and spoilers", "", &[it("display.titles"), it("display.spoilers")]),
    group(Tab::Appearance, "Home", "", &[it("home.hidden"), it("home.adult_picks"), it("not-interested")]),
    group(Tab::Accounts, "Profile", "", &[it("profile-name"), it("profile-picture")]),
    group(
        Tab::Accounts,
        "AniList",
        "Progress syncs automatically as you watch.",
        &[it("anilist"), called("anilist-import", "Import your AniList list", "merge replace")],
    ),
    group(Tab::Accounts, "MyAnimeList", "Optional. Progress syncs here the same way.", &[it("mal")]),
    group(Tab::Accounts, "Sync", "Your changes are sent right away.", &[it("sync.auto"), it("sync.poll_seconds")]),
    group(Tab::Accounts, "Discord", "", &[it("discord.enabled"), it("discord.everywhere")]),
    group(Tab::Library, "Your own files", "", &[it("local-folders")]),
    group(
        Tab::Library,
        "Backup",
        "Your list, ratings and favourites in one file. Importing merges: progress never moves backwards.",
        &[it("export"), it("import"), it("full-backup"), it("restore-backup")],
    ),
    group(
        Tab::Notifications,
        "Alerts",
        "For shows with alerts on and shows you're watching.",
        &[
            it("notify.enabled"),
            it("notify.releases"),
            called("alerts-here", concat!("Alerts on ", here!()), "windows notification test"),
        ],
    ),
    group(
        Tab::Downloads,
        "Next episode",
        "",
        &[
            it("playback.prepare_next"),
            it("playback.ready_next"),
            it("cache.prefetch_next"),
            it("cache.prefetch_sequel"),
            it("cache.prefetch_full"),
        ],
    ),
    group(
        Tab::Downloads,
        "Auto-download",
        "Picked by Quality and releases.",
        &[it("autodownload.enabled"), it("autodownload.wait_hours"), it("auto-download-preview")],
    ),
    group(
        Tab::Downloads,
        "Queue",
        "",
        &[it("downloads.on_mobile_data"), it("downloads.while_watching"), it("downloads.parallel")],
    ),
    group(
        Tab::Downloads,
        "Connection",
        "",
        &[
            it("downloads.limit_bytes"),
            it("display.speed"),
            it("downloads.adapter"),
            it("downloads.upload"),
            it("incoming-peers"),
        ],
    ),
    group(
        Tab::Storage,
        "Space",
        "",
        &[
            Named {
                about: "When it's full, the oldest go first. Episodes you keep don't count.",
                ..called("cache.budget_bytes", "Room for watched episodes", "budget")
            },
            called("cache.autodelete", "After you finish an episode", "auto-delete watched"),
            it("cache.autodelete_downloads"),
        ],
    ),
    group(Tab::Storage, "Clean up", "", &[it("in-use"), it("orphaned-files")]),
    group(Tab::Storage, "Where things go", "", &[it("folders")]),
    group(Tab::Devices, "Your PC", "", &[it(pc::ROW)]),
    group(Tab::Devices, "Your other devices", "", &[it(carry::ROW)]),
    group(
        Tab::Devices,
        "Watch on your phone or TV",
        "Devices on your network get in only with this link.",
        &[it("allow-devices"), it("pairing-link"), it("pair-device"), it("proxy")],
    ),
    group(Tab::Devices, "Install as an app on a phone", "", &[called("https", "DuckDNS", "install app phone https")]),
    group(
        Tab::Devices,
        "Security",
        "",
        &[called("firewall", "", "windows public networks"), it("approval"), it("known-devices"), it("paired-devices")],
    ),
    Group {
        tab: Tab::Devices,
        title: HOW_PHONES_PLAY,
        about: "",
        words: "on mobile data streaming quality cellular wifi saver",
        folds: false,
        rows: &[it("on-mobile-data"), it("streaming-quality")],
    },
    group(Tab::Computer, "Window", "", &[it("window.mode"), it("window.on_close")]),
    group(Tab::Computer, "Start", "", &[it("start-at-sign-in"), it("start-menu")]),
    group(Tab::Computer, "Sleep", "", &[it("power.awake_watching"), it("power.awake_downloading")]),
    Group {
        tab: Tab::About,
        title: "Version",
        about: "",
        words: "yoru update release notes",
        folds: false,
        rows: &[it("update"), it("update.auto"), it("whats-new")],
    },
    group(
        Tab::About,
        "Help",
        "",
        &[
            it("setup-guide"),
            helped(
                "log",
                "Send it only to someone you trust: it names your shows, files, accounts, devices and network addresses.",
            ),
        ],
    ),
    group(Tab::About, "Programs Yoru uses", "", &[it("programs"), it("converting")]),
    folded(
        Tab::About,
        "Data",
        "Where Yoru's anime information comes from. Yoru isn't affiliated with any of them.",
        &[it("sources")],
    ),
    folded(Tab::About, "Background jobs", "Syncing, release checks and data mirrors.", &[it("jobs")]),
];

pub const NEVER_ON_A_PHONE: [&str; 16] = [
    "keyboard-shortcuts",
    "own.letters",
    "own.menu",
    "own.player_left",
    "own.info_card",
    "playback.player",
    "playback.gpu_upscale",
    "playback.gpu_hdr",
    "playback.mpv_hwdec",
    "playback.mpv_deband",
    "window.mode",
    "window.on_close",
    "start-at-sign-in",
    "start-menu",
    "power.awake_watching",
    "power.awake_downloading",
];

pub const NOT_ON_A_PHONE: [&str; 21] = [
    "playback.smooth",
    "playback.smooth_rate",
    "playback.smooth_held",
    "update.auto",
    "local-folders",
    "playback.anime4k_size",
    "skip-finder",
    "discord.enabled",
    "discord.everywhere",
    "folders",
    "programs",
    "converting",
    "allow-devices",
    "pairing-link",
    "pair-device",
    "proxy",
    "https",
    "firewall",
    "approval",
    "known-devices",
    "paired-devices",
];

pub const PHONES_PLAY: &str = "On mobile data and Streaming quality are set on each phone, in its own Yoru.";

pub fn said(words: &str) -> String {
    let mut words = words.to_string();
    for (old, new) in SAID {
        if words.contains(old) {
            words = words.replace(old, new);
        }
    }
    if on_phone() && !alone() && words == SHARPER_HERE { SHARPER_THERE.into() } else { words }
}

pub fn own_row(id: &str) -> Option<&'static OwnRow> {
    OWN.iter().find(|row| row.id == id)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::rules::options::{self, Kept, Native, UNLISTED};

    const ELSEWHERE: [(&str, &str); 2] = [
        ("home.order", "The order of the rows on Home, changed with Edit Home at the top of Home."),
        ("home.folded", "The rows folded on Home, changed on Home itself."),
    ];

    fn prefs_file() -> Option<PathBuf> {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        here.ancestors().map(|up| up.join("internal").join("store").join("prefs.go")).find(|file| file.is_file())
    }

    fn keys_of(source: &str) -> BTreeSet<String> {
        let start = source.find("var Defaults = map[string]string{").expect("the list of defaults");
        let list = &source[start..];
        let list = &list[..list.find("\n}").expect("its end")];
        let key = |line: &str| Some(line.trim().strip_prefix('"')?.split_once("\":")?.0.to_string());
        list.lines().filter_map(key).collect()
    }

    fn ids() -> Vec<&'static str> {
        GROUPS.iter().flat_map(|group| group.rows).map(|row| row.id).collect()
    }

    #[test]
    fn every_setting_the_server_keeps_has_a_row_or_a_reason() {
        let file = prefs_file().expect("internal/store/prefs.go above this crate");
        let keys = keys_of(&std::fs::read_to_string(file).unwrap());
        assert!(keys.len() > 60, "only {} keys read", keys.len());
        let shown = ids();
        let rows = options::GROUPS.iter().flat_map(|group| group.rows).filter(|row| shown.contains(&row.id));
        let kept = |kept: Kept| if let Kept::Server(key) = kept { Some(key) } else { None };
        let mut known: BTreeSet<&str> = rows.filter_map(|row| kept(row.kept)).collect();
        known.extend(UNLISTED.iter().filter(|one| !one.place.is_empty()).filter_map(|one| kept(one.kept)));
        known.extend(ELSEWHERE.iter().map(|(key, _)| *key));
        let without: Vec<_> = keys.iter().filter(|key| !known.contains(key.as_str())).collect();
        assert!(without.is_empty(), "no row and no reason: {without:?}");
        let gone: Vec<_> = known.iter().filter(|key| !keys.contains(**key)).collect();
        assert!(gone.is_empty(), "the server does not keep: {gone:?}");
    }

    #[test]
    fn every_row_of_today_is_shown_once() {
        let shown = ids();
        let once: BTreeSet<_> = shown.iter().collect();
        assert_eq!(once.len(), shown.len(), "a row is shown twice");
        for row in options::GROUPS.iter().flat_map(|group| group.rows) {
            let gone = matches!(row.native, Native::Gone(_));
            assert_eq!(shown.contains(&row.id), !gone, "{}", row.id);
        }
        for id in shown {
            assert!(options::Row::find(id).is_some() || own_row(id).is_some(), "{id}");
        }
    }

    #[test]
    fn every_tab_is_in_the_left_list_once_and_has_groups() {
        let listed: Vec<Tab> = LEFT_LIST.iter().flat_map(|(_, tabs)| tabs.iter().copied()).collect();
        for tab in Tab::ALL.into_iter().filter(|tab| *tab != Tab::New) {
            assert_eq!(listed.iter().filter(|one| **one == tab).count(), 1, "{tab:?}");
            assert!(GROUPS.iter().any(|group| group.tab == tab), "{tab:?}");
            assert!(crate::assets::has_icon(icon(tab)), "{tab:?}");
        }
    }

    #[test]
    fn what_a_phone_leaves_out_is_a_real_row() {
        for id in NEVER_ON_A_PHONE.iter().chain(&NOT_ON_A_PHONE) {
            assert!(ids().contains(id), "{id}");
        }
    }

    #[test]
    fn own_rows_offer_their_default() {
        for row in &OWN {
            let known = matches!(row.kind, Kind::Switch | Kind::Action)
                || row.choices.iter().any(|(value, _)| *value == row.default);
            assert!(known, "{}", row.id);
            assert!(ids().contains(&row.id), "{}", row.id);
        }
    }

    #[test]
    fn the_systems_text_size_starts_at_a_size_yoru_offers() {
        let size = own_row("own.size").unwrap();
        for (text, wanted) in [(1., "1"), (0.5, "0.8"), (1.02, "1"), (1.15, "1.1"), (1.3, "1.25"), (2.25, "2")] {
            assert_eq!(size.nearest(text), wanted, "{text}");
        }
        assert!(OWN.iter().all(|row| row.usual() == row.default));
    }

    #[test]
    fn no_text_names_the_browser_as_this_app() {
        assert_eq!(said("Starts as soon as the page opens."), "Starts as soon as the episode opens.");
        assert_eq!(
            said("After this many episodes untouched, Auto next stops and asks."),
            "After this many episodes untouched, Yoru stops and asks."
        );
        assert_eq!(
            said("VLC can't soften flashing. Use mpv or the browser."),
            "VLC can't soften flashing. Use Yoru's own player or mpv."
        );
        assert!(SAID.iter().all(|(_, new)| !new.contains('\u{2014}')));
    }

    #[test]
    fn long_help_is_cut_and_keeps_its_warning() {
        let about = |id: &str| said(&options::Row::find(id).unwrap().about(&options::Facts::default()));
        let flashing = about("playback.soften_flashing");
        assert!(flashing.contains("No guarantee") && !flashing.contains("converted"), "{flashing}");
        assert!(about("discord.enabled").starts_with("Needs the Discord app"));
        assert_eq!(said("Yoru starts when you open it."), "");
    }
}
