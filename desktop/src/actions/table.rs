use gpui::{App, Keystroke};

use super::things::{Download, Episode, In, Loaded, Show, Thing, clock};
use crate::parts::on_phone;
use crate::rules::downloads::{Act as Pc, Choice as PcChoice, Growth, Row, episode_rows};
use crate::rules::episodes::Act as Listed;
use crate::rules::home::Act as Out;
use crate::rules::keys::as_labelled_here;
use crate::rules::library::{is_film, play_label, progress};
use crate::server::shows::ListStatus;
use crate::state::fetching::{DownloadsNow, UpNext};
use crate::state::store;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Play,
    FromStart,
    Open,
    OpenAside,
    Info,
    Watched,
    UpNext,
    Rest,
    Download,
    Later,
    Release,
    Status,
    Score,
    Favourite,
    Alert,
    Pause,
    Now,
    ToTop,
    Up,
    Down,
    ToBottom,
    Keep,
    ShowInFolder,
    Secret,
    Discuss,
    CopyLink,
    Select,
    TryAgain,
    TakeBest,
    Replace,
    DontOffer,
    NotInterested,
    Remove,
    RemoveShow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub action: Action,
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub key: &'static str,
}

const fn line(action: Action, id: &'static str, name: &'static str, icon: &'static str, key: &'static str) -> Line {
    Line { action, id, name, icon, key }
}

pub const TABLE: [Line; 34] = [
    line(Action::Play, "play", "Play", "play", "P"),
    line(Action::FromStart, "from-start", "From the start", "rotate-ccw", ""),
    line(Action::Open, "open", "Go to show", "arrow-right", ""),
    line(Action::OpenAside, "open-aside", "Open in new tab", "external-link", "Ctrl+Enter"),
    line(Action::Info, "info", "Info", "info", "I"),
    line(Action::Watched, "watched", "Mark watched", "check", "W"),
    line(Action::UpNext, "up-next", "Add to Up next", "list-plus", "U"),
    line(Action::Rest, "rest", "Add the rest to Up next", "list-video", ""),
    line(Action::Download, "download", "Download", "download", "Shift+D"),
    line(Action::Later, "download-later", "Download later", "calendar-clock", ""),
    line(Action::Release, "release", "Choose release", "package", ""),
    line(Action::Status, "status", "List", "bookmark", "L"),
    line(Action::Score, "score", "Score", "star", "R"),
    line(Action::Favourite, "favourite", "Favourite", "heart", "F"),
    line(Action::Alert, "alert", "Alert me", "bell", "A"),
    line(Action::Pause, "pause", "Pause", "pause", ""),
    line(Action::Now, "now", "Download now", "zap", ""),
    line(Action::ToTop, "to-top", "Move to top", "arrow-up-to-line", "Alt+Home"),
    line(Action::Up, "up", "Move up", "arrow-up", "Alt+Up"),
    line(Action::Down, "down", "Move down", "arrow-down", "Alt+Down"),
    line(Action::ToBottom, "to-bottom", "Move to bottom", "arrow-down-to-line", "Alt+End"),
    line(Action::Keep, "keep", "Keep", "pin", "K"),
    line(Action::ShowInFolder, "folder", "Show in folder", "folder-open", ""),
    line(Action::Secret, "secret", "Show title and picture", "eye", ""),
    line(Action::Discuss, "discuss", "Discuss on MyAnimeList", "message-circle", ""),
    line(Action::CopyLink, "copy-link", "Copy link", "link", "Ctrl+C"),
    line(Action::Select, "select", "Select", "square-check", "Space"),
    line(Action::TryAgain, "try-again", "Try again", "refresh-cw", ""),
    line(Action::TakeBest, "take-best", "Download now", "zap", ""),
    line(Action::Replace, "replace", "Replace", "arrow-left-right", ""),
    line(Action::DontOffer, "dont-offer", "Don't offer again", "ban", ""),
    line(Action::NotInterested, "not-interested", "Not interested", "thumbs-down", ""),
    line(Action::Remove, "remove", "Remove", "trash", "Delete"),
    line(Action::RemoveShow, "remove-show", "Remove the whole show", "trash", ""),
];

pub const LATER: &str = "Download later…";

