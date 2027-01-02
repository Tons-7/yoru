use std::collections::BTreeSet;

use crate::parts::on_phone;
use crate::rules::activity::size;
use crate::rules::options::Facts;
use crate::server::devices::Firewall;
use crate::server::settings::Account;
use crate::server::system::{Component, Install, InstallStage, Setup};
use crate::state::places::Step;

pub const PASSED: &str = "yoru.setup.passed";
pub const PICKED: &str = "yoru.setup.picked";
pub const BUDGETS: [i64; 5] = [5, 10, 20, 40, 80];
pub const GB: i64 = 1 << 30;
const FIRST_PICKS: &str = "player,ffmpeg,motion,flyhigh,cloudflared";
pub const PLAYER: &str = "player";
const ORDER: [&str; 7] = [PLAYER, "ffmpeg", "motion", "flyhigh", "cloudflared", "mpv", "anime4k"];
const NO_USE_ON_A_PHONE: [&str; 5] = ["ffmpeg", "flyhigh", "cloudflared", "mpv", "anime4k"];

pub struct Named {
    pub title: &'static str,
    pub short: &'static str,
    pub about: &'static str,
}

pub fn named(part: &str) -> Option<Named> {
    let (title, short, about) = match part {
        "ffmpeg" => {
            ("ffmpeg", "ffmpeg", "For phones, TVs, previews and finding openings. Yoru's own player doesn't use it.")
        }
        "player" => ("Yoru's player", "Player", "Plays every episode here as it is, with no conversion."),
        "motion" => {
            ("Smooth motion", "Smooth motion", "Extra frames between the episode's own, made by your graphics card.")
        }
        "flyhigh" if !cfg!(windows) => (
            "Smooth motion",
            "Smooth motion",
            "Extra frames between the episode's own, made by your graphics card. Here and in browsers.",
        ),
        "flyhigh" => (
            "Smooth motion in browsers",
            "Smooth motion in browsers",
            "The same for anyone who watches your Yoru in a browser.",
        ),
        "cloudflared" => (
            "Host watch-together rooms",
            "Rooms",
            "Only for opening your own room so friends anywhere can join. Joining a friend's room needs nothing.",
        ),
        "mpv" => ("mpv", "mpv", "A separate player window. Only if you prefer it to Yoru's own."),
        "anime4k" => ("Anime4K for mpv", "Anime4K for mpv", "The built-in player already has its own."),
        _ => return None,
    };
    Some(Named { title, short, about })
}

pub struct Choice {
    pub value: &'static str,
    pub short: &'static str,
    pub title: &'static str,
    pub about: &'static str,
}

const fn choice(value: &'static str, short: &'static str, title: &'static str, about: &'static str) -> Choice {
    Choice { value, short, title, about }
}

pub const SOUND: [Choice; 3] = [
    choice("sub", "Japanese", "Japanese, English subtitles", "The original voices, with English subtitles."),
    choice("dub", "English dub", "English dub", "Yoru tells you when there is no dub."),
    choice("either", "Either", "Either", "Whichever release is best."),
];

pub const PICTURE: [Choice; 3] = [
    choice("best", "Best there is", "Best there is", "The best release, 1080p first."),
    choice("720p", "Up to 720p", "Up to 720p", "Smaller files."),
    choice("480p", "Up to 480p", "Up to 480p", "For a slow connection."),
];

pub const NAMES: [Choice; 2] = [
    choice("english", "English", "English", "Like “Attack on Titan”."),
    choice("romaji", "Romaji", "Romaji", "Like “Shingeki no Kyojin”."),
];

pub const AFTER: [Choice; 3] = [
    choice("off", "Leave it", "Stays until space is needed", "It stays until space is needed."),
    choice("keep2", "After two", "Deleted two episodes later", "Deleted once two more are watched."),
    choice("now", "Right away", "Deleted once watched", "Deleted right after watching."),
];

