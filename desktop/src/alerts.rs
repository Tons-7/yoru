use std::path::PathBuf;
use std::time::Duration;

use futures::StreamExt as _;
use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, SharedString, Task, Window};

use crate::images;
use crate::pages;
use crate::pages::settings::own;
use crate::parts;
use crate::server::live::Stale;
use crate::server::schedule::{Note, Which};
use crate::server::settings::{Account, Tracker};
use crate::server::shows::ListStatus;
use crate::server::{Client, Place, Reply};
use crate::state::{pc, store, undo};
use crate::system::link::Link;
use crate::system::notify::{Alert, Button, Click, Notice, Notices, fresh, keep_picture};
use crate::system::{News, post, shell};

const NEWEST: i64 = 100;
const TEST: &str = "yoru-test";
const NOTE: &str = "note=";
#[cfg(target_os = "android")]
const SEEN: &str = "alerts-seen";
#[cfg(target_os = "android")]
const PUSHED: &str = "alerts-pushed";
#[cfg(target_os = "android")]
const LOOKS: usize = 24;
#[cfg(target_os = "android")]
const LOOK_AGAIN: Duration = Duration::from_secs(5);
const ASKS: usize = 30;
const ASK_AGAIN: Duration = Duration::from_secs(1);
const LOOKS_BACK: usize = 150;
const LOOK_BACK: Duration = Duration::from_secs(2);
const ROW: &str = "alerts-here";
const ALLOW_FIRST: &str = "Allow notifications, then send the test again";

pub const BLOCKED: &str = if cfg!(windows) {
    "Blocked in Windows settings"
} else if cfg!(target_os = "macos") {
    "Blocked in Mac settings"
} else if cfg!(target_os = "android") {
    "Blocked in Android settings"
} else {
    "This computer can't show notifications right now"
};

const OPEN_SETTINGS: &str = if cfg!(windows) {
    "Open Windows settings"
} else if cfg!(target_os = "macos") {
    "Open Mac settings"
} else {
    "Open Android settings"
};

struct Ready {
    notice: Notice,
    read: Vec<i64>,
}

fn folder() -> Option<PathBuf> {
    crate::state::folder("alerts")
}

fn alert(note: &Note) -> Alert {
    Alert {
        id: note.id,
        kind: note.kind.word().into(),
        show: note.anime_id.unwrap_or_default(),
        episode: note.episode.and_then(|episode| u32::try_from(episode).ok()).unwrap_or_default(),
        title: note.title.clone(),
        body: note.body.clone(),
        name: note.show.clone(),
        read: note.read,
    }
}

fn chosen(notes: &[Note], ids: &[i64]) -> Vec<Ready> {
    let alerts: Vec<Alert> = notes.iter().filter(|note| ids.contains(&note.id)).map(alert).collect();
    let (notices, _) = fresh(&alerts, Some(0));
    let read = |notice: &Notice| alerts.iter().find(|alert| alert.tag() == notice.tag).map(|alert| vec![alert.id]);
    notices.into_iter().map(|notice| Ready { read: read(&notice).unwrap_or_default(), notice }).collect()
}

fn episode_of(link: &Link) -> Option<(i64, i64)> {
    match link {
        Link::Watch { show, episode } => Some((*show, i64::from(*episode))),
        Link::Show(show) => Some((*show, 1)),
        _ => None,
    }
}

fn press(button: Button, show: i64, episode: i64, yoru: &Client) -> Reply<String> {
    match button {
        Button::Download => yoru.download(show, episode, 0).map(|()| format!("Episode {episode} is in your downloads")),
        Button::UpNext => yoru.add_up_next(show, episode).map(|_| format!("Episode {episode} is in Up next")),
        Button::Follow => yoru.set_alerts(show, true).map(|_| "New episodes will alert you".into()),
        Button::Plan => yoru.set_status(show, ListStatus::Planning, None, true).map(|told| {
            let new = told.status == ListStatus::Planning;
            if new { "Added to Plan to watch" } else { "Already on your list" }.into()
        }),
    }
}

