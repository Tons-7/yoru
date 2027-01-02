use std::rc::Rc;

use gpui::{App, SharedString};

use super::board::{Body, HEAD_ROW, Line, ROW, SMALL_ROW, plain_reason};
use crate::actions::{self, Action, Download, Loaded, Thing};
use crate::parts::{NARROW, on_phone};
use crate::rules::activity::{capital, episode_count, size};
use crate::rules::downloads::{
    Card, Entry, Item, Nested, Scene, entry_card, episodes_in, hold_card, offer_card, run_card, show_card, size_in,
};
use crate::rules::later::episodes_words;
use crate::server::downloads::{Cache, QueueState};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub title: (f32, f32),
    pub under: (f32, f32),
    pub picture: (f32, f32),
    pub nested: (f32, f32),
    pub offer: (f32, f32),
    pub cover: (f32, f32),
    row: f32,
    small_row: f32,
    head_row: f32,
}

const SNUG: Fit = Fit {
    title: (15., 20.),
    under: (13., 18.),
    picture: (124., 70.),
    nested: (88., 50.),
    offer: (48., 68.),
    cover: (40., 56.),
    row: ROW,
    small_row: SMALL_ROW,
    head_row: HEAD_ROW,
};

const LARGE: Fit = Fit {
    title: (17., 24.),
    under: (14., 20.),
    picture: (192., 108.),
    nested: (144., 81.),
    offer: (72., 108.),
    cover: (56., 80.),
    row: 128.,
    small_row: 97.,
    head_row: 96.,
};

const TIGHT: Fit = Fit { picture: (96., 54.), nested: (80., 45.), ..SNUG };

impl Fit {
    pub fn of(wide: f32) -> Self {
        match wide {
            _ if wide >= ROOMY => LARGE,
            _ if wide >= PHONE => SNUG,
            _ => TIGHT,
        }
    }
}

pub const BAR: f32 = 14.;
pub const PAD: f32 = 16.;
pub const TAP: f32 = 44.;
pub const LONGEST: usize = 4;
const ROOMY: f32 = 800.;
const PHONE: f32 = 480.;
const VIDEOS: [&str; 6] = [".mkv", ".mp4", ".avi", ".webm", ".m4v", ".mov"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Accent,
    Wait,
    Bad,
    Muted,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub ink: Ink,
    pub text: SharedString,
}

#[derive(Clone, Debug, Default)]
pub struct Face {
    pub card: Rc<Card>,
    pub notes: Rc<[Note]>,
}

fn silence(entry: &Entry) -> &'static str {
    let (silent, chosen) = match &entry.item {
        Item::Wish(wish, _) => (wish.state == QueueState::Active && !wish.found.is_empty(), !wish.release.is_empty()),
        Item::Download(row, wish) => {
            let still = row.mbps == 0. && row.peers == 0 && row.warning.is_empty() && row.after.is_empty();
            let going = !row.finished() && !row.paused && !row.checking && !row.waiting;
            let wish = wish.as_ref().or(row.wish.as_ref());
            if wish.is_none() {
                return "";
            }
            (still && going, wish.is_some_and(|wish| !wish.release.is_empty()))
        }
    };
    match (silent, chosen) {
        (false, _) => "",
        (true, true) => "Nobody has sent anything yet. After 10 quiet minutes Yoru tries again.",
        (true, false) => {
            "Nobody has sent anything yet. \
             After 10 quiet minutes Yoru tries again, with another release if it finds one."
        }
    }
}

fn card_of(line: &Line, scene: &Scene, room: Option<&Cache>) -> Card {
    match &line.body {
        Body::Entry(entry) => {
            let nested = Nested { in_show: line.nested(), all_kept: line.all_kept };
            entry_card(entry, nested, scene)
        }
        Body::Run(run, _) => run_card(run),
        Body::Show(show, _) => show_card(show, scene),
        Body::Hold(hold) => hold_card(hold, scene),
        Body::Offer(offer) => offer_card(offer, room, scene.host),
        Body::Pack(pack) => Card {
            name: pack.title.clone(),
            title: pack.title.clone(),
            details: format!(
                "One pack · {} to go · {} of {}",
                episode_count(episodes_in(&pack.rows)),
                size(size_in(&pack.rows)),
                size(pack.rows.iter().map(|row| row.total_bytes).sum())
            ),
            menu_title: pack.title.clone(),
            ..Card::default()
        },
        Body::Later(later) => Card {
            name: later.title.clone(),
            title: later.title.clone(),
            episode: episodes_words(&later.episodes, later.film),
            status: capital(&actions::clock().planned(later.start_at))
                .replace(" AM", "\u{a0}AM")
                .replace(" PM", "\u{a0}PM"),
            menu_title: later.title.clone(),
            ..Card::default()
        },
        Body::Done(one) => Card {
            name: one.name.clone(),
            title: one.name.clone(),
            details: format!("Finished · {}", size(one.bytes)),
            ..Card::default()
        },
        Body::Group(_) | Body::Tools | Body::More(..) | Body::End => Card::default(),
    }
}