pub fn chosen<'a>(all: &'a [Choice], value: &str) -> &'a Choice {
    all.iter().find(|choice| choice.value == value).unwrap_or(&all[0])
}

pub fn moving(stage: InstallStage) -> bool {
    !matches!(stage, InstallStage::Done | InstallStage::Failed)
}

pub fn progress<'a>(setup: &'a Setup, part: &str) -> Option<&'a Install> {
    setup.progress.iter().find(|progress| progress.component == part)
}

pub fn parts(setup: &Setup) -> Vec<&Component> {
    let known = ORDER.iter().filter_map(|name| setup.components.iter().find(|part| part.name == *name));
    let others = setup.components.iter().filter(|part| part.name != "engine" && !ORDER.contains(&part.name.as_str()));
    let fits = |part: &&Component| !cfg!(target_os = "android") || !NO_USE_ON_A_PHONE.contains(&part.name.as_str());
    known.chain(others).filter(fits).collect()
}

fn megabytes(size: &str) -> Option<f64> {
    let (number, unit) = size.trim().split_once(' ')?;
    let number: f64 = number.parse().ok()?;
    match unit {
        "MB" => Some(number),
        "GB" => Some(number * 1024.),
        _ => None,
    }
}

fn weight(setup: &Setup, names: &[String]) -> Option<String> {
    let sizes = setup.components.iter().filter(|part| names.contains(&part.name)).map(|part| megabytes(&part.size));
    let all = sizes.sum::<Option<f64>>()?;
    Some(format!("about {} MB", all.round()))
}

pub fn words_of(list: &str) -> BTreeSet<String> {
    list.split(',').filter(|word| !word.is_empty()).map(String::from).collect()
}

pub fn picks(kept: &str) -> BTreeSet<String> {
    match kept {
        "" => words_of(FIRST_PICKS),
        "-" => BTreeSet::new(),
        kept => words_of(kept),
    }
}

pub fn packed(picks: &BTreeSet<String>) -> String {
    if picks.is_empty() { "-".into() } else { picks.iter().cloned().collect::<Vec<_>>().join(",") }
}

pub fn locked(part: &Component, setup: &Setup, picks: &BTreeSet<String>) -> bool {
    let here = setup.components.iter().any(|other| other.name == part.needs && other.present);
    !part.needs.is_empty() && !here && !picks.contains(&part.needs)
}

pub fn wanted(setup: &Setup, picks: &BTreeSet<String>) -> Vec<String> {
    let running = |part: &Component| progress(setup, &part.name).is_some_and(|it| moving(it.stage));
    let open = |part: &&Component| {
        picks.contains(&part.name)
            && !part.present
            && part.manual.is_empty()
            && !locked(part, setup, picks)
            && !running(part)
    };
    parts(setup).into_iter().filter(open).map(|part| part.name.clone()).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Ready,
    Loading,
    Player,
    NoPlayer,
    Missing,
}

impl Ending {
    pub fn title(self) -> &'static str {
        match self {
            Self::Ready => "You're all set",
            Self::Loading | Self::Player => "Still downloading",
            Self::NoPlayer | Self::Missing => "Almost there",
        }
    }

    pub fn lead(self) -> &'static str {
        match self {
            Self::Ready => "Everything here can be changed later in Settings.",
            Self::Loading => "You can start watching. The rest of the download carries on by itself.",
            Self::Player => "Yoru's player is on its way. Episodes play as soon as it is here; look around meanwhile.",
            Self::NoPlayer => "Yoru's player is missing, so nothing can play yet.",
            Self::Missing => "Nothing can play yet. Look at what's marked Fix below.",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub done: bool,
    pub value: String,
    pub about: String,
    pub warn: Option<String>,
}

pub const STEPS: [Step; 5] = [Step::Sources, Step::Account, Step::Watching, Step::Storage, Step::Computer];