pub fn line_of(action: Action) -> &'static Line {
    TABLE.iter().find(|line| line.action == action).unwrap_or(&TABLE[0])
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    pub words: String,
    pub note: String,
    pub ticked: Option<bool>,
    pub off: Option<String>,
}

fn say(words: impl Into<String>) -> Option<Offer> {
    Some(Offer { words: words.into(), ..Offer::default() })
}

impl Offer {
    fn note(self, note: impl Into<String>) -> Self {
        Self { note: note.into(), ..self }
    }

    fn off(self, why: impl Into<String>) -> Self {
        Self { off: Some(why.into()), ..self }
    }

    pub fn works(&self) -> bool {
        self.off.is_none()
    }
}

const SHOW: &[&[Action]] = &[
    &[Action::Play, Action::FromStart, Action::Open, Action::OpenAside, Action::Info],
    &[
        Action::Watched,
        Action::UpNext,
        Action::Download,
        Action::Later,
        Action::Status,
        Action::Score,
        Action::Favourite,
        Action::Alert,
        Action::CopyLink,
        Action::Select,
    ],
    &[Action::NotInterested, Action::Remove],
];

const EPISODE: &[&[Action]] = &[
    &[Action::Play, Action::FromStart, Action::Info],
    &[Action::Watched, Action::UpNext, Action::Download, Action::Later, Action::Keep, Action::Release],
    &[Action::ShowInFolder, Action::Secret, Action::Discuss, Action::CopyLink, Action::Select, Action::Remove],
];

const WIDE: &[&[Action]] = &[
    &[Action::Play, Action::FromStart, Action::Open, Action::OpenAside],
    &[
        Action::Watched,
        Action::UpNext,
        Action::Rest,
        Action::ToTop,
        Action::Download,
        Action::Later,
        Action::Release,
        Action::Info,
        Action::CopyLink,
    ],
    &[Action::Remove],
];

const SEEN: &[&[Action]] = &[
    &[Action::Play, Action::FromStart, Action::Open, Action::OpenAside, Action::Info],
    &[Action::Watched, Action::CopyLink],
    &[Action::Remove, Action::RemoveShow],
];

const LOADED: &[&[Action]] = &[
    &[Action::Play, Action::Open, Action::OpenAside],
    &[
        Action::TryAgain,
        Action::TakeBest,
        Action::Pause,
        Action::Now,
        Action::ToTop,
        Action::Up,
        Action::Down,
        Action::ToBottom,
        Action::Keep,
        Action::Release,
        Action::Replace,
    ],
    &[Action::ShowInFolder, Action::Secret, Action::Select],
    &[Action::DontOffer, Action::Remove],
];

const SHOWS: &[&[Action]] = &[&[Action::Status, Action::UpNext, Action::Favourite], &[Action::Remove]];

const EPISODES: &[&[Action]] = &[&[Action::Download, Action::Later, Action::UpNext, Action::Watched, Action::Play]];

const LOADS: &[&[Action]] = &[&[Action::Keep, Action::Pause], &[Action::Remove]];

pub fn order(thing: &Thing) -> &'static [&'static [Action]] {
    match thing {
        Thing::Show(_) => SHOW,
        Thing::Episode(it) if it.place == In::List => EPISODE,
        Thing::Episode(it) if it.place == In::History => SEEN,
        Thing::Episode(_) => WIDE,
        Thing::Download(_) => LOADED,
        Thing::Shows(_) => SHOWS,
        Thing::Episodes(_) => EPISODES,
        Thing::Downloads(_) => LOADS,
    }
}

pub fn offer(action: Action, thing: &Thing, cx: &App) -> Option<Offer> {
    if on_phone() && matches!(action, Action::OpenAside | Action::ShowInFolder) {
        return None;
    }
    match thing {
        Thing::Show(show) => of_show(action, &show.now(cx), cx),
        Thing::Episode(it) if it.place == In::List => of_listed(action, it, cx),
        Thing::Episode(it) => of_wide(action, it, cx),
        Thing::Download(it) => of_download(action, it),
        Thing::Shows(shows) => super::many::of_shows(action, shows),
        Thing::Episodes(some) => super::many::of_episodes(action, some),
        Thing::Downloads(rows) => super::many::of_downloads(action, rows),
    }
}

