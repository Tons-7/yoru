#![allow(dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::server::browse::{Card, Corpus, Count, Discover, Filters, Found, Like, Media, Studio, Wanted};
use crate::server::devices::{Access, Adapters, Approval, Devices, Firewall, Https, HttpsState, PeersFirewall};
use crate::server::downloads::{Better, Cache, Downloads, Full, Inside, Queue};
use crate::server::episodes::{Audio, Episodes, Releases, Search, ShowFacts, SkipFinder, Skips};
use crate::server::freshness::{self, USUAL};
use crate::server::library::{
    After, Counts, Hidden, Local, LocalFile, LocalKind, Next, Page, Shelf, Shelved, Stats, WatchTime, Watched,
};
use crate::server::live::Topic;
use crate::server::people::{CharacterPage, Person};
use crate::server::schedule::{Alerts, Held, Notes, Schedule, Week};
use crate::server::settings::{Account, Prefs, Profile, Sites};
use crate::server::shows::{self, Character, Extra, Franchise, SeasonPlace};
use crate::server::system::{Activity, InstallStage, Job as ServerJob, Setup, Since, Smooth, Startup, Update};
use crate::server::{Answer, Client, Fault, Items, Reply, Route, now_seconds};

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);
const DAY: i64 = 86_400;
const JUST_AIRED: Duration = Duration::from_secs(30);
const COUNTING_TRIES: u32 = 48;
const ON_HOME: i64 = 20;

const READS: usize = 6;
const OPEN_READS: usize = 48;
const THREADS: usize = 56;
const IDLE: Duration = Duration::from_secs(20);

const FORM: u32 = 1;
const LARGEST_LEAF: usize = 1 << 20;
const OLDEST_LEAF: i64 = 30 * DAY;

pub struct Moment {
    pub now: i64,
    pub landed: u32,
    pub failed: u32,
}

pub struct Kept<T> {
    pub name: String,
    pub route: Route,
    pub read: fn(&Value) -> serde_json::Result<T>,
}

pub trait Ask: Clone + Eq + Hash + Send + Sync + 'static {
    type Got: Clone + PartialEq + Send + Sync + 'static;

    fn load(&self, yoru: &Client) -> Reply<Answer<Self::Got>>;

    fn topic(&self) -> Option<Topic> {
        None
    }

    fn show(&self) -> Option<i64> {
        None
    }

    fn fresh(&self, _: &Self::Got) -> Duration {
        USUAL
    }

    fn again(&self, _: Option<&Self::Got>, _: &Moment) -> Option<Duration> {
        None
    }

    fn rest(&self) -> Duration {
        5 * MINUTE
    }

    fn kept(&self) -> Option<Kept<Self::Got>> {
        None
    }

    fn fed(&self) -> bool {
        false
    }
}

macro_rules! asks {
    ($($name:ident $(($($part:ty),+))? => $got:ty, $topic:expr, |$ask:ident, $yoru:ident| $load:expr
        $(, of $show:expr)? $(, { $($more:tt)* })?;)*) => {$(
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub struct $name $(($(pub $part),+))?;

        impl Ask for $name {
            type Got = $got;

            fn load(&self, $yoru: &Client) -> Reply<Answer<$got>> {
                let $ask = self;
                let _ = $ask;
                $load
            }

            fn topic(&self) -> Option<Topic> {
                $topic
            }

            $(fn show(&self) -> Option<i64> {
                let $ask = self;
                Some($show)
            })?

            $($($more)*)?
        }
    )*};
}

macro_rules! fresh {
    ($time:expr) => {
        fn fresh(&self, _: &Self::Got) -> Duration {
            $time
        }
    };
}

macro_rules! every {
    ($time:expr) => {
        fn again(&self, _: Option<&Self::Got>, _: &Moment) -> Option<Duration> {
            Some($time)
        }
    };
}