pub fn name(step: Step) -> &'static str {
    match step {
        Step::Welcome => "Welcome",
        Step::Sources => "Sources",
        Step::Account => "Your list",
        Step::Watching => "Watching",
        Step::Storage => "Storage",
        Step::Computer if on_phone() => "Alerts",
        Step::Computer => here!(This),
        Step::Done => "Done",
    }
}

pub fn after(step: Step) -> Step {
    let at = Step::ALL.iter().position(|other| *other == step).unwrap_or_default();
    Step::ALL[(at + 1).min(Step::ALL.len() - 1)]
}

pub fn before(step: Step) -> Option<Step> {
    let at = Step::ALL.iter().position(|other| *other == step)?;
    at.checked_sub(1).map(|at| Step::ALL[at])
}

fn many(count: usize, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

pub fn gigabytes(bytes: i64) -> String {
    let whole = (bytes as f64 / GB as f64 * 100.).round() / 100.;
    format!("{whole} GB")
}

fn value<'a>(facts: &'a Facts, key: &str) -> &'a str {
    facts.prefs.map_or("", |prefs| prefs.word(key))
}

fn sources(facts: &Facts) -> Note {
    let Some(setup) = facts.setup else { return Note::default() };
    let sites = usize::try_from(setup.indexers).unwrap_or_default();
    let (bad, own) = (setup.bad_indexers.len(), !setup.library_paths.is_empty());
    let warn = match (sites, own, bad) {
        (0, false, _) => Some("Nothing can play without one".into()),
        (_, _, 1..) => Some(format!("{} can't be used", many(bad, "site"))),
        _ => None,
    };
    let (value, about) = match (sites, own) {
        (0, true) => ("Your own files".into(), "No sites, so only these can play"),
        (0, false) => ("No sites yet".into(), ""),
        (_, true) => (many(sites, "site"), "Searched for every episode, after your own files"),
        (_, false) => (many(sites, "site"), "Searched for every episode"),
    };
    Note { done: sites > 0 || own, value, about: about.into(), warn }
}

fn account(facts: &Facts) -> Note {
    let accounts: &[Account] = facts.accounts.unwrap_or_default();
    let connected: Vec<&str> = accounts.iter().filter(|it| it.connected).map(|it| it.name.as_str()).collect();
    let shown = facts.profile.map(|profile| profile.shown.as_str()).filter(|shown| !shown.is_empty());
    let about = match (shown, connected.is_empty()) {
        (Some(shown), _) => format!("You appear as {shown}"),
        (None, false) => "Connected".into(),
        (None, true) => "No account connected".into(),
    };
    Note {
        done: !connected.is_empty(),
        value: if connected.is_empty() { "Yoru's own list".into() } else { connected.join(" and ") },
        about,
        warn: accounts.iter().any(|it| it.reconnect).then(|| "Needs you to sign in again".into()),
    }
}

fn watching(facts: &Facts, passed: bool) -> Note {
    Note {
        done: passed,
        value: chosen(&SOUND, value(facts, "audio.prefer")).title.into(),
        about: chosen(&PICTURE, value(facts, "quality.prefer")).title.into(),
        warn: None,
    }
}

fn storage(facts: &Facts, passed: bool) -> Note {
    let budget: i64 = value(facts, "cache.budget_bytes").parse().unwrap_or_default();
    let room = if budget > 0 { format!("Up to {}", gigabytes(budget)) } else { "No limit set".into() };
    let kept = chosen(&AFTER, value(facts, "cache.autodelete")).title;
    Note { done: passed, value: room, about: kept.into(), warn: None }
}

fn phone(facts: &Facts, passed: bool) -> Note {
    let alerts = match value(facts, "notify.enabled") {
        "false" => "No alerts for new episodes",
        _ => "Tells you about new episodes",
    };
    let data = match value(facts, "downloads.on_mobile_data") {
        "continue" => "Downloads use mobile data too",
        _ => "Downloads wait for Wi-Fi",
    };
    Note { done: passed, value: alerts.into(), about: data.into(), warn: None }
}