fn changed(button: Button) -> Stale {
    match button {
        Button::Download => Stale::after_download_change(),
        Button::UpNext => Stale::after_up_next(),
        Button::Follow => Stale::after_alert_switch(),
        Button::Plan => Stale::after_list_change(),
    }
}

fn refused(button: Button, why: &str) -> String {
    let what = match button {
        Button::Download => "Couldn't download",
        Button::UpNext => "Couldn't add it to Up next",
        Button::Follow => "Couldn't turn on alerts",
        Button::Plan => "Couldn't add it to Plan to watch",
    };
    if why.is_empty() { format!("{what}. Try again in a minute.") } else { format!("{what}: {why}") }
}

fn gather(yoru: &Client, place: &Place, ids: &[i64]) -> Vec<Ready> {
    let notes = match yoru.notes(NEWEST, false) {
        Ok(notes) => notes.items,
        Err(fault) => {
            eprintln!("alerts not read: {fault}");
            return Vec::new();
        }
    };
    let mut ready = chosen(&notes, ids);
    let Some(folder) = folder() else { return ready };
    for ready in &mut ready {
        let id = ready.read.first();
        let cover =
            notes.iter().find(|note| Some(&note.id) == id).and_then(|note| Some((note.id, note.cover.clone()?)));
        let Some((id, cover)) = cover else { continue };
        let bytes = images::fetch_once(&place.base, &cover);
        ready.notice.picture = bytes.and_then(|bytes| keep_picture(&folder, id, &bytes).ok());
    }
    ready
}

pub fn allowed() -> bool {
    Notices::new(post().0, true).is_ok_and(|notices| notices.allowed())
}

pub fn show_without_window(place: &Place, ids: &[i64]) -> bool {
    let (post, _clicks) = post();
    let Ok(mut notices) = Notices::new(post, true) else { return false };
    let mut ready = gather(&Client::new(place.clone()), place, ids);
    for ready in &mut ready {
        ready.notice.link = Link::Shared(marked(&ready.notice.link.address(), &ready.read));
        ready.notice.buttons.clear();
    }
    !ready.is_empty()
        && ready
            .iter()
            .all(|ready| notices.show(&ready.notice).inspect_err(|error| eprintln!("alert: {error}")).is_ok())
}

#[cfg(any(target_os = "android", test))]
fn since(notes: &[Note], seen: Option<i64>, pushed: &[i64]) -> (Vec<i64>, i64) {
    let newest = notes.iter().map(|note| note.id).max().or(seen).unwrap_or_default();
    let after = seen.unwrap_or(i64::MAX);
    let new = |note: &&Note| note.id > after && !note.read && !pushed.contains(&note.id);
    (notes.iter().filter(new).map(|note| note.id).collect(), newest)
}

#[cfg(target_os = "android")]
fn newest(yoru: &Client, wait: bool) -> crate::server::Reply<Vec<Note>> {
    for _ in 0..if wait { LOOKS } else { 0 } {
        std::thread::sleep(LOOK_AGAIN);
        let notes = yoru.notes(NEWEST, false)?;
        if !notes.checking {
            return Ok(notes.items.to_vec());
        }
    }
    yoru.notes(NEWEST, false).map(|notes| notes.items.to_vec())
}