pub fn retry_words(retry: &str) -> String {
    match retry.split_once(" · ") {
        Some((when, why)) => format!("{} {}.", plain_reason(why), capital(when)),
        None if retry.is_empty() => String::new(),
        None => format!("{}.", capital(retry)),
    }
}

fn bare(words: &str) -> String {
    let small = words.trim().to_lowercase();
    let stem = VIDEOS.iter().find_map(|end| small.strip_suffix(*end)).unwrap_or(&small);
    stem.chars().filter(|letter| letter.is_alphanumeric()).collect()
}

fn repeats_the_show(line: &Line, card: &Card) -> bool {
    let file = bare(&card.file);
    matches!(line.item(), Some(Item::Download(..))) && !file.is_empty() && file == bare(&card.title)
}

fn replaces(kept: &str) -> String {
    let kept = if kept.is_empty() || on_phone() { "what you kept" } else { kept };
    format!("Replaces {kept} once it is complete")
}

fn room_needed(note: &str) -> &str {
    note.find("This needs ").map_or("", |at| &note[at..])
}

pub fn face(line: &Line, scene: &Scene, room: Option<&Cache>) -> Face {
    let mut card = card_of(line, scene, room);
    let whole = if matches!(line.body, Body::Offer(_)) { std::mem::take(&mut card.details) } else { String::new() };
    let mut notes = Vec::new();
    let mut add = |ink: Ink, text: String| {
        if !text.is_empty() {
            notes.push(Note { ink, text: text.into() });
        }
    };
    add(Ink::Accent, card.changing.clone());
    add(Ink::Muted, whole);
    add(Ink::Wait, retry_words(&card.retry));
    let failed = match &line.body {
        Body::Entry(entry) => matches!(entry.item, Item::Wish(..)),
        body => matches!(body, Body::Run(..)),
    };
    if !line.told {
        let named = match &line.body {
            Body::Entry(Entry { item: Item::Wish(wish, ..), .. }) => format!(" for episode {}", wish.episode),
            _ => String::new(),
        };
        let error = if named.is_empty() { card.error.clone() } else { card.error.replacen(&named, "", 1) };
        add(Ink::Bad, if failed { plain_reason(&error) } else { error });
    }
    if let Body::Entry(entry) = &line.body {
        add(Ink::Muted, silence(entry).into());
    }
    if let Body::Offer(offer) = &line.body {
        add(Ink::Muted, replaces(&offer.kept));
        add(Ink::Wait, card.buttons.first().map(|choice| room_needed(&choice.note).to_string()).unwrap_or_default());
    } else if !(repeats_the_show(line, &card) || line.nested() && card.episode.is_empty()) {
        add(Ink::Muted, card.file.clone());
    }
    Face { card: Rc::new(card), notes: notes.into() }
}

fn text_tall(line: &Line, card: &Card, notes: usize, fit: Fit) -> f32 {
    let one = |on: bool, tall: f32| if on { tall } else { 0. };
    let under = fit.under.1;
    let heads = fit.title.1 + one(!line.nested() && !card.episode.is_empty(), under);
    let status = one(!card.status.is_empty(), under);
    let details = one(!card.details.is_empty() || !card.seen.is_empty(), under);
    heads + one(card.percent.is_some(), BAR) + status + details + notes as f32 * under
}