fn computer(facts: &Facts, passed: bool) -> Note {
    if on_phone() {
        return phone(facts, passed);
    }
    let here = facts.startup.is_some_and(|startup| startup.on);
    let start = if here { "Starts when you sign in" } else { "Starts when you open it" };
    let stays = value(facts, "window.on_close") == "tray";
    let close = if stays { "Keeps running when its window closes" } else { "Exits when its window closes" };
    Note { done: passed, value: start.into(), about: close.into(), warn: None }
}

pub fn note(step: Step, facts: &Facts, passed: &BTreeSet<String>) -> Note {
    let passed = passed.contains(step.word());
    match step {
        Step::Sources => sources(facts),
        Step::Account => account(facts),
        Step::Watching => watching(facts, passed),
        Step::Storage => storage(facts, passed),
        Step::Computer => computer(facts, passed),
        Step::Welcome | Step::Done => Note::default(),
    }
}

pub fn failed(setup: &Setup) -> Vec<&Component> {
    let failed = |part: &&Component| {
        !part.present && progress(setup, &part.name).is_some_and(|it| it.stage == InstallStage::Failed)
    };
    parts(setup).into_iter().filter(failed).collect()
}

pub fn failed_others(setup: &Setup) -> Vec<String> {
    let names = failed(setup).into_iter().map(|part| part.name.clone());
    names.filter(|name| name != PLAYER).collect()
}

pub fn lost_player(setup: &Setup) -> bool {
    setup.components.iter().any(|part| part.name == PLAYER && !part.present)
}

pub fn under_way(setup: &Setup) -> Option<(String, Option<f32>)> {
    let lost = lost_player(setup);
    let going: Vec<&Install> =
        setup.progress.iter().filter(|it| moving(it.stage) && (!lost || it.component == PLAYER)).collect();
    let sum = |part: fn(&Install) -> i64| going.iter().filter(|it| it.total > 0).map(|it| part(it)).sum::<i64>();
    let (here, all) = (sum(|it| it.bytes), sum(|it| it.total));
    let is = |stage: InstallStage| going.iter().any(|it| it.stage == stage);
    if is(InstallStage::Downloading) && all > 0 {
        return Some((format!("{} of {}", size(here), size(all)), Some(here as f32 / all as f32)));
    }
    let words = if is(InstallStage::Extracting) { "Unpacking…" } else { "Starting the download…" };
    going.first().map(|_| (words.into(), None))
}

pub fn player_trouble(setup: &Setup) -> Option<String> {
    let trouble = progress(setup, PLAYER).filter(|it| it.stage == InstallStage::Failed && lost_player(setup))?;
    let why = trouble.error.trim();
    Some(if why.is_empty() { "Yoru's player didn't download.".into() } else { why.to_string() })
}

pub fn walled(firewall: Option<&Firewall>) -> bool {
    firewall.is_some_and(|wall| wall.status.supported && !wall.reachable)
}

pub fn ending(facts: &Facts) -> Ending {
    let Some(setup) = facts.setup else { return Ending::Ready };
    let coming = |name: &str| progress(setup, name).is_some_and(|it| moving(it.stage));
    if setup.indexers == 0 && setup.library_paths.is_empty() {
        Ending::Missing
    } else if lost_player(setup) {
        if coming(PLAYER) { Ending::Player } else { Ending::NoPlayer }
    } else if setup.progress.iter().any(|it| moving(it.stage)) {
        Ending::Loading
    } else {
        Ending::Ready
    }
}

pub fn fetching(setup: &Setup, picks: &BTreeSet<String>) -> String {
    let running = setup.progress.iter().filter(|it| moving(it.stage)).count();
    let open = wanted(setup, picks);
    let weight = weight(setup, &open).map(|weight| format!(" ({weight})")).unwrap_or_default();
    match (open.len(), running) {
        (0, 0) if failed(setup).is_empty() && lost_player(setup) => {
            "Yoru's player is missing, so nothing can play yet.".into()
        }
        (0, 0) if failed(setup).is_empty() => "Yoru has the parts it needs.".into(),
        (0, 0) => "A part didn't download.".into(),
        (0, running) => format!("Yoru is downloading {}.", many(running, "part")),
        (open, _) => {
            format!("Yoru downloads {} for playing and sharing{weight} while you go on.", many(open, "part"))
        }
    }
}

