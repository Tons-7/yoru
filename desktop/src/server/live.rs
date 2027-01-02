use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::downloads::{Downloads, Queue};
use super::freshness;
use super::schedule::{Notes, Notice};
use super::{Client, Fault, Halt, Reply, Route, Trouble, now_millis};

const FEED: i64 = 30;
const OWN_ALERT_SWITCH: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Topic {
    Show,
    Episodes,
    DownloadEpisodes,
    Franchise,
    Skips,
    Library,
    Continue,
    UpNext,
    UpNextAfter,
    History,
    Stats,
    Hidden,
    Local,
    Home,
    Discover,
    Recommend,
    Browse,
    Search,
    Person,
    Character,
    Schedule,
    Aired,
    Alert,
    AlertShows,
    Notes,
    HeldReleases,
    Downloads,
    Cache,
    BetterCopies,
    Prefs,
    Accounts,
    Update,
    Devices,
}

use Topic::*;

const AFTER_RELEASES: &[Topic] = &[Episodes, Schedule, Aired, UpNext, UpNextAfter, Show];
const AFTER_LIST: &[Topic] = &[
    Library,
    Continue,
    Discover,
    Browse,
    Schedule,
    Show,
    Episodes,
    DownloadEpisodes,
    Franchise,
    Recommend,
    Aired,
    Search,
    History,
    UpNext,
    UpNextAfter,
    Home,
    Person,
    Character,
    Stats,
    AlertShows,
    Hidden,
    Alert,
];
const AFTER_ALERTS: &[Topic] = &[AlertShows, Show, Alert, Discover, Browse, Franchise, Schedule];
const AFTER_FILES: &[Topic] = &[Local, Episodes, Show, Schedule, Aired, UpNext, UpNextAfter, Library];
const AFTER_FINISHED: &[Topic] = &[Episodes, DownloadEpisodes, Cache, UpNext, Library];
const AFTER_DOWNLOAD: &[Topic] = &[Downloads, Cache, Episodes, UpNext, BetterCopies, HeldReleases, Library];
const AFTER_SPOILERS: &[Topic] = &[Episodes, DownloadEpisodes, UpNext, UpNextAfter, Continue];
const AFTER_ADULT: &[Topic] = &[Schedule, Aired, Home, Recommend, Franchise, Browse, Search];
const CATALOGUE: &[Topic] =
    &[Show, Episodes, Franchise, Recommend, Home, Discover, Browse, Search, Person, Character, Schedule, Aired];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stale {
    everything: bool,
    topics: BTreeSet<Topic>,
    shows: BTreeMap<i64, BTreeSet<Topic>>,
}

impl Stale {
    pub fn everything() -> Self {
        Self { everything: true, ..Self::default() }
    }

    pub fn of(topics: &[Topic]) -> Self {
        Self { topics: topics.iter().copied().collect(), ..Self::default() }
    }

    pub fn show(id: i64, topics: &[Topic]) -> Self {
        Self { shows: BTreeMap::from([(id, topics.iter().copied().collect())]), ..Self::default() }
    }

    pub fn is_empty(&self) -> bool {
        !self.everything && self.topics.is_empty() && self.shows.is_empty()
    }

    pub fn and(mut self, other: Self) -> Self {
        self.everything |= other.everything;
        self.topics.extend(other.topics);
        for (id, topics) in other.shows {
            self.shows.entry(id).or_default().extend(topics);
        }
        self
    }

    pub fn touches(&self, topic: Topic, show: Option<i64>) -> bool {
        let ours = match show {
            Some(id) => self.shows.get(&id).is_some_and(|topics| topics.contains(&topic)),
            None => self.shows.values().any(|topics| topics.contains(&topic)),
        };
        self.everything || self.topics.contains(&topic) || ours
    }

    pub fn after_list_change() -> Self {
        Self::of(AFTER_LIST)
    }