pub fn tall(line: &Line, card: &Card, notes: usize, fit: Fit) -> f32 {
    let least = match &line.body {
        Body::Entry(_) if line.nested() => fit.small_row,
        Body::Run(..) | Body::Show(..) | Body::Pack(_) | Body::Later(_) => fit.head_row,
        _ => fit.row,
    };
    (text_tall(line, card, notes, fit) + PAD).max(least)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Do(Action),
    Menu,
    Fold,
    More,
    Play,
    Dismiss,
    FreeSpace,
    StartPlan,
    ChangePlan,
    DropPlan,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tap {
    pub id: &'static str,
    pub icon: &'static str,
    pub words: SharedString,
    pub name: SharedString,
    pub hint: SharedString,
    pub press: Press,
    pub width: f32,
    pub on: bool,
    pub off: bool,
}

const SHOWN: [Action; 8] = [
    Action::TryAgain,
    Action::TakeBest,
    Action::Replace,
    Action::Release,
    Action::Now,
    Action::Pause,
    Action::Keep,
    Action::Remove,
];

pub fn thing(line: &Line, card: &Card) -> Option<Thing> {
    let what = match &line.body {
        Body::Entry(entry) => return Some(Download::entry(entry, card.clone()).into()),
        Body::Pack(pack) => return Some(Thing::Downloads(pack.rows.clone())),
        Body::Run(run, _) => Loaded::Run(run.clone()),
        Body::Show(show, _) => Loaded::Show(show.clone()),
        Body::Hold(hold) => Loaded::Hold(hold.clone()),
        Body::Offer(offer) => Loaded::Offer(offer.clone()),
        _ => return None,
    };
    Some(Download::new(what, card.clone()).into())
}

fn worded(action: Action, failed: bool, wide: f32) -> Option<f32> {
    match action {
        _ if wide < NARROW => None,
        Action::TryAgain => Some(116.),
        Action::TakeBest => Some(148.),
        Action::Replace => Some(112.),
        Action::Release if failed && wide >= ROOMY => Some(154.),
        _ => None,
    }
}

fn plain(id: &'static str, icon: &'static str, words: &'static str, press: Press, name: String) -> Tap {
    let hint = SharedString::default();
    Tap { id, icon, words: words.into(), name: name.into(), hint, press, width: TAP, on: false, off: false }
}

fn hint_of(card: &Card, words: &str) -> SharedString {
    let own = card.buttons.iter().find(|choice| choice.label == words && choice.hint != words);
    own.map(|choice| choice.hint.clone()).unwrap_or_default().into()
}

pub fn taps(line: &Line, card: &Card, wide: f32, cx: &App) -> Vec<Tap> {
    let name = &card.name;
    if !line.gone.is_empty() {
        return Vec::new();
    }
    if let Body::Done(one) = &line.body {
        let play = (one.anime_id != 0 && one.ep_key.parse::<i64>().is_ok_and(|at| at > 0)).then(|| {
            let (words, width) = if wide < NARROW { ("", TAP) } else { ("Play", 88.) };
            Tap { width, ..plain("play-done", "play", words, Press::Play, format!("Play {name}")) }
        });
        let hide = plain("dismiss", "x", "", Press::Dismiss, format!("Hide {name} from this list"));
        return play.into_iter().chain([hide]).collect();
    }
    if matches!(line.body, Body::Later(_)) {
        let more = plain("more", "ellipsis", "", Press::Menu, format!("More for {name}"));
        let change =
            plain("change-plan", "calendar-clock", "", Press::ChangePlan, format!("Change day and time: {name}"));
        if wide < NARROW {
            return vec![change, more];
        }
        let start = plain("start-plan", "download", "Start now", Press::StartPlan, format!("Start now: {name}"));
        let drop = plain("drop-plan", "x", "", Press::DropPlan, format!("Don't download: {name}"));
        return vec![Tap { width: 120., ..start }, change, drop, more];
    }
    let Some(thing) = thing(line, card) else { return Vec::new() };
    let failed = matches!(line.item(), Some(Item::Wish(wish, _)) if wish.state == QueueState::Failed);
    let going = matches!(line.item(), Some(Item::Download(row, _)) if !row.finished());
    let slim = wide < NARROW;
    let mut taps = Vec::new();
    if card.disk_full {
        let words = if slim { "" } else { "Free space" };
        let free = plain("free-space", "hard-drive", words, Press::FreeSpace, "Free space".into());
        taps.push(Tap { width: if slim { TAP } else { 130. }, ..free });
    }
    for action in SHOWN {
        let hidden = match action {
            Action::Release => !failed,
            Action::Now => wide < PHONE,
            Action::Keep => wide < PHONE || (going && wide < ROOMY),
            Action::Remove => wide < PHONE && !line.finished().is_empty(),
            _ => false,
        };
        let Some(offer) = actions::offer(action, &thing, cx).filter(|_| !hidden) else { continue };
        let row = actions::line_of(action);
        let width = worded(action, failed, wide);
        let icon = match (action, offer.words.as_str()) {
            (Action::Pause, "Resume") => "play",
            (Action::Keep, words) if words.starts_with("Stop") => "pin-fill",
            _ => row.icon,
        };
        taps.push(Tap {
            id: row.id,
            icon,
            words: width.map(|_| offer.words.clone().into()).unwrap_or_default(),
            name: format!("{}: {name}", offer.words).into(),
            hint: hint_of(card, &offer.words),
            press: Press::Do(action),
            width: width.unwrap_or(TAP),
            on: icon == "pin-fill",
            off: !offer.works(),
        });
    }
    if slim {
        taps.truncate(1);
    }
    taps.push(plain("more", "ellipsis", "", Press::Menu, format!("More for {name}")));
    let fold = |open: bool| {
        let words = if open { format!("Close {name}") } else { format!("Open {name}") };
        plain("fold", if open { "chevron-up" } else { "chevron-down" }, "", Press::Fold, words)
    };
    match &line.body {
        Body::Run(_, folded) => taps.push(fold(!folded)),
        Body::Show(_, open) => taps.push(fold(*open)),
        _ => {}
    }
    taps
}

pub fn seen_and_details(card: &Card) -> SharedString {
    let parts = [card.seen.as_str(), card.details.as_str()];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ").into()
}

pub fn wrapping(line: &Line, card: &Card, fit: Fit) -> [Option<SharedString>; 2] {
    let tight = fit == TIGHT && line.gone.is_empty();
    let status = tight && matches!(line.body, Body::Later(_)) && !card.status.is_empty();
    let details = tight && card.percent.is_none() && !(card.details.is_empty() && card.seen.is_empty());
    [status.then(|| card.status.clone().into()), details.then(|| seen_and_details(card))]
}

pub fn taps_wide(taps: &[Tap]) -> f32 {
    taps.iter().map(|tap| tap.width).sum()
}

#[cfg(test)]
mod tests {
    use super::super::board::Shape;
    use super::*;
    use crate::rules::activity::{Clock, SpeedUnit};
    use crate::rules::downloads::{Act, Choice, Row};
    use crate::server::downloads::{Download as File, Queued};

    fn wish(state: QueueState, found: &str, release: &str) -> Entry {
        let wish = Queued { state, found: found.into(), release: release.into(), ..Queued::default() };
        Entry { item: Item::Wish(wish, None), position: Some(3) }
    }

    #[test]
    fn one_that_tries_again_later_is_not_next_up() {
        let item = |key: &str, retry_at: i64| {
            let state = QueueState::Pending;
            Item::Wish(Queued { anime_id: 4, ep_key: key.into(), state, retry_at, ..Queued::default() }, None)
        };
        let waiting = [item("1", 5_000), item("2", 0)];
        let scene = Scene {
            clock: Clock { now: 1_000, twelve_hours: false, offset: &|_| 0 },
            unit: SpeedUnit::Bits,
            host: true,
            saved: None,
            kept_too: false,
            stopped: false,
            searching: false,
            queue: &[],
            line: &waiting,
            facts: None,
            facts_old: false,
            revealed: &|_, _| false,
        };
        let status = |at: usize| {
            let entry = Entry { item: waiting[at].clone(), position: Some(at + 1) };
            card_of(&Line::entry("a", entry), &scene, None).status
        };
        assert_eq!([status(0), status(1)], ["", "Next up"]);
    }

    #[test]
    fn a_button_tells_what_it_does_when_that_is_more_than_its_name() {
        let choice = |label: &str, hint: &str| Choice {
            act: Act::TryAgain,
            label: label.into(),
            hint: hint.into(),
            disabled: false,
            divider: false,
            asks: String::new(),
            note: String::new(),
        };
        let buttons = vec![choice("Pause", "Works again later"), choice("Try again", "Try again")];
        let card = Card { buttons, ..Card::default() };
        let hints = ["Pause", "Try again", "Keep"].map(|words| hint_of(&card, words).to_string());
        assert_eq!(hints, ["Works again later", "", ""]);
    }

    #[test]
    fn a_better_copy_says_what_it_replaces_and_the_room_it_needs() {
        use crate::server::downloads::Better;
        assert_eq!(replaces("[A] Show - 03.mkv"), "Replaces [A] Show - 03.mkv once it is complete");
        assert_eq!(replaces(""), "Replaces what you kept once it is complete");
        let offer = Better { episodes: vec!["3".into()], size: 5 << 30, kept_size: 1 << 30, ..Better::default() };
        let room = |free: i64| Cache { free_bytes: Some(free), ..Cache::default() };
        let note = |free: i64| offer_card(&offer, Some(&room(free)), true).buttons[0].note.clone();
        assert_eq!(room_needed(&note(100 << 30)), "");
        assert!(room_needed(&note(1 << 30)).starts_with("This needs about "));
    }

    #[test]
    fn a_retry_says_why_first_and_when_after() {
        assert_eq!(
            retry_words("tries again at 01:11 · nobody is sharing it right now: try again later"),
            "Nobody is sharing it right now. Try again later. Tries again at 01:11."
        );
        assert_eq!(retry_words("tries again at 01:11"), "Tries again at 01:11.");
        assert_eq!(retry_words(""), "");
    }

    #[test]
    fn a_silent_release_says_what_happens_next() {
        assert!(silence(&wish(QueueState::Active, "Release", "")).contains("another release"));
        assert!(!silence(&wish(QueueState::Active, "Release", "Chosen")).contains("another release"));
        assert_eq!(silence(&wish(QueueState::Active, "", "")), "");
        assert_eq!(silence(&wish(QueueState::Pending, "Release", "")), "");
        let row = |mbps: f64| Row { download: File { mbps, percent: 10., ..File::default() }, ..Row::default() };
        let entry = |mbps: f64, asked: bool| Entry {
            item: Item::Download(row(mbps), asked.then(Queued::default)),
            position: None,
        };
        assert!(!silence(&entry(0., true)).is_empty());
        assert_eq!(silence(&entry(3., true)), "");
        assert_eq!(silence(&entry(0., false)), "");
    }

    #[test]
    fn a_file_named_like_its_show_is_not_told_again() {
        let row = Row { download: File { percent: 100., ..File::default() }, ..Row::default() };
        let entry = Entry { item: Item::Download(row, None), position: None };
        let line = Line { shape: Shape::Middle, ..Line::entry("a", entry) };
        let card = |file: &str| Card {
            title: "Frieren: Beyond Journey's End".into(),
            episode: "Episode 1".into(),
            details: "1.2 GB".into(),
            file: file.into(),
            ..Card::default()
        };
        assert!(repeats_the_show(&line, &card("Frieren - Beyond Journeys End.mkv")));
        assert!(!repeats_the_show(&line, &card("Frieren Beyond Journeys End 1080p.mkv")));
        assert!(!repeats_the_show(&line, &card("")));
        let waits = Line::entry("b", wish(QueueState::Pending, "", ""));
        assert!(!repeats_the_show(&waits, &card("Frieren: Beyond Journey's End")));
        assert_eq!(tall(&line, &card(""), 0, SNUG), SMALL_ROW);
        assert_eq!(tall(&line, &card(""), 1, SNUG), 72.);
    }

    #[test]
    fn rows_grow_with_their_words_and_never_shrink_below_their_size() {
        let line = Line::entry("a", wish(QueueState::Pending, "", ""));
        let bare = Card { episode: "Episode 1".into(), ..Card::default() };
        assert_eq!(tall(&line, &bare, 0, SNUG), ROW);
        let full = Card { percent: Some(3.), status: "a".into(), details: "b".into(), ..bare };
        assert_eq!(tall(&line, &full, 0, SNUG), 104.);
        assert_eq!(tall(&line, &full, 2, SNUG), 140.);
        assert_eq!(tall(&line, &full, 2, LARGE), 154.);
    }

    #[test]
    fn a_picture_always_fits_in_its_row() {
        for fit in [TIGHT, SNUG, LARGE] {
            for (picture, row) in
                [(fit.picture, fit.row), (fit.offer, fit.row), (fit.nested, fit.small_row), (fit.cover, fit.head_row)]
            {
                assert!(picture.1 + PAD <= row, "{picture:?} in {row}");
            }
        }
        assert_eq!((Fit::of(ROOMY - 1.), Fit::of(ROOMY)), (SNUG, LARGE));
        assert_eq!((Fit::of(PHONE - 1.), Fit::of(PHONE)), (TIGHT, SNUG));
    }
}