#[cfg(target_os = "android")]
pub fn check(place: &Place, show: bool) -> bool {
    let (Some(file), Some(told)) = (crate::state::folder(SEEN), crate::state::folder(PUSHED)) else { return false };
    let notes = match newest(&Client::new(place.clone()), show) {
        Ok(notes) => notes,
        Err(fault) => {
            eprintln!("alerts not checked: {fault}");
            return false;
        }
    };
    let seen = std::fs::read_to_string(&file).ok().and_then(|seen| seen.trim().parse().ok());
    let pushed = std::fs::read_to_string(&told).unwrap_or_default();
    let pushed: Vec<i64> = pushed.lines().filter_map(|id| id.trim().parse().ok()).collect();
    let (ids, newest) = since(&notes, seen, &pushed);
    if show && !ids.is_empty() && own::alerts_kept() && !(allowed() && show_without_window(place, &ids)) {
        return false;
    }
    let kept = seen == Some(newest) || std::fs::write(&file, newest.to_string()).is_ok();
    if kept && !pushed.is_empty() && pushed.iter().all(|id| *id <= newest) {
        let _ = std::fs::remove_file(&told);
    }
    kept
}

fn marked(link: &str, read: &[i64]) -> String {
    let Some(id) = read.first() else { return link.into() };
    format!("{link}{}{NOTE}{id}", if link.contains('?') { '&' } else { '?' })
}

fn unmarked(link: &str) -> (&str, Option<i64>) {
    let split = link.rsplit_once(['?', '&']).and_then(|(link, last)| Some((link, last.strip_prefix(NOTE)?)));
    split.map_or((link, None), |(link, id)| (link, id.parse().ok()))
}

fn signed_in(link: &str) -> Option<(Tracker, &str)> {
    let (head, rest) = link.trim().split_once("://")?;
    let place = rest.strip_prefix("signed-in/").filter(|_| head.eq_ignore_ascii_case("yoru"))?;
    let (tracker, why) = place.split_once("?why=").unwrap_or((place, ""));
    let tracker = match tracker.trim_end_matches('/') {
        "anilist" => Tracker::AniList,
        "mal" => Tracker::MyAnimeList,
        _ => return None,
    };
    Some((tracker, why))
}

fn sign_in_words(account: &Account, why: &str) -> Option<Result<String, String>> {
    let stands = account.connected && !account.reconnect;
    match why {
        "" if stands => Some(Ok(format!("Signed in to {}", account.name))),
        "declined" | "expired" | "refused" | "away" if !stands => {
            Some(Err(pages::settings::sign_in_trouble(why, &account.name)))
        }
        _ => None,
    }
}

fn tell_sign_in(tracker: Tracker, why: String, cx: &mut App) {
    let yoru = store::here(cx).read(cx).yoru().clone();
    let timer = cx.background_executor().clone();
    let asked = cx.background_spawn(async move {
        for _ in 0..ASKS {
            match yoru.accounts() {
                Err(fault) if fault.away() => timer.timer(ASK_AGAIN).await,
                accounts => return accounts.ok(),
            }
        }
        None
    });
    cx.spawn(async move |cx| {
        let Some(accounts) = asked.await else { return };
        let account = accounts.iter().find(|account| account.provider == tracker);
        let Some(words) = account.and_then(|account| sign_in_words(account, &why)) else { return };
        cx.update(|cx| match words {
            Ok(words) => undo::say(words, cx),
            Err(words) => undo::warn(words, None, cx),
        });
    })
    .detach();
}

pub fn open(link: &str, window: &mut Window, cx: &mut App) {
    if let Some((tracker, why)) = signed_in(link) {
        pages::settings::sign_in_answered(cx);
        store::make_old(Stale::everything(), cx);
        return tell_sign_in(tracker, why.into(), cx);
    }
    if let Some(query) = pc::scanned(link).filter(|_| parts::on_phone()) {
        return pages::settings::pc::open_scanned(query, window, cx);
    }
    let (link, id) = unmarked(link);
    if let Some(id) = id {
        pages::notices::read(Which::These(vec![id]), cx);
    }
    pages::search::open_link(link, window, cx);
}

pub struct Alerts {
    notices: Notices,
    shown: Vec<Shown>,
    _clicks: Task<()>,
}

struct Shown {
    notice: Notice,
    read: Vec<i64>,
}

struct Held(Entity<Alerts>);