    pub fn after_download_change() -> Self {
        Self::of(AFTER_DOWNLOAD)
    }

    pub fn after_local_change() -> Self {
        Self::of(AFTER_FILES)
    }

    pub fn after_alert_switch() -> Self {
        Self::of(&[AlertShows, Franchise, Schedule])
    }

    pub fn after_not_interested() -> Self {
        Self::of(&[Home, Hidden])
    }

    pub fn after_up_next() -> Self {
        Self::of(&[UpNext, UpNextAfter])
    }

    pub fn after_notes() -> Self {
        Self::of(&[Notes])
    }

    pub fn after_pref(key: &str, id: i64) -> Self {
        let more = match key {
            "display.titles" => return Self::everything(),
            "display.spoilers" => Self::of(AFTER_SPOILERS),
            "home.adult_picks" => Self::of(AFTER_ADULT),
            "notify.enabled" => Self::of(&[Schedule, Aired]),
            "playback.skip_chapters" | "skips.share" => Self::of(&[Skips]),
            "autodownload.enabled" if id != 0 => Self::show(id, &[Show, Alert]).and(Self::of(&[AlertShows, Schedule])),
            "autodownload.enabled" => Self::of(&[Show, Alert, AlertShows, Schedule]),
            "audio.prefer" => Self::of(&[BetterCopies]),
            key if key.starts_with("quality.") => Self::of(&[BetterCopies]),
            _ => Self::default(),
        };
        more.and(Self::of(&[Prefs]))
    }
}

fn changed(old: &str, new: &str) -> bool {
    !old.is_empty() && !new.is_empty() && old != new
}

fn top(notes: &Notes) -> (i64, Vec<(i64, bool)>) {
    (notes.unread, notes.items.iter().map(|note| (note.id, note.read)).collect())
}

#[derive(Debug, Default)]
pub(crate) struct Seen {
    notes: Option<Arc<Notes>>,
    finished: Option<BTreeSet<String>>,
}

impl Seen {
    pub fn notes(&mut self, next: &Arc<Notes>, own_alert: bool) -> Stale {
        let Some(old) = self.notes.replace(next.clone()) else { return Stale::default() };
        let mut stale = Stale::default();
        let last = old.items.iter().map(|note| note.id).max().unwrap_or_default();
        for moved in next.items.iter().filter(|note| note.kind == Notice::Delay && note.id > last) {
            stale = stale.and(Stale::show(moved.anime_id.unwrap_or_default(), &[Show, Episodes]));
            stale = stale.and(Stale::of(&[Schedule]));
        }
        let rules = [
            (changed(&old.releases, &next.releases), AFTER_RELEASES),
            (changed(&old.list, &next.list), AFTER_LIST),
            (changed(&old.alerts, &next.alerts) && !own_alert, AFTER_ALERTS),
            (changed(&old.files, &next.files), AFTER_FILES),
            (top(&old) != top(next), &[Notes]),
        ];
        rules.into_iter().filter(|(on, _)| *on).fold(stale, |stale, (_, topics)| stale.and(Stale::of(topics)))
    }