pub fn lined_up(id: i64, episode: i64, cx: &App) -> bool {
    store::known(&UpNext, cx).is_some_and(|all| all.iter().any(|it| it.anime_id == id && it.episode == episode))
}

pub fn next_out(show: &Show) -> Option<i64> {
    let told = progress(&show.shelved(), &clock());
    told.next.or_else(|| show.play(&clock()).map(|(episode, _)| episode)).filter(|_| told.waiting.is_none())
}

pub fn seen_film(show: &Show) -> bool {
    show.film() && show.progress > 0 && next_out(show).is_none()
}

fn of_show(action: Action, show: &Show, cx: &App) -> Option<Offer> {
    let film = show.film();
    let next = next_out(show);
    let play = show.play(&clock()).filter(|(episode, _)| next == Some(*episode));
    let started = play.is_some_and(|(_, started)| started);
    match action {
        Action::Play => play.and_then(|(episode, started)| say(play_label(episode, started, film))),
        Action::FromStart if film && started => say("From the start"),
        Action::Open => say("Open"),
        Action::OpenAside => say("Open in new tab"),
        Action::Info => say("Info"),
        Action::Watched if seen_film(show) => say("Mark not watched"),
        Action::Watched if film => next.and_then(|_| say("Mark watched")),
        Action::Watched => next.and_then(|episode| say(format!("Mark episode {episode} watched"))),
        Action::UpNext => {
            let episode = next?;
            let listed = lined_up(show.id, episode, cx);
            let note = if film { String::new() } else { format!("Episode {episode}") };
            Some(say(if listed { "Remove from Up next" } else { "Add to Up next" })?.note(note))
        }
        Action::Download => next.and_then(|_| say("Download")),
        Action::Later if film => next.and_then(|_| say(LATER)),
        Action::Status => say(if show.status.is_some() { "List" } else { "Add to list" }),
        Action::Score => say("Score"),
        Action::Favourite => Some(Offer { ticked: Some(show.favourite == Some(true)), ..say("Favourite")? }),
        Action::Alert => {
            let on = show.alert == Some(true);
            let over = matches!(show.airing.as_deref(), Some("FINISHED" | "CANCELLED"));
            (on || !over).then_some(Offer { ticked: Some(on), ..say("Alert me")? })
        }
        Action::CopyLink => say("Copy link"),
        Action::NotInterested if show.suggested && show.status.is_none() => say("Not interested"),
        Action::Remove if show.status.is_some() => say("Remove from list"),
        _ => None,
    }
}

pub fn rows_of(it: &Episode, cx: &App) -> Vec<Row> {
    let Some(now) = store::known(&DownloadsNow, cx) else { return Vec::new() };
    let ours = |row: &Row| row.anime_id == it.show.id && row.episodes.contains(&it.key);
    let rows = episode_rows(&now.downloads.items, &mut Growth::default(), clock().now_millis);
    rows.into_iter().filter(ours).collect()
}

fn of_listed(action: Action, it: &Episode, cx: &App) -> Option<Offer> {
    let choice = |fits: &dyn Fn(&Listed) -> bool| {
        let choice = it.choices.iter().find(|choice| fits(&choice.act))?;
        let offer = say(choice.label.clone())?;
        Some(if choice.enabled { offer.note(choice.note.clone()) } else { offer.off(choice.note.clone()) })
    };
    let row = || rows_of(it, cx).into_iter().find(Row::finished).filter(|_| it.here);
    match action {
        Action::Play => choice(&|act| *act == Listed::Play),
        Action::FromStart if it.started && it.out => say("From the start"),
        Action::Info => say("Info"),
        Action::Watched => choice(&|act| *act == Listed::Mark),
        Action::UpNext => choice(&|act| matches!(act, Listed::LineUp(_))),
        Action::Download => choice(&|act| *act == Listed::Download),
        Action::Later => choice(&|act| *act == Listed::Download).filter(Offer::works).and_then(|_| say(LATER)),
        Action::Release if it.out => say("Choose release"),
        Action::Secret => choice(&|act| matches!(act, Listed::Reveal(_))).filter(|_| it.reveal.is_some()),
        Action::Discuss => choice(&|act| matches!(act, Listed::Discuss(_))),
        Action::CopyLink => say("Copy link"),
        Action::Select if it.select.is_some() => choice(&|act| *act == Listed::Select),
        Action::Keep => row().and_then(|row| say(if row.kept { "Stop keeping" } else { "Keep" })),
        Action::ShowInFolder => row().and_then(|_| say("Show in folder")),
        Action::Remove => {
            row().filter(|row| !row.pinned).and_then(|_| say(format!("Remove from {}", crate::here::the_pc())))
        }
        _ => None,
    }
}