impl Global for Held {}

pub struct Blocked(bool);

impl Global for Blocked {}

struct Looking {
    _task: Task<()>,
}

impl Global for Looking {}

#[cfg(windows)]
fn is_blocked() -> bool {
    use crate::system::identity;
    use windows::UI::Notifications::{NotificationSetting, ToastNotificationManager};
    ToastNotificationManager::CreateToastNotifierWithId(&identity::APP.into())
        .and_then(|notifier| notifier.Setting())
        .is_ok_and(|setting| setting != NotificationSetting::Enabled)
}

#[cfg(target_os = "android")]
fn is_blocked() -> bool {
    shell::get().is_some_and(|shell| (shell.alerts_blocked)())
}

#[cfg(not(any(windows, target_os = "android")))]
fn is_blocked() -> bool {
    !allowed()
}

pub fn blocked(cx: &App) -> bool {
    cx.try_global::<Blocked>().is_some_and(|blocked| blocked.0)
}

pub fn look_again(cx: &mut App) {
    if !cx.has_global::<Held>() {
        return;
    }
    let looked = cx.background_spawn(async { is_blocked() });
    cx.spawn(async move |cx| {
        let now = looked.await;
        cx.update(|cx| {
            if blocked(cx) == now {
                return;
            }
            cx.set_global(Blocked(now));
            if !now {
                own::tell(ROW, "Alerts can show again", cx);
            } else if cfg!(target_os = "macos") {
                keep_looking(cx);
            }
        });
    })
    .detach();
}

fn keep_looking(cx: &mut App) {
    let looking = cx.spawn(async move |cx| {
        let mut was = false;
        for _ in 0..LOOKS_BACK {
            cx.background_executor().timer(LOOK_BACK).await;
            let now = cx.update(|cx| {
                look_again(cx);
                blocked(cx)
            });
            if was && !now {
                break;
            }
            was = now;
        }
    });
    cx.set_global(Looking { _task: looking });
}

fn open_settings(cx: &mut App) {
    if cfg!(target_os = "android") {
        if let Some(shell) = shell::get() {
            (shell.alert_settings)();
        }
        keep_looking(cx);
    } else if cfg!(target_os = "macos") {
        cx.open_url("x-apple.systempreferences:com.apple.Notifications-Settings.extension");
    } else {
        cx.open_url("ms-settings:notifications");
    }
}

pub fn settings_button() -> Option<parts::button::Button> {
    let button = parts::button::button("alert-settings", OPEN_SETTINGS).after("external-link");
    (!cfg!(target_os = "linux")).then(|| button.on_click(|_, _, cx| open_settings(cx)))
}

pub fn start(window: &mut Window, cx: &mut App) {
    let (post, clicks) = post();
    let notices = match Notices::new(post, false) {
        Ok(notices) => notices,
        Err(error) => return eprintln!("alerts can't show: {error}"),
    };
    let alerts = cx.new(|cx| {
        cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                look_again(cx);
            }
        })
        .detach();
        Alerts { notices, shown: Vec::new(), _clicks: listen(clicks, window, cx) }
    });
    cx.set_global(Held(alerts));
    pages::notices::test_with(test, cx);
    pages::settings::test_alert_with(test, cx);
    look_again(cx);
}

fn listen(mut clicks: News<Click>, window: &mut Window, cx: &mut Context<Alerts>) -> Task<()> {
    cx.spawn_in(window, async move |alerts, cx| {
        while let Some(click) = clicks.next().await {
            let done = alerts.update_in(cx, |alerts, window, cx| {
                let at = alerts.shown.iter().position(|shown| shown.notice.tag == click.tag);
                let shown = at.map(|at| alerts.shown.remove(at));
                if let Some(button) = click.button {
                    return shown.into_iter().for_each(|shown| alerts.press(button, shown, cx));
                }
                window.activate_window();
                let Some(shown) = shown else { return };
                window.defer(cx, move |window, cx| {
                    if !shown.read.is_empty() {
                        pages::notices::read(Which::These(shown.read), cx);
                    }
                    pages::search::open_link(&shown.notice.link.address(), window, cx);
                });
            });
            if done.is_err() {
                break;
            }
        }
    })
}