    pub fn downloads(&mut self, next: &Downloads) -> Stale {
        let finished = next.finished();
        let old = self.finished.replace(finished);
        if old.is_some() && old != self.finished { Stale::of(AFTER_FINISHED) } else { Stale::default() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    Fine,
    Away,
    Shut(Fault),
}

#[derive(Clone, Debug)]
pub enum News {
    Stale(Stale),
    Notes(Arc<Notes>),
    Downloads(Arc<Downloads>, Arc<Queue>, Instant),
    NoNotes(Fault),
    NoDownloads(Fault),
    Reach(Reach),
}

#[derive(Debug, Default)]
struct Shared {
    halt: Halt,
    hearing: Halt,
    hidden: AtomicBool,
    downloads: AtomicBool,
    alert_switched: Mutex<Option<Instant>>,
}

pub struct Live {
    shared: Arc<Shared>,
}

impl Live {
    pub fn start(client: Client, tell: impl FnMut(News) + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        let watch = Watch::new(client, shared.clone(), Box::new(tell));
        let _ = std::thread::Builder::new().name("live".into()).spawn(move || watch.run());
        Self { shared }
    }

    pub fn follow_changes(&self, client: Client, tell: impl FnMut(News) + Send + 'static) {
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new().name("changes".into()).spawn(move || hear(client, &shared, tell));
    }

    pub fn stop(&self) {
        self.shared.halt.now();
        self.shared.hearing.now();
    }

    pub fn check_now(&self) {
        self.shared.halt.wake();
    }

    pub fn set_visible(&self, visible: bool) {
        if self.shared.hidden.swap(!visible, Ordering::Relaxed) && visible {
            self.check_now();
            self.shared.hearing.wake();
        }
    }

    pub fn set_downloads(&self, on: bool) {
        if !self.shared.downloads.swap(on, Ordering::Relaxed) && on {
            self.check_now();
        }
    }

    pub fn alert_switched(&self) {
        *self.shared.alert_switched.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }
}

const HEARD: Duration = Duration::from_millis(300);
const HEAR_AGAIN: Duration = Duration::from_secs(6);
const MINIMISED: Duration = Duration::from_secs(600);
const LONGEST_WAIT: u64 = 40;
const BY_NOTES: [&str; 6] = ["releases", "list", "files", "alerts", "notes", "downloads"];

shapes! {
    Changes { mark: String, marks: BTreeMap<String, String> }
}

impl Changes {
    fn since(&self, old: &Self) -> (Stale, bool) {
        let moved: Vec<&str> = self
            .marks
            .iter()
            .filter(|(name, mark)| old.marks.get(*name) != Some(mark))
            .map(|(name, _)| &**name)
            .collect();
        let stale = moved.iter().fold(Stale::default(), |stale, name| {
            stale.and(match *name {
                "upNext" => Stale::of(&[UpNext, UpNextAfter, Continue, History, Show, Episodes]),
                "settings" => Stale::of(&[Prefs]),
                "update" => Stale::of(&[Update]),
                "devices" => Stale::of(&[Devices]),
                "accounts" => Stale::of(&[Accounts]),
                _ => Stale::default(),
            })
        });
        (stale, moved.iter().any(|name| BY_NOTES.contains(name)))
    }
}

fn settings_moved(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Stale {
    let moved = new.iter().filter(|(key, value)| old.get(*key) != Some(value));
    moved.fold(Stale::default(), |stale, (key, _)| stale.and(Stale::after_pref(key, 0)))
}

fn hear(client: Client, shared: &Shared, mut tell: impl FnMut(News)) {
    let client = client.within(LONGEST_WAIT).once();
    let mut last = Changes::default();
    let mut settings = None;
    loop {
        let pause = if shared.hidden.load(Ordering::Relaxed) {
            MINIMISED
        } else {
            match client.get::<Changes>(Route::to("/api/changes").text("since", &last.mark)) {
                Ok(next) => {
                    let (mut stale, noted) = if last.mark.is_empty() { Default::default() } else { next.since(&last) };
                    if last.marks.get("settings") != next.marks.get("settings")
                        && let Ok(prefs) = client.prefs(0)
                    {
                        let old = settings.replace(prefs.effective.clone());
                        stale = stale.and(old.map(|old| settings_moved(&old, &prefs.effective)).unwrap_or_default());
                    }
                    if !stale.is_empty() && !shared.halt.halted() {
                        tell(News::Stale(stale));
                    }
                    if noted {
                        shared.halt.wake();
                    }
                    last = next;
                    HEARD
                }
                Err(fault) if fault.status == 404 => return,
                Err(_) => HEAR_AGAIN,
            }
        };
        if shared.hearing.rest(pause) {
            return;
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Watch {
    client: Client,
    shared: Arc<Shared>,
    tell: Box<dyn FnMut(News) + Send>,
    seen: Seen,
    reach: Reach,
    failed: u32,
    returns: u64,
    next_notes: Instant,
    next_downloads: Instant,
}

impl Watch {
    fn new(client: Client, shared: Arc<Shared>, tell: Box<dyn FnMut(News) + Send>) -> Self {
        let now = Instant::now();
        let returns = client.catalogue_returns();
        let client = client.within(20);
        let seen = Seen::default();
        Self {
            client,
            shared,
            tell,
            seen,
            reach: Reach::Fine,
            failed: 0,
            returns,
            next_notes: now,
            next_downloads: now,
        }
    }

    fn run(mut self) {
        while !self.shared.halt.halted() {
            let pause = if self.reach == Reach::Fine { self.look() } else { self.knock() };
            let begun = Instant::now();
            if self.shared.halt.rest(pause) {
                return;
            }
            if begun.elapsed() < pause {
                self.next_notes = Instant::now();
                self.next_downloads = self.next_notes;
            }
        }
    }

    fn say(&mut self, news: News) {
        if !self.shared.halt.halted() {
            (self.tell)(news);
        }
    }

    fn stale(&mut self, stale: Stale) {
        if !stale.is_empty() {
            self.say(News::Stale(stale));
        }
    }

    fn hidden(&self) -> bool {
        self.shared.hidden.load(Ordering::Relaxed)
    }

    fn own_alert(&self) -> bool {
        let switched = *self.shared.alert_switched.lock().unwrap_or_else(PoisonError::into_inner);
        switched.is_some_and(|at| at.elapsed() < OWN_ALERT_SWITCH)
    }

    fn look(&mut self) -> Duration {
        let wants_downloads = self.shared.downloads.load(Ordering::Relaxed);
        if Instant::now() >= self.next_notes {
            match self.client.notes(FEED, false) {
                Ok(notes) => self.noted(Arc::new(notes)),
                Err(fault) => return self.lost(fault, true),
            }
        }
        if wants_downloads && Instant::now() >= self.next_downloads && !self.shared.halt.halted() {
            match self.downloads() {
                Ok(()) => {}
                Err(fault) => return self.lost(fault, false),
            }
        }
        self.came_back();
        let next = if wants_downloads { self.next_notes.min(self.next_downloads) } else { self.next_notes };
        next.saturating_duration_since(Instant::now())
    }

    fn noted(&mut self, notes: Arc<Notes>) {
        self.next_notes = Instant::now() + freshness::notes(&notes, self.hidden());
        let own_alert = self.own_alert();
        let stale = self.seen.notes(&notes, own_alert);
        self.say(News::Notes(notes));
        self.stale(stale);
    }

    fn downloads(&mut self) -> Reply<()> {
        let begun = Instant::now();
        let (downloads, queue) = (self.client.downloads()?, self.client.queue()?);
        self.next_downloads = Instant::now() + freshness::downloads(&downloads, &queue, now_millis());
        let stale = self.seen.downloads(&downloads);
        self.say(News::Downloads(Arc::new(downloads), Arc::new(queue), begun));
        self.stale(stale);
        Ok(())
    }

    fn came_back(&mut self) {
        let returns = self.client.catalogue_returns();
        if returns != self.returns {
            self.returns = returns;
            self.stale(Stale::of(CATALOGUE));
        }
    }

    fn lost(&mut self, fault: Fault, notes: bool) -> Duration {
        let reach = match fault.trouble {
            _ if fault.nobody_there() => Reach::Away,
            Trouble::NotPaired | Trouble::NotApproved => Reach::Shut(fault),
            _ => {
                let later = Instant::now() + freshness::USUAL;
                *(if notes { &mut self.next_notes } else { &mut self.next_downloads }) = later;
                self.say(if notes { News::NoNotes(fault) } else { News::NoDownloads(fault) });
                return Duration::ZERO;
            }
        };
        self.failed = 0;
        self.becomes(reach);
        freshness::again(0, self.hidden())
    }

    fn becomes(&mut self, reach: Reach) {
        if self.reach != reach {
            self.reach = reach.clone();
            self.say(News::Reach(reach));
        }
    }

    fn knock(&mut self) -> Duration {
        let answer = self.client.within(5).once().notes(1, false);
        let reach = match answer {
            Err(fault) if fault.nobody_there() => Reach::Away,
            Err(fault) if matches!(fault.trouble, Trouble::NotPaired | Trouble::NotApproved) => Reach::Shut(fault),
            _ => Reach::Fine,
        };
        let fine = reach == Reach::Fine;
        self.becomes(reach);
        if fine {
            self.next_notes = Instant::now();
            self.next_downloads = self.next_notes;
            self.stale(Stale::everything());
            return Duration::ZERO;
        }
        self.failed += 1;
        freshness::again(self.failed, self.hidden())
    }
}

#[cfg(test)]
mod tests {
    use super::super::schedule::Note;
    use super::*;

    fn notes(change: impl FnOnce(&mut Notes)) -> Arc<Notes> {
        let mut notes =
            Notes { releases: "1".into(), list: "1".into(), files: "1".into(), alerts: "1".into(), ..Notes::default() };
        change(&mut notes);
        Arc::new(notes)
    }

    fn after(change: impl FnOnce(&mut Notes), own_alert: bool) -> Stale {
        let mut seen = Seen::default();
        assert!(seen.notes(&notes(|_| {}), false).is_empty());
        seen.notes(&notes(change), own_alert)
    }

    #[test]
    fn a_new_release_makes_episodes_old_but_not_the_library() {
        let stale = after(|n| n.releases = "2".into(), false);
        assert!(stale.touches(Episodes, Some(5)) && stale.touches(UpNext, None));
        assert!(!stale.touches(Library, None) && !stale.touches(Notes, None));
    }

    #[test]
    fn the_first_answer_and_empty_stamps_change_nothing() {
        assert!(after(|_| {}, false).is_empty());
        assert!(after(|n| n.list.clear(), false).is_empty());
    }

    #[test]
    fn own_alert_switches_are_not_news() {
        assert!(after(|n| n.alerts = "2".into(), true).is_empty());
        assert!(after(|n| n.alerts = "2".into(), false).touches(AlertShows, None));
    }

    #[test]
    fn a_delay_touches_only_its_show() {
        let late = Note { id: 9, kind: Notice::Delay, anime_id: Some(7), ..Note::default() };
        let stale = after(|n| n.items = vec![late], false);
        assert!(stale.touches(Show, Some(7)) && !stale.touches(Show, Some(8)));
        assert!(stale.touches(Schedule, None) && stale.touches(Notes, None));
    }

    #[test]
    fn a_finished_download_is_noticed_once() {
        let mut seen = Seen::default();
        let mut list: Downloads = serde_json::from_str(r#"{"items":[{"infoHash":"h","percent":50}]}"#).unwrap();
        assert!(seen.downloads(&list).is_empty());
        list.items[0].percent = 100.;
        assert!(seen.downloads(&list).touches(Episodes, Some(1)));
        assert!(seen.downloads(&list).is_empty());
    }

    #[test]
    fn settings_say_what_they_change() {
        assert!(Stale::after_pref("display.titles", 0).touches(Person, None));
        assert!(Stale::after_pref("quality.default", 0).touches(BetterCopies, None));
        let one = Stale::after_pref("autodownload.enabled", 3);
        assert!(one.touches(Show, Some(3)) && !one.touches(Show, Some(4)) && one.touches(Prefs, None));
        assert_eq!(Stale::after_pref("theme", 0), Stale::of(&[Prefs]));
    }
}