fn of_released(action: Action, it: &Episode) -> Option<Offer> {
    let choice = |fits: &dyn Fn(&Out) -> bool| {
        let choice = it.released.iter().find(|choice| fits(&choice.act))?;
        Some(say(choice.label.clone())?.note(choice.note.clone().unwrap_or_default()))
    };
    let rest = |act: &Out| matches!(act, Out::AddToUpNext(_));
    let drop = |act: &Out| matches!(act, Out::RemoveFromUpNext(_));
    match action {
        Action::Play => choice(&|act| matches!(act, Out::Play(_))),
        Action::UpNext => choice(&drop).or_else(|| choice(&rest)),
        Action::Rest => choice(&drop).and_then(|_| choice(&rest)),
        Action::Watched => choice(&|act| matches!(act, Out::MarkWatched(_) | Out::MarkNotWatched(_))),
        _ => None,
    }
}

fn of_wide(action: Action, it: &Episode, cx: &App) -> Option<Offer> {
    if !it.released.is_empty() && matches!(action, Action::Play | Action::UpNext | Action::Rest | Action::Watched) {
        return of_released(action, it);
    }
    let film = is_film(it.show.format.as_deref(), it.show.episodes);
    let queue = it.place == In::Queue;
    match action {
        Action::Play if it.out => say(play_label(it.number, it.started, film)),
        Action::FromStart if it.started && it.out => say("From the start"),
        Action::Open => say("Go to show"),
        Action::OpenAside => say("Open in new tab"),
        Action::Info => say("Info"),
        Action::Watched if it.out && it.watched => say("Mark not watched"),
        Action::Watched if it.out => say("Mark watched"),
        Action::UpNext if queue || it.place == In::History => None,
        Action::UpNext if it.out => {
            let listed = lined_up(it.show.id, it.number, cx);
            let words = match it.place {
                _ if listed => "Remove from Up next",
                In::Continue => "Add to your Up next list",
                _ => "Add to Up next",
            };
            let note = if film { String::new() } else { format!("Episode {}", it.shown) };
            Some(say(words)?.note(note))
        }
        Action::ToTop if queue => {
            let first = store::known(&UpNext, cx).and_then(|all| all.first().map(|it| it.anime_id));
            (first != Some(it.show.id)).then(|| say("Move to top"))?
        }
        Action::Download if it.out && !it.here && it.place != In::History => {
            Some(say("Download")?.note(if film { String::new() } else { format!("Episode {}", it.shown) }))
        }
        Action::Later if it.out && !it.here && it.place != In::History => say(LATER),
        Action::Release if it.out && it.place != In::History => say("Choose release"),
        Action::CopyLink => say("Copy link"),
        Action::Remove => match it.place {
            In::Queue => say("Remove from Up next"),
            In::Continue => Some(say("Hide from Up next")?.note("Progress stays")),
            In::History => say("Remove from history"),
            _ => None,
        },
        Action::RemoveShow if it.place == In::History => {
            Some(say("Remove the whole show")?.note("Every episode of it in History"))
        }
        _ => None,
    }
}

pub fn choice_of(action: Action, it: &Download) -> Option<&PcChoice> {
    let fits = |act: Pc| match action {
        Action::Play => act == Pc::Play,
        Action::Release => act == Pc::ChangeRelease,
        Action::Pause => matches!(act, Pc::Pause | Pc::Resume),
        Action::Now => act == Pc::DownloadNow,
        Action::ToTop => act == Pc::MoveToTop,
        Action::Up => act == Pc::MoveUp,
        Action::Down => act == Pc::MoveDown,
        Action::ToBottom => act == Pc::MoveToBottom,
        Action::Keep => matches!(act, Pc::Keep | Pc::StopKeeping),
        Action::ShowInFolder => act == Pc::ShowInFolder,
        Action::Secret => matches!(act, Pc::ShowTitle | Pc::HideTitle),
        Action::TryAgain => act == Pc::TryAgain,
        Action::TakeBest => act == Pc::TakeBest,
        Action::Replace => act == Pc::Replace,
        Action::DontOffer => act == Pc::DontOffer,
        Action::Remove => matches!(act, Pc::Remove | Pc::LeaveQueue),
        _ => false,
    };
    it.card.menu.iter().chain(&it.card.buttons).find(|choice| fits(choice.act))
}