pub fn show(ids: Vec<i64>, cx: &mut App) {
    if !own::alerts(cx) {
        return;
    }
    let Some(alerts) = cx.try_global::<Held>().map(|held| held.0.clone()) else { return };
    let yoru = store::here(cx).read(cx).yoru().clone();
    let place = Place::at(yoru.base());
    cx.spawn(async move |cx| {
        let ready = cx.background_spawn(async move { gather(&yoru, &place, &ids) }).await;
        alerts.update(cx, |alerts, _| ready.into_iter().for_each(|ready| alerts.add(ready)));
    })
    .detach();
}

fn test(cx: &mut App) -> Result<(), SharedString> {
    let alerts = cx.try_global::<Held>().map(|held| held.0.clone());
    let alerts = alerts.ok_or(concat!("Alerts can't show on ", here!()))?;
    if !alerts.read(cx).notices.allowed() {
        look_again(cx);
        if is_blocked() {
            return Err(BLOCKED.into());
        }
        if cfg!(target_os = "android") {
            keep_looking(cx);
            return Err(ALLOW_FIRST.into());
        }
        return Err(concat!("Alerts can't show on ", here!(), " right now").into());
    }
    alerts.update(cx, |alerts, _| {
        let notice = Notice {
            tag: TEST.into(),
            title: "Yoru".into(),
            body: concat!("Alerts work on ", here!(), ".").into(),
            link: Link::Page { name: "notifications", query: String::new() },
            buttons: Vec::new(),
            picture: None,
            quiet: false,
        };
        alerts.notices.show(&notice).map_err(|_| SharedString::from(concat!(here!(This), " didn't show the alert")))
    })
}

impl Alerts {
    fn add(&mut self, ready: Ready) {
        if let Err(error) = self.notices.show(&ready.notice) {
            return eprintln!("alert: {error}");
        }
        self.shown.retain(|shown| shown.notice.tag != ready.notice.tag);
        self.shown.push(Shown { notice: ready.notice, read: ready.read });
    }