macro_rules! rest {
    ($time:expr) => {
        fn rest(&self) -> Duration {
            $time
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Picks {
    ForYou,
    Sequels,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Traffic {
    pub downloads: Arc<Downloads>,
    pub queue: Arc<Queue>,
}

fn plain<T>(reply: Reply<T>) -> Reply<Answer<T>> {
    reply.map(|value| Answer { value, saved: None, refreshing: false, live: false })
}

fn whole<T: DeserializeOwned>(told: &Value) -> serde_json::Result<T> {
    T::deserialize(told)
}

fn listed<T: DeserializeOwned>(told: &Value) -> serde_json::Result<Vec<T>> {
    whole::<Items<T>>(told).map(|page| page.items)
}

fn until_midnight(now: i64, minutes_east: i64) -> Duration {
    let into = (now + minutes_east * 60).rem_euclid(DAY);
    Duration::from_secs((DAY - into + 2).unsigned_abs())
}

fn soonest(times: impl Iterator<Item = i64>, now: i64) -> Option<Duration> {
    times.filter(|&at| at > now).min().map(|at| freshness::until_airing(at, now))
}

fn back_from(week: &Week, back: i64) -> Week {
    let mut week = week.clone();
    if back > 0 {
        week.days += back;
        week.start = days_ago(&TimeZone::system(), now_seconds(), back);
    }
    week
}

fn days_ago(zone: &TimeZone, now: i64, days: i64) -> i64 {
    let there = zone.to_datetime(Timestamp::from_second(now).unwrap_or(Timestamp::UNIX_EPOCH));
    let then = there.checked_sub(days.days()).ok().and_then(|then| zone.to_timestamp(then).ok());
    then.map_or(now - days * DAY, |then| then.as_second())
}

fn lately(hours: i64, minutes_east: i64) -> Week {
    let now = now_seconds();
    let from = now - hours * 3600;
    let start = from - (from + minutes_east * 60).rem_euclid(DAY);
    Week { days: ((now - start) / DAY + 1).min(28), minutes_east, start, ..Week::default() }
}

fn installing(stage: InstallStage) -> bool {
    matches!(stage, InstallStage::Resolving | InstallStage::Downloading | InstallStage::Extracting)
}

asks! {
    ShowPage(i64) => shows::Page, Some(Topic::Show), |ask, yoru| yoru.show(ask.0), of ask.0, {
        fn again(&self, got: Option<&shows::Page>, at: &Moment) -> Option<Duration> {
            let page = got?;
            if page.airing_due {
                return Some(JUST_AIRED);
            }
            page.facts.next.as_ref().map(|next| freshness::until_airing(next.airing_at, at.now))
        }
    };

    EpisodeList(i64) => Episodes, Some(Topic::Episodes), |ask, yoru| yoru.episodes(ask.0), of ask.0, {
        fn again(&self, got: Option<&Episodes>, at: &Moment) -> Option<Duration> {
            freshness::episodes(got?, at.now)
        }
    };

    CastOf(i64) => Vec<Character>, None, |ask, yoru| yoru.characters(ask.0), of ask.0, { fresh!(12 * HOUR); };

    ExtrasOf(i64) => Extra, None, |ask, yoru| yoru.extra(ask.0), of ask.0, {
        fn fresh(&self, got: &Extra) -> Duration {
            freshness::extra(got.staff_missing)
        }

        fn again(&self, got: Option<&Extra>, _: &Moment) -> Option<Duration> {
            got?.staff_missing.then_some(freshness::DISCOVER)
        }
    };

    SeasonsOf(i64) => Franchise, Some(Topic::Franchise), |ask, yoru| yoru.franchise(ask.0), of ask.0, {
        fn fresh(&self, got: &Franchise) -> Duration {
            freshness::franchise(got.incomplete)
        }

        fn again(&self, got: Option<&Franchise>, at: &Moment) -> Option<Duration> {
            (got?.incomplete && at.landed < 2).then_some(MINUTE)
        }
    };

    SeasonNumber(i64) => SeasonPlace, None, |ask, yoru| plain(yoru.once().season_place(ask.0)), of ask.0, {
        fresh!(30 * MINUTE);
    };

    LikeThis(i64, i64) => Like, Some(Topic::Recommend), |ask, yoru| yoru.like_this(ask.0, ask.1), of ask.0, {
        fresh!(freshness::RECOMMEND);
    };

    ShowCard(i64) => Card, None, |ask, yoru| yoru.once().card(ask.0), of ask.0, { fresh!(freshness::CARD); };

    PrefsOf(i64) => Prefs, Some(Topic::Prefs), |ask, yoru| plain(yoru.prefs(ask.0).map(Arc::unwrap_or_clone)), {
        fn kept(&self) -> Option<Kept<Prefs>> {
            (self.0 == 0).then(|| Kept { name: "prefs".into(), route: Route::to("/api/prefs"), read: whole })
        }
    };

    LibraryPage(Shelf, i64, i64) => Page<Shelved>, Some(Topic::Library),
        |ask, yoru| plain(yoru.library(&ask.0, ask.1, ask.2)), {
        every!(freshness::LIBRARY);
        rest!(HOUR);
    };

    LibraryCounts => Counts, Some(Topic::Library), |ask, yoru| plain(yoru.library_counts()), {
        fresh!(freshness::LIBRARY_COUNTS);

        fn kept(&self) -> Option<Kept<Counts>> {
            Some(Kept { name: "counts".into(), route: Route::to("/api/library/counts"), read: whole })
        }
    };

    WholeLibrary => Vec<Shelved>, Some(Topic::Library), |ask, yoru| plain(yoru.every_show()), {
        every!(freshness::LIBRARY);
        rest!(HOUR);
    };

    ContinueWatching => Page<Shelved>, Some(Topic::Continue), |ask, yoru| plain(yoru.continue_watching(0, ON_HOME)), {
        every!(freshness::CONTINUE);

        fn kept(&self) -> Option<Kept<Page<Shelved>>> {
            let route = Route::to("/api/continue").with("perPage", ON_HOME);
            Some(Kept { name: "continue".into(), route, read: whole })
        }
    };

    UpNext => Vec<Next>, Some(Topic::UpNext), |ask, yoru| plain(yoru.up_next()), {
        every!(freshness::CONTINUE);

        fn kept(&self) -> Option<Kept<Vec<Next>>> {
            Some(Kept { name: "up-next".into(), route: Route::to("/api/upnext"), read: listed })
        }
    };

    AfterEpisode(i64, i64) => After, Some(Topic::UpNextAfter), |ask, yoru| plain(yoru.after_episode(ask.0, ask.1)),
        of ask.0;

    HistoryPage(i64, i64) => Page<Watched>, Some(Topic::History), |ask, yoru| plain(yoru.history(ask.0, ask.1));

    TimeWatched => WatchTime, Some(Topic::Stats), |ask, yoru| plain(yoru.watch_time()), { every!(5 * MINUTE); };

    Statistics => Stats, Some(Topic::Stats), |ask, yoru| plain(yoru.stats());

    HiddenShows => Vec<Hidden>, Some(Topic::Hidden), |ask, yoru| plain(yoru.hidden());

    HomePicks(Picks) => Vec<Card>, Some(Topic::Home), |ask, yoru| match ask.0 {
        Picks::ForYou => yoru.picked_for_you(),
        Picks::Sequels => yoru.sequels(),
    }, {
        fresh!(freshness::HOME_PICKS);

        fn kept(&self) -> Option<Kept<Vec<Card>>> {
            let name = match self.0 {
                Picks::ForYou => "for-you",
                Picks::Sequels => "sequels",
            };
            Some(Kept { name: name.into(), route: Route::to(format!("/api/home/{name}")), read: listed })
        }
    };

    DiscoverRow(String, i64) => Discover, Some(Topic::Discover), |ask, yoru| yoru.discover(&ask.0, 0, ask.1), {
        fresh!(freshness::DISCOVER);

        fn kept(&self) -> Option<Kept<Discover>> {
            let route = Route::to("/api/discover").text("sort", &self.0).number("perPage", self.1);
            Some(Kept { name: format!("discover-{}-{}", self.0, self.1), route, read: whole })
        }
    };

    WeekAhead(Week, i64) => Schedule, Some(Topic::Schedule), |ask, yoru| yoru.schedule(&back_from(&ask.0, ask.1)), {
        fresh!(freshness::SCHEDULE);

        fn again(&self, _: Option<&Schedule>, at: &Moment) -> Option<Duration> {
            Some(freshness::SCHEDULE.min(until_midnight(at.now, self.0.minutes_east)))
        }
    };

    JustAired(i64, i64) => Schedule, Some(Topic::Aired), |ask, yoru| yoru.schedule(&lately(ask.0, ask.1)), {
        fresh!(freshness::SCHEDULE);

        fn again(&self, got: Option<&Schedule>, _: &Moment) -> Option<Duration> {
            Some(freshness::aired(got.is_some_and(|week| week.partial)))
        }
    };

    AlertShows => Alerts, Some(Topic::AlertShows), |ask, yoru| plain(yoru.alerts()), {
        fn again(&self, got: Option<&Alerts>, at: &Moment) -> Option<Duration> {
            let got = got?;
            if got.airing_due {
                return Some(JUST_AIRED);
            }
            soonest(got.shows.iter().map(|show| show.next_airing_at), at.now)
        }
    };

    NewestNotes => Notes, Some(Topic::Notes), |ask, yoru| plain(yoru.notes(30, false)), {
        fn fed(&self) -> bool {
            true
        }
    };

    OlderNotes(i64) => Notes, Some(Topic::Notes), |ask, yoru| plain(yoru.notes(ask.0, false)), {
        every!(JUST_AIRED);
    };

    DownloadsNow => Traffic, Some(Topic::Downloads), |ask, yoru| {
        let (downloads, queue) = (Arc::new(yoru.downloads()?), Arc::new(yoru.queue()?));
        plain(Ok(Traffic { downloads, queue }))
    }, {
        fn fed(&self) -> bool {
            true
        }
    };

    EpisodeFacts => std::collections::BTreeMap<String, ShowFacts>, Some(Topic::DownloadEpisodes),
        |ask, yoru| plain(yoru.episode_facts()), { fresh!(10 * SECOND); every!(MINUTE); };

    HeldReleases => Vec<Held>, Some(Topic::HeldReleases), |ask, yoru| plain(yoru.held_releases()), {
        fresh!(Duration::ZERO);
        every!(freshness::HELD_RELEASES);
    };

    DriveSpace => Cache, Some(Topic::Cache), |ask, yoru| plain(yoru.cache()), {
        fresh!(Duration::ZERO);
        every!(freshness::CACHE);
    };

    DriveFull(i64) => Full, Some(Topic::Cache), |ask, yoru| plain(yoru.drive_full(ask.0)), of ask.0, {
        every!(freshness::CACHE);
    };

    BetterCopies(i64) => Vec<Better>, Some(Topic::BetterCopies), |ask, yoru| plain(yoru.better_copies(ask.0)), {
        fresh!(freshness::BETTER_COPIES);
    };

    FilesInside(String) => Vec<Inside>, Some(Topic::Downloads), |ask, yoru| plain(yoru.download_files(&ask.0));

    BrowsePage(Wanted, i64, i64) => Found, Some(Topic::Browse), |ask, yoru| yoru.browse(&ask.0, ask.1, ask.2), {
        rest!(HOUR);
    };

    BrowseCount(Wanted) => Count, Some(Topic::Browse), |ask, yoru| plain(yoru.browse_count(&ask.0)), {
        fresh!(30 * MINUTE);

        fn again(&self, got: Option<&Count>, at: &Moment) -> Option<Duration> {
            (got.is_none() && at.failed <= COUNTING_TRIES).then_some(5 * SECOND)
        }
    };

    StudiosNamed(String) => Vec<Studio>, None, |ask, yoru| plain(yoru.studios(&ask.0)), { fresh!(HOUR); };

    FilterChoices => Filters, None, |ask, yoru| yoru.filters(), {
        fn fresh(&self, got: &Filters) -> Duration {
            freshness::filters(got.partial)
        }

        fn again(&self, got: Option<&Filters>, _: &Moment) -> Option<Duration> {
            got?.partial.then_some(MINUTE)
        }
    };

    SearchEverything(String, i64) => Vec<Media>, Some(Topic::Search), |ask, yoru| yoru.search(&ask.0, ask.1);

    SearchMine(String, i64) => Vec<Shelved>, Some(Topic::Search), |ask, yoru| plain(yoru.search_mine(&ask.0, ask.1)), {
        fresh!(JUST_AIRED);
    };

    CatalogueSize => Corpus, None, |ask, yoru| plain(yoru.corpus());

    PersonOf(i64) => Person, Some(Topic::Person), |ask, yoru| yoru.person(ask.0), { fresh!(12 * HOUR); };

    CharacterOf(i64) => CharacterPage, Some(Topic::Character), |ask, yoru| yoru.character(ask.0), {
        fresh!(12 * HOUR);
    };

    AccountList => Vec<Account>, Some(Topic::Accounts), |ask, yoru| plain(yoru.accounts()), {
        every!(freshness::ACCOUNTS);
    };

    MyProfile => Profile, Some(Topic::Accounts), |ask, yoru| plain(yoru.profile()), {
        fresh!(10 * MINUTE);

        fn kept(&self) -> Option<Kept<Profile>> {
            Some(Kept { name: "profile".into(), route: Route::to("/api/profile"), read: whole })
        }
    };

    LocalFolders => Local, Some(Topic::Local), |ask, yoru| plain(yoru.local()), {
        fn again(&self, got: Option<&Local>, _: &Moment) -> Option<Duration> {
            let got = got?;
            let scanning = got.scanning.then_some(freshness::SCANNING);
            scanning.or(got.titles_pending.then_some(10 * SECOND))
        }
    };

    LocalFiles(i64, LocalKind, i64, i64) => Page<LocalFile>, Some(Topic::Local),
        |ask, yoru| plain(yoru.local_files(ask.0, ask.1, ask.2, ask.3));

    SkipTimes(i64, i64, i64) => Skips, Some(Topic::Skips),
        |ask, yoru| plain(yoru.skips(ask.0, ask.1, ask.2 as f64)), of ask.0, {
        fresh!(HOUR);

        fn again(&self, got: Option<&Skips>, _: &Moment) -> Option<Duration> {
            let got = got?;
            got.finding.then_some(5 * SECOND).or(got.later.then_some(MINUTE))
        }
    };

    SkipFinderNow => SkipFinder, None, |ask, yoru| plain(yoru.skip_finder()), {
        fn fresh(&self, got: &SkipFinder) -> Duration {
            if got.available { 10 * MINUTE } else { Duration::ZERO }
        }
    };

    ReleasesFor(i64, i64, i64, Option<Audio>, Search) => Releases, None,
        |ask, yoru| plain(yoru.releases(ask.0, ask.1, ask.2, ask.3, &ask.4)), of ask.0, {
        fresh!(Duration::MAX);
        rest!(Duration::ZERO);
    };

    UpdateNow => Update, Some(Topic::Update), |ask, yoru| plain(yoru.once().update()), {
        fn again(&self, got: Option<&Update>, _: &Moment) -> Option<Duration> {
            let Some(got) = got else { return Some(JUST_AIRED) };
            (!got.fixed).then(|| freshness::update(got))
        }
    };

    UpdatedSince => Since, None, |ask, yoru| plain(yoru.updated_since()), { fresh!(5 * MINUTE); };

    SetupNow => Setup, None, |ask, yoru| plain(yoru.setup()), {
        fresh!(JUST_AIRED);

        fn again(&self, got: Option<&Setup>, _: &Moment) -> Option<Duration> {
            got?.progress.iter().any(|part| installing(part.stage)).then_some(SECOND)
        }
    };

    SmoothNow => Smooth, None, |ask, yoru| plain(yoru.smooth()), {
        fresh!(Duration::ZERO);

        fn again(&self, got: Option<&Smooth>, _: &Moment) -> Option<Duration> {
            let got = got?;
            let moving = got.progress.as_ref().is_some_and(|part| installing(part.stage));
            moving.then_some(SECOND).or((!got.ready).then_some(5 * SECOND))
        }
    };

    JobList => Vec<ServerJob>, None, |ask, yoru| plain(yoru.jobs()), { every!(freshness::JOBS); };

    ActivityNow => Activity, None, |ask, yoru| plain(yoru.activity()), {
        fresh!(Duration::ZERO);
        every!(5 * SECOND);
    };

    StartupNow => Startup, None, |ask, yoru| plain(yoru.startup());

    AccessNow => Access, None, |ask, yoru| plain(yoru.access()), {
        every!(15 * SECOND);
    };

    DeviceList => Devices, Some(Topic::Devices), |ask, yoru| plain(yoru.devices()), {
        fresh!(Duration::ZERO);

        fn again(&self, got: Option<&Devices>, _: &Moment) -> Option<Duration> {
            (got?.mode != Approval::Never).then_some(freshness::DEVICES)
        }
    };

    HttpsNow => Https, None, |ask, yoru| plain(yoru.https()), {
        fresh!(Duration::ZERO);

        fn again(&self, got: Option<&Https>, _: &Moment) -> Option<Duration> {
            let got = got?;
            match got.state {
                HttpsState::Working => Some(3 * SECOND),
                HttpsState::Error => Some(10 * SECOND),
                HttpsState::Ready => Some(if got.at_home.is_none() { 10 * SECOND } else { MINUTE }),
                _ => None,
            }
        }
    };

    FirewallNow => Firewall, None, |ask, yoru| plain(yoru.once().firewall());

    PeersFirewallNow => PeersFirewall, None, |ask, yoru| plain(yoru.peers_firewall());

    AdapterList => Adapters, None, |ask, yoru| plain(yoru.adapters()), {
        fn again(&self, got: Option<&Adapters>, _: &Moment) -> Option<Duration> {
            got.map(|got| if got.network.waiting { SECOND } else { 5 * SECOND })
        }
    };

    SiteList => Sites, None, |ask, yoru| plain(yoru.sites());

    SubtitleKeySet => bool, None, |ask, yoru| plain(yoru.jimaku_key_set());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rank {
    Change,
    First,
    Later,
}

const WAITING: u8 = 0;
const RUNNING: u8 = 1;
const LEFT: u8 = 2;
const DONE: u8 = 3;

type Work = Box<dyn FnOnce() + Send>;

struct Job {
    line: Option<&'static str>,
    seat: Arc<AtomicU8>,
    changes: bool,
    work: Work,
}

#[derive(Default)]
struct Yard {
    changes: VecDeque<Job>,
    first: VecDeque<Job>,
    later: VecDeque<Job>,
    lines: HashSet<&'static str>,
    changing: usize,
    reading: usize,
    left: usize,
    threads: usize,
    idle: usize,
    closed: bool,
}

#[derive(Default)]
struct Gate {
    yard: Mutex<Yard>,
    came: Condvar,
    quiet: Condvar,
}

#[derive(Default)]
pub struct Pool(Arc<Gate>);

pub struct Ticket {
    gate: Arc<Gate>,
    seat: Arc<AtomicU8>,
}

impl Yard {
    fn next(&mut self) -> Option<Job> {
        let free = |job: &Job| job.line.is_none_or(|line| !self.lines.contains(line));
        if let Some(at) = self.changes.iter().position(free) {
            let job = self.changes.remove(at)?;
            self.lines.extend(job.line);
            self.changing += 1;
            return Some(job);
        }
        if self.room() == 0 {
            return None;
        }
        let job = self.first.pop_front().or_else(|| self.later.pop_front())?;
        self.reading += 1;
        Some(job)
    }

    fn done(&mut self, line: Option<&'static str>, changes: bool, left: bool) {
        if let Some(line) = line {
            self.lines.remove(line);
        }
        if changes {
            self.changing -= 1;
        } else if left {
            self.left -= 1;
        } else {
            self.reading -= 1;
        }
    }

    fn room(&self) -> usize {
        READS.saturating_sub(self.reading).min(OPEN_READS.saturating_sub(self.reading + self.left))
    }

    fn ready(&self) -> usize {
        self.changes.len() + self.room().min(self.first.len() + self.later.len())
    }
}

impl Gate {
    fn yard(&self) -> MutexGuard<'_, Yard> {
        self.yard.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn call(self: &Arc<Self>, yard: &mut Yard) {
        if yard.ready() > yard.idle && yard.threads < THREADS {
            let gate = self.clone();
            let begun = std::thread::Builder::new().name("asking".into()).spawn(move || gate.serve());
            yard.threads += usize::from(begun.is_ok());
        }
        self.came.notify_one();
    }

    fn serve(self: Arc<Self>) {
        let mut yard = self.yard();
        loop {
            if let Some(job) = yard.next() {
                job.seat.store(RUNNING, Ordering::Relaxed);
                drop(yard);
                let Job { line, seat, changes, work } = job;
                let _ = catch_unwind(AssertUnwindSafe(work));
                yard = self.yard();
                yard.done(line, changes, seat.swap(DONE, Ordering::Relaxed) == LEFT);
                self.quiet.notify_all();
                continue;
            }
            if yard.closed {
                break;
            }
            yard.idle += 1;
            let (woken, waited) = self.came.wait_timeout(yard, IDLE).unwrap_or_else(PoisonError::into_inner);
            yard = woken;
            yard.idle -= 1;
            if waited.timed_out() && yard.ready() == 0 {
                break;
            }
        }
        yard.threads -= 1;
    }
}

impl Pool {
    pub fn ask(&self, rank: Rank, line: Option<&'static str>, work: impl FnOnce() + Send + 'static) -> Ticket {
        let seat = Arc::new(AtomicU8::new(WAITING));
        let job = Job { line, seat: seat.clone(), changes: rank == Rank::Change, work: Box::new(work) };
        let mut yard = self.0.yard();
        match rank {
            Rank::Change => yard.changes.push_back(job),
            Rank::First => yard.first.push_back(job),
            Rank::Later => yard.later.push_back(job),
        }
        self.0.call(&mut yard);
        drop(yard);
        Ticket { gate: self.0.clone(), seat }
    }

    pub fn finish_changes(&self, most: Duration) -> bool {
        let busy = |yard: &mut Yard| yard.changing > 0 || !yard.changes.is_empty();
        let waited = self.0.quiet.wait_timeout_while(self.0.yard(), most, busy);
        !waited.unwrap_or_else(PoisonError::into_inner).1.timed_out()
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        let mut yard = self.0.yard();
        yard.closed = true;
        yard.first.clear();
        yard.later.clear();
        self.0.came.notify_all();
    }
}

impl Ticket {
    pub fn waiting(&self) -> bool {
        self.seat.load(Ordering::Relaxed) == WAITING
    }

    pub fn cancel(&self) -> bool {
        let mut yard = self.gate.yard();
        if self.seat.load(Ordering::Relaxed) != WAITING {
            return false;
        }
        self.seat.store(DONE, Ordering::Relaxed);
        yard.first.retain(|job| !Arc::ptr_eq(&job.seat, &self.seat));
        yard.later.retain(|job| !Arc::ptr_eq(&job.seat, &self.seat));
        true
    }

    pub fn give_seat(&self) -> bool {
        let mut yard = self.gate.yard();
        if self.seat.load(Ordering::Relaxed) == RUNNING {
            self.seat.store(LEFT, Ordering::Relaxed);
            yard.reading -= 1;
            yard.left += 1;
            self.gate.call(&mut yard);
        }
        self.seat.load(Ordering::Relaxed) != WAITING
    }
}

#[derive(Serialize, Deserialize)]
struct Leaf {
    form: u32,
    place: String,
    at: i64,
    told: Value,
}

pub struct Disk {
    folder: PathBuf,
    place: String,
    written: Mutex<HashMap<String, u64>>,
}

impl Disk {
    pub fn open(folder: &Path, place: &str) -> Self {
        let _ = std::fs::create_dir_all(folder);
        Self { folder: folder.to_path_buf(), place: place.to_string(), written: Mutex::default() }
    }

    fn file(&self, name: &str) -> PathBuf {
        let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(60).collect();
        self.folder.join(format!("{}.json", safe.to_ascii_lowercase()))
    }

    fn leaf(&self, name: &str) -> Option<Leaf> {
        let file = self.file(name);
        let size = std::fs::metadata(&file).ok()?.len();
        if size > LARGEST_LEAF as u64 {
            return None;
        }
        let leaf: Leaf = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
        let age = now_seconds().saturating_sub(leaf.at);
        (leaf.form == FORM && leaf.place == self.place && age < OLDEST_LEAF).then_some(leaf)
    }

    pub fn read<T>(&self, kept: &Kept<T>) -> Option<T> {
        (kept.read)(&self.leaf(&kept.name)?.told).ok()
    }

    pub fn write(&self, name: &str, told: Value) {
        let mut mark = DefaultHasher::new();
        told.to_string().hash(&mut mark);
        let mark = mark.finish();
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if written.get(name) == Some(&mark) {
            return;
        }
        let leaf = Leaf { form: FORM, place: self.place.clone(), at: now_seconds(), told };
        let Ok(text) = serde_json::to_vec(&leaf) else { return };
        let file = self.file(name);
        if text.len() > LARGEST_LEAF {
            let _ = std::fs::remove_file(&file);
            return;
        }
        let part = file.with_extension("part");
        if std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, &file)).is_ok() {
            written.insert(name.to_string(), mark);
        }
    }
}

pub fn fetch<A: Ask>(ask: &A, yoru: &Client, disk: Option<&Disk>, tell: impl FnOnce(Reply<Answer<A::Got>>)) {
    let (Some(kept), Some(disk)) = (ask.kept(), disk) else { return tell(ask.load(yoru)) };
    let Answer { value: told, saved, refreshing, live } = match yoru.look::<Value>(&kept.route) {
        Ok(answer) => answer,
        Err(fault) => return tell(Err(fault)),
    };
    match (kept.read)(&told) {
        Ok(value) => {
            tell(Ok(Answer { value, saved, refreshing, live }));
            disk.write(&kept.name, told);
        }
        Err(err) => tell(Err(Fault::unreadable(kept.route.as_ref(), &err))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn midnight_is_local() {
        assert_eq!(until_midnight(0, 0).as_secs(), 86_402);
        assert_eq!(until_midnight(0, 60).as_secs(), 82_802);
        assert_eq!(until_midnight(0, -60).as_secs(), 3602);
    }

    #[test]
    fn changes_pass_reads_and_keep_their_order() {
        let pool = Pool::default();
        let (tell, told) = mpsc::channel();
        let (open, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        for _ in 0..READS {
            let gate = gate.clone();
            pool.ask(Rank::First, None, move || gate.lock().unwrap().recv().unwrap_or_default());
        }
        let read = tell.clone();
        pool.ask(Rank::Later, None, move || read.send("read").unwrap());
        for word in ["one", "two", "three"] {
            let tell = tell.clone();
            pool.ask(Rank::Change, Some("list"), move || {
                std::thread::sleep(Duration::from_millis(if word == "one" { 60 } else { 1 }));
                tell.send(word).unwrap();
            });
        }
        assert!(pool.finish_changes(Duration::from_secs(5)));
        assert_eq!(told.try_iter().collect::<Vec<_>>(), ["one", "two", "three"]);
        drop(open);
        assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok("read"));
    }

    #[test]
    fn work_left_before_it_began_never_runs_and_a_left_seat_is_free() {
        let pool = Pool::default();
        let (tell, told) = mpsc::channel();
        let (open, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let slow: Vec<Ticket> = (0..READS)
            .map(|_| {
                let gate = gate.clone();
                pool.ask(Rank::First, None, move || gate.lock().unwrap().recv().unwrap_or_default())
            })
            .collect();
        while pool.0.yard().reading < READS {
            std::thread::yield_now();
        }
        let gone = tell.clone();
        assert!(pool.ask(Rank::First, None, move || gone.send("gone").unwrap()).cancel());
        pool.ask(Rank::First, None, move || tell.send("here").unwrap());
        assert!(told.recv_timeout(Duration::from_millis(100)).is_err());
        assert!(!slow[0].cancel());
        slow[0].give_seat();
        slow[0].give_seat();
        assert!(pool.0.yard().reading >= READS - 1);
        assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok("here"));
        drop(open);
    }

    #[test]
    fn a_broken_job_does_not_stop_the_others() {
        let pool = Pool::default();
        let (tell, told) = mpsc::channel();
        for _ in 0..READS * 2 {
            pool.ask(Rank::First, None, || std::panic::resume_unwind(Box::new("broken")));
        }
        pool.ask(Rank::First, None, move || tell.send(()).unwrap());
        assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok(()));
    }

    #[test]
    fn broken_foreign_and_old_leaves_are_not_read() {
        let folder = std::env::temp_dir().join(format!("yoru-leaves-{}", std::process::id()));
        let disk = Disk::open(&folder, "http://here");
        let kept = LibraryCounts.kept().unwrap();
        assert!(disk.read(&kept).is_none());
        disk.write(&kept.name, serde_json::json!({ "total": 4 }));
        assert_eq!(disk.read(&kept).unwrap().total, 4);
        assert!(Disk::open(&folder, "http://there").read(&kept).is_none());
        let file = disk.file(&kept.name);
        let good = std::fs::read_to_string(&file).unwrap();
        let (other_form, wrong_kind) = (good.replace("\"form\":1", "\"form\":0"), good.replace(":4", ":\"x\""));
        for bad in ["", "{", "[]", "{\"form\":1}", &other_form, &wrong_kind] {
            std::fs::write(&file, bad).unwrap();
            assert!(disk.read(&kept).is_none(), "{bad}");
        }
        let told = serde_json::json!({ "total": 4 });
        let old = Leaf { form: FORM, place: "http://here".into(), at: now_seconds() - OLDEST_LEAF, told };
        std::fs::write(&file, serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(disk.read(&kept).is_none());
        assert!(disk.file("../../up/Next one").ends_with("upnextone.json"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_week_back_is_counted_in_days_when_the_clocks_change() {
        let zone = TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        let just_after_midnight = zone.to_timestamp(jiff::civil::date(2027, 3, 29).at(0, 30, 0, 0)).unwrap();
        let then = days_ago(&zone, just_after_midnight.as_second(), 1);
        let then = zone.to_datetime(Timestamp::from_second(then).unwrap());
        assert_eq!(then, jiff::civil::date(2027, 3, 28).at(0, 30, 0, 0));
    }
}