fn of_download(action: Action, it: &Download) -> Option<Offer> {
    match action {
        Action::Open if it.show().id != 0 => return say("Go to show"),
        Action::OpenAside if it.show().id != 0 => return say("Open in new tab"),
        Action::Select if it.select.is_some() => {
            let finished = matches!(&it.what, Loaded::Row(row) if row.finished() && !row.pinned);
            return finished.then(|| say("Select"))?;
        }
        Action::Secret if it.reveal.is_none() => return None,
        _ => {}
    }
    let choice = choice_of(action, it)?;
    let offer = say(choice.label.clone())?.note(choice.note.clone());
    Some(if choice.disabled { offer.off("") } else { offer })
}

pub fn red(action: Action) -> bool {
    matches!(action, Action::Remove | Action::RemoveShow)
}

pub fn sign(action: Action, offer: &Offer) -> &'static str {
    match action {
        Action::Pause if offer.words == "Resume" => "play",
        Action::Keep if offer.words.starts_with("Stop") => "pin-off",
        Action::Secret if offer.words.starts_with("Hide") => "eye-off",
        Action::Watched if offer.words.ends_with("not watched") => "rotate-ccw",
        _ => line_of(action).icon,
    }
}

pub fn key_words(action: Action, thing: &Thing) -> &'static str {
    match (action, thing) {
        (Action::Open, Thing::Show(_)) => "Enter",
        (Action::Play, Thing::Episode(_) | Thing::Download(_)) => "Enter",
        (Action::Remove, Thing::Show(_)) => "Delete",
        _ => line_of(action).key,
    }
}

pub fn heard(thing: &Thing, press: &Keystroke) -> Option<Action> {
    let held = &press.modifiers;
    let (ctrl, shift, alt) = (held.control || held.platform, held.shift, held.alt);
    let cover = matches!(thing, Thing::Show(_));
    Some(match (as_labelled_here(&press.key), ctrl, shift, alt) {
        ("enter", false, false, false) if cover => Action::Open,
        ("enter" | "p", false, false, false) => Action::Play,
        ("enter", true, _, false) => Action::OpenAside,
        ("i", false, false, false) => Action::Info,
        ("w", false, false, false) => Action::Watched,
        ("u", false, false, false) => Action::UpNext,
        ("d", false, true, false) => Action::Download,
        ("l", false, false, false) => Action::Status,
        ("r", false, false, false) => Action::Score,
        ("f", false, false, false) => Action::Favourite,
        ("a", false, false, false) => Action::Alert,
        ("k", false, false, false) => Action::Keep,
        ("home", false, false, true) => Action::ToTop,
        ("up", false, false, true) => Action::Up,
        ("down", false, false, true) => Action::Down,
        ("end", false, false, true) => Action::ToBottom,
        ("delete", false, false, false) => Action::Remove,
        ("c", true, false, false) => Action::CopyLink,
        _ => return None,
    })
}

pub fn opens_menu(press: &Keystroke) -> bool {
    press.key == "menu" || (press.key == "f10" && press.modifiers.shift)
}