pub fn budgets(now: &str) -> Vec<i64> {
    let mut all: Vec<i64> = BUDGETS.iter().map(|gb| gb * GB).collect();
    if let Some(now) = now.parse().ok().filter(|now| *now > 0 && !all.contains(now)) {
        all.push(now);
        all.sort_unstable();
    }
    all
}

pub fn starts_with_setup(setup: &Setup, host: bool) -> bool {
    host && setup.indexers == 0 && setup.library_paths.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str, present: bool, needs: &str) -> Component {
        Component { name: name.into(), present, needs: needs.into(), ..Component::default() }
    }

    fn fetched(name: &str, stage: InstallStage) -> Install {
        Install { component: name.into(), stage, ..Install::default() }
    }

    fn fresh() -> Setup {
        let components = vec![
            part("engine", true, ""),
            part("anime4k", false, "mpv"),
            part("mpv", false, ""),
            part("cloudflared", false, ""),
            part("ffmpeg", false, ""),
            part("newer", false, ""),
        ];
        Setup { components, ..Setup::default() }
    }

    fn names(all: &[&Component]) -> Vec<String> {
        all.iter().map(|part| part.name.clone()).collect()
    }

    #[test]
    fn the_first_picks_are_fetched_and_the_other_player_is_not() {
        let mut setup = fresh();
        assert_eq!(names(&parts(&setup)), ["ffmpeg", "cloudflared", "mpv", "anime4k", "newer"]);
        assert_eq!(wanted(&setup, &picks("")), ["ffmpeg", "cloudflared"]);
        let words = fetching(&setup, &picks(""));
        assert_eq!(words, "Yoru downloads 2 parts for playing and sharing while you go on.");
        let sized = |name: &str, size: &str| Component { size: size.into(), ..part(name, false, "") };
        let heavy = Setup { components: vec![sized("ffmpeg", "72 MB"), sized(PLAYER, "85 MB")], ..Setup::default() };
        assert!(fetching(&heavy, &picks("")).contains("2 parts for playing and sharing (about 157 MB) while"));
        setup.progress.push(fetched("ffmpeg", InstallStage::Downloading));
        assert_eq!(wanted(&setup, &picks("")), ["cloudflared"]);
        assert_eq!(fetching(&setup, &picks("-")), "Yoru is downloading 1 part.");
        setup.progress[0].stage = InstallStage::Failed;
        assert_eq!(wanted(&setup, &picks("")), ["ffmpeg", "cloudflared"]);
        assert_eq!(fetching(&setup, &picks("-")), "A part didn't download.");
        assert_eq!(failed_others(&setup), ["ffmpeg"]);
    }

    #[test]
    fn a_part_waits_for_the_one_it_needs() {
        let setup = fresh();
        assert!(wanted(&setup, &picks("anime4k")).is_empty());
        assert_eq!(wanted(&setup, &picks("anime4k,mpv")), ["mpv", "anime4k"]);
    }

    #[test]
    fn unticking_everything_is_remembered() {
        assert_eq!(packed(&picks("-")), "-");
        assert_eq!(picks(&packed(&picks(""))), picks(""));
    }

    #[test]
    fn nothing_can_play_without_a_site_or_own_files() {
        let mut setup = fresh();
        let told = |setup: &Setup| {
            let facts = Facts { setup: Some(setup), ..Facts::default() };
            (ending(&facts), note(Step::Sources, &facts, &BTreeSet::new()).warn.is_some())
        };
        assert_eq!(told(&setup), (Ending::Missing, true));
        assert!(starts_with_setup(&setup, true) && !starts_with_setup(&setup, false));
        setup.library_paths.push("D:\\Anime".into());
        assert_eq!(told(&setup), (Ending::Ready, false));
        assert!(!starts_with_setup(&setup, true));
        setup.library_paths.clear();
        setup.indexers = 2;
        setup.progress.push(fetched("ffmpeg", InstallStage::Extracting));
        assert_eq!(told(&setup), (Ending::Loading, false));
        setup.components.push(part(PLAYER, false, ""));
        assert_eq!(told(&setup), (Ending::NoPlayer, false));
        setup.progress.push(fetched(PLAYER, InstallStage::Downloading));
        assert_eq!(told(&setup), (Ending::Player, false));
        setup.components.last_mut().unwrap().present = true;
        assert_eq!(told(&setup), (Ending::Loading, false));
        setup.bad_indexers.push("one".into());
        assert!(told(&setup).1);
    }

    #[test]
    fn the_last_step_says_how_far_the_download_is() {
        let mut setup = fresh();
        assert_eq!(under_way(&setup), None);
        setup.components.push(part(PLAYER, false, ""));
        let coming =
            |name: &str, bytes: i64, total: i64| Install { bytes, total, ..fetched(name, InstallStage::Downloading) };
        setup.progress = vec![coming("ffmpeg", 10 << 20, 100 << 20), coming(PLAYER, 20 << 20, 80 << 20)];
        let (words, share) = under_way(&setup).unwrap();
        assert_eq!((words, share), (format!("{} of {}", size(20 << 20), size(80 << 20)), Some(0.25)));
        setup.components.last_mut().unwrap().present = true;
        setup.progress[1].stage = InstallStage::Done;
        assert_eq!(under_way(&setup).unwrap().1, Some(0.1));
        setup.progress[0].stage = InstallStage::Extracting;
        assert_eq!(under_way(&setup), Some(("Unpacking…".into(), None)));
        setup.progress[0].stage = InstallStage::Resolving;
        assert_eq!(under_way(&setup), Some(("Starting the download…".into(), None)));
    }

    #[test]
    fn a_player_that_did_not_download_says_why() {
        let mut setup = fresh();
        setup.components.push(part(PLAYER, false, ""));
        assert_eq!(fetching(&setup, &picks("-")), "Yoru's player is missing, so nothing can play yet.");
        assert_eq!(player_trouble(&setup), None);
        setup.progress.push(fetched(PLAYER, InstallStage::Failed));
        assert_eq!(player_trouble(&setup).as_deref(), Some("Yoru's player didn't download."));
        setup.progress[0].error = "GitHub is limiting downloads from this network. Try again later.".into();
        assert!(player_trouble(&setup).unwrap().starts_with("GitHub"));
        setup.components.last_mut().unwrap().present = true;
        assert_eq!(player_trouble(&setup), None);
    }

    #[test]
    fn steps_follow_each_other_and_stop_at_the_ends() {
        assert_eq!(after(Step::Welcome), Step::Sources);
        assert_eq!(after(Step::Done), Step::Done);
        assert_eq!(before(Step::Sources), Some(Step::Welcome));
        assert_eq!(before(Step::Welcome), None);
        assert_eq!((after(Step::Watching), before(Step::Computer)), (Step::Storage, Some(Step::Storage)));
    }

    #[test]
    fn every_step_says_what_was_chosen() {
        let passed = words_of("storage");
        for step in STEPS.into_iter().skip(1) {
            let told = note(step, &Facts::default(), &passed);
            assert!(!told.value.is_empty() && !told.about.is_empty(), "{step:?}");
            assert_eq!(told.done, step == Step::Storage);
        }
    }

    #[test]
    fn a_size_of_ones_own_stays_among_the_choices() {
        assert_eq!(budgets("").len(), 5);
        let all = budgets(&(15 * GB).to_string());
        assert_eq!(all[2], 15 * GB);
        assert_eq!(gigabytes(all[2]), "15 GB");
        assert_eq!(gigabytes(GB / 2), "0.5 GB");
    }
}