    fn press(&mut self, button: Button, shown: Shown, cx: &mut Context<Self>) {
        let Some((show, episode)) = episode_of(&shown.notice.link) else { return };
        let yoru = store::here(cx).read(cx).yoru().clone();
        cx.spawn(async move |alerts, cx| {
            let told = cx.background_spawn(async move { press(button, show, episode, &yoru) }).await;
            let ready = match told {
                Ok(done) => {
                    cx.update(|cx| {
                        store::make_old(changed(button), cx);
                        pages::notices::read(Which::These(shown.read), cx);
                    });
                    let link = match button {
                        Button::Download => Link::Page { name: "downloads", query: String::new() },
                        _ => Link::Show(show),
                    };
                    let (title, body) = (shown.notice.title, done);
                    Ready {
                        notice: Notice { title, body, link, buttons: Vec::new(), ..shown.notice },
                        read: Vec::new(),
                    }
                }
                Err(fault) => {
                    let body = refused(button, &fault.words);
                    Ready { notice: Notice { body, ..shown.notice }, read: shown.read }
                }
            };
            alerts.update(cx, |alerts, _| alerts.add(ready)).ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::schedule::Notice as Kind;

    fn note(id: i64) -> Note {
        Note {
            id,
            kind: Kind::Release,
            anime_id: Some(21),
            episode: Some(7),
            title: "Episode 7 is out".into(),
            show: "One Piece".into(),
            ..Note::default()
        }
    }

    #[test]
    fn only_the_asked_alerts_show() {
        let notes = [note(3), note(2), note(1)];
        let ready = chosen(&notes, &[1, 3]);
        assert_eq!(ready.iter().map(|ready| ready.read.clone()).collect::<Vec<_>>(), [vec![1], vec![3]]);
        assert_eq!(ready[0].notice.link, Link::Watch { show: 21, episode: 7 });
        assert_eq!((ready[0].notice.title.as_str(), ready[0].notice.body.as_str()), ("One Piece", "Episode 7 is out"));
        assert_eq!(ready[0].notice.buttons, [Button::Download, Button::UpNext]);
        assert_eq!(episode_of(&ready[0].notice.link), Some((21, 7)));
        assert_eq!(episode_of(&Link::Page { name: "notifications", query: String::new() }), None);
    }

    #[test]
    fn the_browser_tells_how_a_sign_in_went() {
        assert_eq!(signed_in("yoru://signed-in/anilist"), Some((Tracker::AniList, "")));
        assert_eq!(signed_in("YORU://signed-in/mal/?why=declined"), Some((Tracker::MyAnimeList, "declined")));
        for other in ["yoru://signed-in/other", "yoru://anime/21", "https://signed-in/anilist", ""] {
            assert_eq!(signed_in(other), None);
        }
    }

    #[test]
    fn a_link_alone_signs_nobody_in() {
        let account = |connected, reconnect| Account {
            provider: Tracker::AniList,
            name: "AniList".into(),
            connected,
            reconnect,
            ..Account::default()
        };
        assert_eq!(sign_in_words(&account(false, false), ""), None);
        assert_eq!(sign_in_words(&account(true, true), ""), None);
        assert_eq!(sign_in_words(&account(true, false), ""), Some(Ok("Signed in to AniList".into())));
        assert_eq!(sign_in_words(&account(true, false), "declined"), None);
        for why in ["declined", "expired", "refused", "away"] {
            assert!(matches!(sign_in_words(&account(false, false), why), Some(Err(_))));
            assert!(matches!(sign_in_words(&account(true, true), why), Some(Err(_))));
        }
        assert_eq!(sign_in_words(&account(false, false), "Your account is locked. Call us."), None);
    }

    #[test]
    fn a_button_that_failed_says_why() {
        assert_eq!(refused(Button::Download, "The disk is full."), "Couldn't download: The disk is full.");
        assert_eq!(refused(Button::UpNext, ""), "Couldn't add it to Up next. Try again in a minute.");
    }

    #[test]
    fn an_alert_opened_later_still_knows_which_it_was() {
        for link in ["yoru://watch/21/7", "yoru://settings?tab=About"] {
            assert_eq!(unmarked(&marked(link, &[5])), (link, Some(5)));
            assert_eq!(unmarked(&marked(link, &[])), (link, None));
        }
        assert_eq!(unmarked("https://anilist.co/anime/21"), ("https://anilist.co/anime/21", None));
    }

    #[test]
    fn only_what_is_new_since_the_last_look_is_told() {
        let notes = [Note { read: true, ..note(9) }, note(8), note(7)];
        assert_eq!(since(&notes, None, &[]), (vec![], 9));
        assert_eq!(since(&notes, Some(6), &[]), (vec![8, 7], 9));
        assert_eq!(since(&notes, Some(6), &[8]), (vec![7], 9));
        assert_eq!(since(&notes, Some(9), &[]), (vec![], 9));
        assert_eq!(since(&notes, Some(40), &[]), (vec![], 9));
        assert_eq!((since(&[], None, &[]), since(&[], Some(4), &[])), ((vec![], 0), (vec![], 4)));
    }

    #[test]
    fn many_alerts_are_one_and_read_ones_none() {
        let mut notes: Vec<Note> = (1..=5).map(note).collect();
        assert_eq!(chosen(&notes, &[1, 2, 3, 4, 5]).len(), 1);
        notes[0].read = true;
        assert!(chosen(&notes, &[1]).is_empty());
    }
}