pub fn status_key(key: &str) -> Option<ListStatus> {
    let at = key.parse::<usize>().ok().filter(|at| *at > 0)?;
    crate::rules::library::STATUSES.get(at - 1).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::downloads::Card;
    use crate::server::downloads::Queued;

    fn press(text: &'static str) -> Keystroke {
        Keystroke::parse(text).unwrap()
    }

    fn show(progress: i64, episodes: i64) -> Show {
        let airing = Some("FINISHED".into());
        let (id, status) = (1, Some(ListStatus::Current));
        Show { id, progress, episodes: Some(episodes), airing, status, format: Some("TV".into()), ..Show::default() }
    }

    #[test]
    fn every_action_has_one_line_and_a_real_icon() {
        for line in &TABLE {
            assert_eq!(TABLE.iter().filter(|other| other.action == line.action).count(), 1, "{line:?}");
            assert_eq!(TABLE.iter().filter(|other| other.id == line.id).count(), 1, "{line:?}");
            assert!(crate::assets::has_icon(line.icon), "{line:?}");
        }
    }

    #[test]
    fn enter_opens_a_cover_and_plays_an_episode() {
        let cover = Thing::from(show(1, 12));
        let episode = Thing::from(Episode::new(show(1, 12), 2));
        assert_eq!(heard(&cover, &press("enter")), Some(Action::Open));
        assert_eq!(heard(&episode, &press("enter")), Some(Action::Play));
        assert_eq!(heard(&cover, &press("ctrl-enter")), Some(Action::OpenAside));
        assert_eq!(heard(&cover, &press("shift-d")), Some(Action::Download));
        assert_eq!(heard(&cover, &press("d")), None);
        assert_eq!(heard(&cover, &press("ctrl-a")), None);
        assert!(opens_menu(&press("shift-f10")) && !opens_menu(&press("f10")));
    }

    #[test]
    fn the_next_episode_must_be_out() {
        assert_eq!(next_out(&show(3, 12)), Some(4));
        assert_eq!(next_out(&show(12, 12)), None);
        let airing = Show {
            airing: Some("RELEASING".into()),
            next_episode: 4,
            next_airing_at: i64::from(u32::MAX),
            ..show(3, 12)
        };
        assert_eq!(next_out(&airing), None);
        assert_eq!(next_out(&Show { progress: 2, ..airing }), Some(3));
    }

    #[test]
    fn only_a_seen_film_can_be_marked_not_watched() {
        let film = |progress: i64| Show { format: Some("MOVIE".into()), ..show(progress, 1) };
        assert_eq!((seen_film(&film(0)), seen_film(&film(1)), seen_film(&show(12, 12))), (false, true, false));
    }

    #[test]
    fn a_download_offers_what_its_card_offers() {
        let card = Card::default();
        let it = Download::new(Loaded::Wish(Queued { anime_id: 4, ..Queued::default() }, None), card);
        assert_eq!(of_download(Action::Pause, &it), None);
        assert_eq!(of_download(Action::Open, &it).unwrap().words, "Go to show");
        assert_eq!(of_download(Action::Select, &it), None);
    }

    #[gpui_kit::test]
    fn what_can_be_downloaded_can_be_downloaded_later(cx: &mut gpui::TestAppContext) {
        use crate::rules::episodes::Choice;
        use crate::server::{Client, Place};

        cx.executor().allow_parking();
        cx.update(|cx| {
            store::start(Client::new(Place::at("http://127.0.0.1:9")), None, cx);
            let later = |thing: &Thing, cx: &App| {
                assert!(order(thing).iter().any(|group| group.contains(&Action::Later)));
                offer(Action::Later, thing, cx).map(|offer| offer.words)
            };
            let listed = |enabled: bool| {
                let (label, note) = ("Download".into(), String::new());
                let choices = vec![Choice { act: Listed::Download, label, note, enabled, divider: false }];
                Thing::from(Episode { choices, ..Episode::new(show(1, 12), 2) })
            };
            let some = Some(LATER.to_string());
            assert_eq!(later(&listed(true), cx), some);
            assert_eq!(later(&listed(false), cx), None);
            assert_eq!(later(&Thing::from(Episode::new(show(1, 12), 2)), cx), None);
            let wide = Episode { place: In::Released, ..Episode::new(show(1, 12), 2) };
            assert_eq!(later(&Thing::from(wide.clone()), cx), some);
            assert_eq!(later(&Thing::from(Episode { here: true, ..wide }), cx), None);
            assert_eq!(later(&Thing::from(show(1, 12)), cx), None);
            let film = |progress: i64| Thing::from(Show { format: Some("MOVIE".into()), ..show(progress, 1) });
            assert_eq!((later(&film(0), cx), later(&film(1), cx)), (some, None));
        });
    }

    #[test]
    fn numbers_pick_a_status() {
        assert_eq!(status_key("1"), Some(ListStatus::Current));
        assert_eq!(status_key("6"), Some(ListStatus::Dropped));
        assert_eq!([status_key("0"), status_key("7"), status_key("x")], [None; 3]);
    }
}
