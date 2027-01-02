pub mod converted;
mod held;
mod onto;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{AnyWindowHandle, App, Bounds, Context, EventEmitter, Global, Pixels, SharedString, Window};

use self::converted::{Line, SERVED};
use self::onto::Onto;
pub use self::onto::{ORIGINAL, still_on};
use super::device;
use super::errands::{Errands, away};
use super::facts::{self, Facts, Told};
use super::link::{self, Fail, Opening, Smaller, Way};
use super::panels::desk::QUALITY;
use super::wires::OWN_FILE;
use crate::nav;
use crate::rules::activity::{self, SpeedUnit};
use crate::rules::options::{self, AwayCard, AwayWords, Crossed, Net, Sitting, Streaming};
use crate::rules::skipping::{self, Choice, Skipper};
use crate::rules::watching::{
    self, Ahead, Around, By, Ended, Habits, Progress, Refused, Sleep, Unattended, has_arrived, loaded_again,
};
use crate::server::episodes::{Audio, Skip, Skips};
use crate::server::live::{Stale, Topic};
use crate::server::relay;
use crate::server::settings::Prefs;
use crate::server::stream::{Health, Loaded, Stream};
use crate::server::tv::{self, Tv};
use crate::server::watch::{Arrived, Media, Opened};
use crate::server::watching::{LookedAgain, Outside, Session, Stage as Finding};
use crate::server::{Client, Fault, Raw, Reply, Trouble};
use crate::state::fetching::{AccessNow, AfterEpisode, EpisodeList, PrefsOf, SeasonsOf, ShowPage, SkipTimes};
use crate::state::places::Watch as Place;
use crate::state::saved::{self, Held};
use crate::state::store::{Change, Look, Watch, here, make_old, watch};
use crate::state::undo;
use crate::system::shell;
use crate::video::files::Script;
use crate::video::{
    LastPicture, Own, Screen, Source, Stage, Status, SubtitleLook, Voice, Wanted, Wish, WithDub, give_japanese_font,
    preview, sharper, smooth, titles_for, voice, wants_japanese_font,
};

const PREVIEW_ROOM: (u32, u32) = (640, 480);
pub const RING_AFTER: i64 = 500;
const LAST_STAYS: i64 = 15_000;
const REASON_AFTER: i64 = 5000;
const HEARD_UNSEEN: f64 = 1.;
const LATE: i64 = 13;
const FAST: f64 = 2.;
const LEAST_RESUME: f64 = 1.;
const RESUMED_FOR: i64 = 5000;
const OUTSIDE_EVERY: i64 = 5000;
const REOPEN_EVERY: i64 = 5000;
const NEVER: i64 = i64::MAX;
const CUT_BACK: f64 = 5.;
const LAST_ERRANDS: Duration = Duration::from_secs(20);
const QUIT_WAIT: Duration = Duration::from_secs(3);
const THIN: f64 = 15.;
const THIN_END: f64 = 2.;
const ON_MOBILE: &str = "yoru.mobileData";
const ON_MOBILE_NOW: &str = "Now on mobile data";
const AWAY_NOW: &str = "Now away from home";
const TITLES_SOON: i64 = 10_000;
const TITLES_GROW: i64 = 30_000;
const TITLES_LATE: &str = "Couldn't load the subtitles. Still trying.";
const LEAST_LEFT: f64 = 120.;
const USUAL_MINUTES: i64 = 24;
const SWITCHING: &str = "Switching quality";
const TO_ORIGINAL: &str = "Back to original";
const NOT_SMALLER: &str = "The Yoru PC couldn't make a smaller stream. This is the original.";
const PICTURES_GONE: &str = "These subtitles are pictures. They only show at Original quality.";
const PICTURES_STAY: &str = "The connection is slow. These subtitles only show at Original quality, so it stays there.";

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Address { title: SharedString, url: String },
    Episode(Place),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Settings,
    Finding,
    Loading,
    Ready,
    Outside(Outside),
    Tv(Box<Tv>),
    Refused(Box<Fault>),
    Broken { words: SharedString, cause: SharedString },
}

impl Step {
    pub fn has_card(&self) -> bool {
        matches!(self, Self::Broken { .. } | Self::Refused(_) | Self::Outside(_) | Self::Tv(_))
    }
}

pub enum Said {
    Opened,
    Ended,
    Notice(SharedString),
    Sought(f64),
    Paused,
    SteppedOut,
    SteppedIn,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Room {
    pub on: bool,
    pub host: bool,
    pub leads: bool,
}

impl Room {
    pub fn guest(self) -> bool {
        self.on && !self.host
    }

    pub fn follows(self) -> bool {
        self.on && !self.leads
    }
}

#[derive(Default)]
struct Evening {
    sleep: Sleep,
    alone: Unattended,
}

impl Global for Evening {}

struct Follow {
    page: Watch<ShowPage>,
    list: Watch<EpisodeList>,
    seasons: Watch<SeasonsOf>,
    after: Watch<AfterEpisode>,
    prefs: Watch<PrefsOf>,
    later: Option<Watch<EpisodeList>>,
    skips: Option<Watch<SkipTimes>>,
    access: Option<Watch<AccessNow>>,
}

#[derive(Default)]
struct Quality {
    word: String,
    sitting: Option<Sitting>,
    asking: Option<(AwayCard, f64, bool)>,
    stopped: bool,
    told: bool,
    line: Line,
    lowered: Option<&'static str>,
    lowerings: u32,
    tell: Option<&'static str>,
    keep: bool,
    pictures_told: bool,
    sound: Option<(i64, i32)>,
    titles: Option<Option<i32>>,
    fonts: Option<Arc<Vec<u8>>>,
    inside: Vec<i64>,
}

#[derive(Clone, Copy)]
struct Due {
    titles: i64,
    finding: i64,
    health: i64,
    loaded: i64,
    again: i64,
    reopen: i64,
}

struct Run {
    step: Step,
    begun: i64,
    loading_since: i64,
    waiting_since: Option<i64>,
    ready_at: Option<i64>,
    finding: Finding,
    session: Option<Session>,
    opened: Option<Opened>,
    asked: Option<String>,
    made: Option<Arc<Stream>>,
    titles: Option<i32>,
    cut_at: Option<f64>,
    fonts_asked: bool,
    measuring: bool,
    still: bool,
    health: Option<Health>,
    loaded: Option<Loaded>,
    parts: preview::Arrived,
    again: Option<LookedAgain>,
    progress: Progress,
    skipper: Skipper,
    marking: bool,
    ended: Option<Ended>,
    dismissed: bool,
    media: Option<Media>,
    delay_kept: bool,
    described: bool,
    raw: bool,
    audio: Option<Audio>,
    heard: Option<Audio>,
    outside: bool,
    asks_outside: bool,
    arrival: &'static str,
    wants_play: bool,
    slept: bool,
    settled: bool,
    titles_picked: bool,
    ticket: String,
    titles_told: bool,
    start_at: f64,
    from: Option<f64>,
    downloading: bool,
    held: Option<Arc<Held>>,
    gone: Arc<AtomicBool>,
    due: Due,
}

pub struct Core {
    what: What,
    turn: u64,
    run: Run,
    screen: Option<(Screen, AnyWindowHandle)>,
    last: Option<(LastPicture, AnyWindowHandle)>,
    before: Status,
    from: Option<Source>,
    follow: Option<Follow>,
    onto: Option<Onto>,
    turns: Option<Option<Onto>>,
    stopping: Option<(String, Arc<AtomicBool>)>,
    lasts: Option<((i64, i64), f64)>,
    seen: Option<Told>,
    facts: Arc<Facts>,
    errands: Errands,
    tell: UnboundedSender<Kept>,
    yoru: Client,
    yoru_gone: bool,
    room: Room,
    pub friends: usize,
    volume: f32,
    muted: bool,
    speed: f64,
    fast: bool,
    pull: f64,
    tune: voice::Settings,
    motion: smooth::Wish,
    sharper: sharper::Wish,
    brighter: bool,
    fill: bool,
    soften: bool,
    scripts: Vec<Own>,
    quality: Quality,
    delay: f64,
    file: String,
    let_go: Option<((i64, i64), String)>,
    status: Status,
    lively: bool,
    was: Still,
    picks_kept: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Start {
    carried: bool,
    arrival: Option<&'static str>,
    from: Option<f64>,
}

struct Kept {
    show: i64,
    episode: i64,
    last: bool,
    reply: Result<bool, Fault>,
}

impl Kept {
    fn settle(self, cx: &mut App) {
        let of_show = Stale::show(self.show, &[Topic::Show, Topic::Episodes]);
        match self.reply {
            Ok(true) => make_old(Stale::after_list_change().and(of_show), cx),
            Ok(false) if self.last => {
                make_old(Stale::of(&[Topic::Continue, Topic::History, Topic::UpNext]).and(of_show), cx)
            }
            Ok(false) => {}
            Err(fault) => {
                if let Some(words) = watching::place_not_saved(&fault) {
                    undo::warn(words, None, cx);
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Still {
    playing: bool,
    waiting: bool,
    ended: bool,
    skip: Option<(u64, u64)>,
    count: Option<i64>,
    second: i64,
    place: i64,
    read_to: i64,
    offered: bool,
    resumed: bool,
    trouble: bool,
}

impl EventEmitter<Said> for Core {}

pub fn clock() -> i64 {
    static BEGUN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    BEGUN.get_or_init(Instant::now).elapsed().as_millis() as i64
}

fn unix_millis() -> i64 {
    crate::server::now_millis()
}

pub fn loudness(volume: f32, muted: bool) -> f32 {
    if muted || crate::hidden() { 0. } else { volume }
}

fn live_place(settled: bool, start: f64, seconds: f64, ended: bool) -> Option<f64> {
    let live = if settled { watching::resume_from(0., Some(seconds), ended) } else { start };
    (live > 0.).then_some(live)
}

fn raw(track: i32) -> i32 {
    if track < OWN_FILE { SERVED + track } else { track }
}

fn languages_wanted(chosen: Option<Vec<String>>) -> Vec<String> {
    chosen.filter(|chosen| !chosen.is_empty()).unwrap_or_else(|| vec!["en".to_string()])
}

fn ticket() -> String {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:x}-{:x}-{:x}", now.as_nanos(), std::process::id(), LAST.fetch_add(1, Ordering::Relaxed))
}

pub fn titles_from(prefs: Option<&Prefs>) -> (Vec<String>, WithDub) {
    let languages = languages_wanted(prefs.map(|prefs| prefs.list("subtitle.languages")));
    let with_dub = match prefs.map(|prefs| prefs.word("subtitle.with_dub")) {
        Some("off") => WithDub::Off,
        Some("same") => WithDub::Same,
        _ => WithDub::Signs,
    };
    (languages, with_dub)
}

impl Run {
    fn new(place: Option<&Place>, now: i64) -> Self {
        let (show, episode) = place.map_or((0, 0), |place| (place.show, place.episode));
        Self {
            step: Step::Settings,
            begun: now,
            loading_since: now,
            waiting_since: None,
            ready_at: None,
            finding: Finding::default(),
            session: None,
            opened: None,
            asked: None,
            made: None,
            titles: None,
            fonts_asked: false,
            measuring: false,
            still: false,
            health: None,
            loaded: None,
            parts: preview::Arrived::Unknown,
            again: None,
            progress: Progress::new(show, episode, 0., now),
            skipper: Skipper::default(),
            marking: false,
            ended: None,
            dismissed: false,
            media: None,
            delay_kept: false,
            described: false,
            raw: false,
            audio: None,
            heard: None,
            outside: false,
            asks_outside: true,
            arrival: "open",
            wants_play: false,
            slept: false,
            cut_at: None,
            settled: false,
            titles_picked: false,
            ticket: String::new(),
            titles_told: false,
            start_at: 0.,
            from: None,
            downloading: false,
            held: None,
            gone: Arc::new(AtomicBool::new(false)),
            due: Due { titles: NEVER, finding: now, health: NEVER, loaded: NEVER, again: NEVER, reopen: NEVER },
        }
    }
}

impl Core {
    pub fn new(what: What, cx: &mut Context<Self>) -> Self {
        let yoru = here(cx).read(cx).yoru().clone();
        let (tell, mut told) = unbounded();
        cx.spawn(async move |core, cx| {
            while let Some(news) = told.next().await {
                let _ = core.update(cx, |core, _| core.hear(&news));
                cx.update(|cx| news.settle(cx));
            }
        })
        .detach();
        cx.on_app_quit(|core, cx| {
            core.leave(cx);
            core.errands.finish(QUIT_WAIT);
            async {}
        })
        .detach();
        cx.on_release(|core, cx| {
            core.leaves_tv(cx);
            core.leave(cx);
        })
        .detach();
        let (volume, muted, speed) = device::sound(cx);
        let mut core = Self {
            what: what.clone(),
            turn: 0,
            run: Run::new(None, clock()),
            screen: None,
            last: None,
            before: Status::default(),
            from: None,
            follow: None,
            onto: None,
            turns: None,
            stopping: None,
            lasts: None,
            seen: None,
            facts: Arc::new(Facts::default()),
            errands: Errands::new(yoru.clone()),
            tell,
            yoru,
            yoru_gone: false,
            room: Room::default(),
            friends: 0,
            volume,
            muted,
            speed,
            fast: false,
            pull: 1.,
            tune: voice::Settings::default(),
            motion: smooth::Wish::default(),
            sharper: sharper::Wish::default(),
            brighter: false,
            fill: false,
            soften: false,
            scripts: Vec::new(),
            quality: Quality::default(),
            delay: 0.,
            file: String::new(),
            let_go: None,
            status: Status::default(),
            lively: true,
            was: Still::default(),
            picks_kept: false,
        };
        core.begin(what, Start::default(), cx);
        core
    }

    fn begin(&mut self, what: What, start: Start, cx: &mut Context<Self>) {
        self.turn += 1;
        let at = |what: &What| match what {
            What::Episode(place) => Some((place.show, place.episode)),
            What::Address { .. } => None,
        };
        if at(&self.what) != at(&what) {
            self.scripts.clear();
        }
        self.what = what.clone();
        let audio = self.run.audio.filter(|_| self.room.on);
        self.lets_go_of_tv();
        self.run = Run::new(self.place(), clock());
        self.joins_tv(cx);
        (self.run.wants_play, self.run.audio, self.run.from) = (start.carried, audio, start.from);
        self.run.arrival = start.arrival.unwrap_or(self.run.arrival);
        self.status = Status::default();
        let (word, sitting) = (std::mem::take(&mut self.quality.word), self.quality.sitting);
        self.quality = Quality { word, sitting, ..Quality::default() };
        self.delay = 0.;
        self.file.clear();
        self.fast = false;
        self.yoru_gone = false;
        match what {
            What::Address { title, url } => {
                self.follow = None;
                self.facts = Arc::new(Facts { title, ..Facts::default() });
                self.show(url, 0., cx);
            }
            What::Episode(place) => {
                let same = self.follow.as_ref().is_some_and(|follow| follow.page.ask(cx).0 == place.show);
                let later = if same { self.follow.take().and_then(|follow| follow.later) } else { None };
                self.follow = Some(Follow {
                    page: watch(ShowPage(place.show), cx),
                    list: watch(EpisodeList(place.show), cx),
                    seasons: watch(SeasonsOf(place.show), cx),
                    after: watch(AfterEpisode(place.show, place.episode), cx),
                    prefs: watch(PrefsOf(place.show), cx),
                    later,
                    skips: None,
                    access: (!self.yoru.is_here()).then(|| watch(AccessNow, cx)),
                });
                self.seen = None;
                self.settle_facts(cx);
                self.find(cx);
            }
        }
        cx.notify();
    }

    pub fn open(&mut self, place: Place, cx: &mut Context<Self>) {
        if self.place() == Some(&place) {
            return;
        }
        let again = self.place().is_some_and(|at| (at.show, at.episode) == (place.show, place.episode));
        let carried = self.moving() || again && self.run.wants_play;
        let from = self.live_place().filter(|_| again);
        self.go(place, Start { carried, from, ..Start::default() }, cx);
    }

    fn live_place(&self) -> Option<f64> {
        let status = self.status();
        if let Some(tv) = self.tv() {
            return (tv.phase != tv::Phase::Ended && status.seconds > 0.).then_some(status.seconds);
        }
        let ended = status.ended || self.run.ended.is_some();
        live_place(self.run.settled, self.run.from.unwrap_or(self.run.start_at), status.seconds, ended)
    }

    fn go(&mut self, place: Place, start: Start, cx: &mut Context<Self>) {
        self.leave(cx);
        self.begin(What::Episode(place.clone()), start, cx);
        nav::yoru(cx).update(cx, |yoru, cx| {
            yoru.desk.play_next(place);
            cx.notify();
        });
    }

    pub fn go_from(&mut self, place: Place, from: f64, cx: &mut Context<Self>) {
        let carried = self.moving();
        self.go(place, Start { carried, from: (from > 0.).then_some(from), ..Start::default() }, cx);
    }

    fn leave(&mut self, cx: &mut App) {
        self.run.gone.store(true, Ordering::Release);
        let ticket = std::mem::take(&mut self.run.ticket);
        if self.run.step == Step::Finding && !ticket.is_empty() {
            let yoru = self.yoru.clone();
            drop(away("leaving the start", move || drop(yoru.leave_play(&ticket))));
        }
        self.settle_votes(true);
        if let Some(held) = &self.run.held
            && let Some(live) = self.live_skips(cx).filter(|live| !live.finding)
        {
            saved::keep_skips(held.stored.key(), &live.ranges, cx);
        }
        if let Some(at) = self.run.progress.left(!self.status.playing) {
            self.report(at, true, cx);
        }
        if let Some(opened) = self.run.opened.take().filter(|opened| !opened.id.is_empty()) {
            self.errands.run(move |yoru| drop(yoru.close_stream(&opened.id)));
        }
        self.drop_screen(cx);
        self.drop_last(cx);
        self.from = None;
    }

    fn rest(&mut self, place: Option<&Place>) -> Option<(LastPicture, AnyWindowHandle)> {
        let same = |to: &Place| self.place().is_some_and(|at| (at.show, at.episode) == (to.show, to.episode));
        if !place.is_none_or(same) {
            return None;
        }
        if self.run.step != Step::Ready {
            return self.last.take();
        }
        self.screen.take().map(|(screen, window)| (screen.rest(), window))
    }

    fn drop_last(&mut self, cx: &mut App) {
        let Some((last, window)) = self.last.take() else { return };
        cx.defer(move |cx| {
            let removed = window.update(cx, |_, window, _| last.remove(window));
            if let Ok(Err(error)) = removed {
                eprintln!("removing the last picture: {error:#}");
            }
        });
    }

    pub fn keeps_last(&self) -> bool {
        self.last.is_some()
    }

    fn settle_last(&mut self, cx: &mut Context<Self>) {
        let opens = matches!(self.run.step, Step::Settings | Step::Finding | Step::Loading);
        if self.last.is_some() && (!opens || self.waited_here() >= LAST_STAYS) {
            self.drop_last(cx);
            cx.notify();
        }
    }

    fn drop_screen(&mut self, cx: &mut App) {
        let Some((screen, window)) = self.screen.take() else { return };
        cx.defer(move |cx| {
            let removed = window.update(cx, |_, window, _| screen.remove(window));
            if let Ok(Err(error)) = removed {
                eprintln!("removing the video layer: {error:#}");
            }
        });
    }

    fn titles_wanted(&self, cx: &App) -> (Vec<String>, WithDub) {
        titles_from(self.prefs(cx).as_deref())
    }

    pub fn made(&self) -> Option<&Stream> {
        self.run.made.as_deref()
    }

    pub fn asked(&self) -> &str {
        self.run.asked.as_deref().unwrap_or_default()
    }

    pub fn titles(&self) -> Option<i32> {
        if let Some((titles, _)) = self.picked_on_tv() {
            return titles;
        }
        if self.run.made.is_some() { self.run.titles } else { self.status().titles }
    }

    pub fn pick_titles(&mut self, track: Option<i32>, cx: &mut Context<Self>) {
        if self.titles_on_tv(track, cx) {
            return;
        }
        self.run.titles_picked = true;
        self.quality.titles = Some(track);
        if self.run.made.is_some() {
            self.show_titles(track, cx);
        } else {
            self.with_screen(|screen| screen.set_titles(track));
        }
    }

    pub fn pick_sound(&mut self, track: i32, cx: &mut Context<Self>) {
        if self.sound_on_tv(track, cx) {
            return;
        }
        let made = self.run.made.clone();
        let at = match &made {
            Some(made) => made.audio.iter().position(|sound| sound.index == i64::from(track)),
            None => {
                let status = self.status();
                status.tracks.iter().filter(|sound| converted::is_sound(sound)).position(|sound| sound.index == track)
            }
        };
        let at = at.and_then(|at| i64::try_from(at).ok());
        self.quality.sound = at.map(|at| (at, track));
        match made {
            None => self.with_screen(|screen| screen.set_sound(track)),
            Some(made) if at.is_some_and(|at| at != made.audio_track) => self.open_here_again(cx),
            Some(_) => {}
        }
    }

    fn show_titles(&mut self, track: Option<i32>, cx: &mut Context<Self>) {
        self.run.titles = track;
        self.with_screen(|screen| screen.set_titles(track.map(raw)));
        self.load_titles(cx);
    }

    fn best_titles(&self, made: &Stream, cx: &App) -> Option<i32> {
        let (languages, with_dub) = self.titles_wanted(cx);
        let best = converted::best(made, &languages, with_dub).filter(|track| !track.pictures)?;
        i32::try_from(best.index).ok()
    }

    fn begin_titles(&mut self, cx: &mut Context<Self>) {
        self.run.titles_picked |= self.quality.titles.is_some();
        let Some(made) = self.run.made.clone() else { return };
        let served = converted::words(&made);
        let fits = |track: i32| track >= OWN_FILE || served.iter().any(|known| known.id == track);
        let picked = self.quality.titles.filter(|titles| titles.is_none_or(fits));
        self.run.titles = picked.unwrap_or_else(|| self.best_titles(&made, cx));
        self.load_titles(cx);
    }

    fn load_titles(&mut self, cx: &mut Context<Self>) {
        let (Some(made), Some(track)) = (self.run.made.clone(), self.run.titles) else { return };
        let served = made.subtitles.iter().find(|served| !served.pictures && served.index == i64::from(track));
        let Some(url) = served.map(|served| served.url.clone()) else { return };
        if let Some(held) = self.run.held.clone() {
            return self.read_held_titles(&held, track, url, cx);
        }
        let at = if self.run.settled { self.status.seconds } else { self.starts_at() };
        let whole = made.complete || self.run.health.as_ref().is_some_and(|health| health.complete);
        let fonts = self.quality.fonts.clone().unwrap_or_default();
        let read = move |yoru: &Client| {
            let script = converted::script(yoru, &url, at)?;
            Ok(script.map(|script| converted::with_fonts(script, &fonts)))
        };
        self.poll(read, move |core, script, cx| core.heard_titles(track, script, whole, cx), cx);
        if self.quality.fonts.is_some() || std::mem::replace(&mut self.run.fonts_asked, true) {
            return;
        }
        let (id, gone) = (made.id.clone(), self.run.gone.clone());
        let then = |core: &mut Self, fonts: Option<Vec<u8>>, cx: &mut Context<Self>| {
            if let Some(fonts) = fonts {
                core.quality.fonts = Some(Arc::new(fonts));
                core.load_titles(cx);
            }
        };
        self.poll(move |yoru| converted::fonts(yoru, &id, &gone, &|| ()), then, cx);
    }

    fn heard_titles(&mut self, track: i32, told: Reply<Option<Script>>, whole: bool, cx: &mut Context<Self>) {
        if self.run.titles != Some(track) {
            return;
        }
        let refused = told.as_ref().is_err_and(|fault| !fault.away());
        if refused && !std::mem::replace(&mut self.run.titles_told, true) {
            cx.emit(Said::Notice(TITLES_LATE.into()));
        }
        let script = told.ok().flatten();
        self.run.due.titles = match (&script, whole) {
            (None, _) => clock() + TITLES_SOON,
            (Some(_), false) => clock() + TITLES_GROW,
            (Some(_), true) => NEVER,
        };
        if let Some(script) = script {
            self.add_script(Own { track: raw(track), script: Arc::new(script) });
            self.with_screen(|screen| screen.set_titles(Some(raw(track))));
        }
    }

    pub fn away(&self, cx: &App) -> bool {
        let access = self.follow.as_ref().and_then(|follow| follow.access.as_ref());
        access.is_some_and(|access| access.data(cx).is_none_or(|access| access.away))
    }

    fn streaming(&self, cx: &App) -> Streaming {
        let net = Net { alone: self.yoru.is_here(), away: self.away(cx), mobile: shell::on_mobile() };
        if net.alone && net.mobile != Some(true) {
            return Streaming::default();
        }
        let device = device::of(cx);
        let words = [QUALITY, ON_MOBILE].map(|key| (key.to_string(), device.word(key)));
        let kept: BTreeMap<String, String> = words.into_iter().filter(|(_, word)| !word.is_empty()).collect();
        let facts = options::Facts { device: Some(&kept), ..options::Facts::default() };
        let lowered = self.quality.lowered.filter(|_| !self.quality.keep);
        options::streaming(&facts, net, self.quality.sitting, lowered)
    }

    pub fn asks(&self) -> bool {
        self.quality.asking.is_some()
    }

    pub fn question(&mut self, cx: &App) -> Option<AwayWords> {
        let net = Net { alone: self.yoru.is_here(), away: true, mobile: shell::on_mobile() };
        let (card, size, shown) = self.quality.asking.as_mut()?;
        if std::mem::replace(shown, true) {
            return None;
        }
        let page = self.follow.as_ref().and_then(|follow| follow.page.data(cx));
        let minutes = page.and_then(|page| page.facts.minutes).filter(|minutes| *minutes > 0).unwrap_or(USUAL_MINUTES);
        Some(options::away_words(*card, net, *size, minutes as f64 * 60.))
    }

    pub fn sit(&mut self, sitting: Sitting, cx: &mut Context<Self>) {
        (self.quality.sitting, self.quality.asking) = (Some(sitting), None);
        if std::mem::take(&mut self.quality.stopped) {
            if self.room.on {
                cx.emit(Said::SteppedIn);
            } else {
                self.set_playing(true, cx);
            }
        }
        cx.notify();
    }

    pub fn waits_for_wifi(&self) -> bool {
        self.quality.stopped
    }

    pub fn not_now(&mut self, cx: &mut Context<Self>) -> bool {
        let leaves = self.asks() && !self.quality.stopped;
        if self.quality.stopped {
            self.quality.asking = None;
            cx.notify();
        }
        leaves
    }

    fn ask_on_wifi(&mut self) {
        if self.quality.asking.is_none() {
            let size = self.session().map_or(0., |session| session.size as f64);
            self.quality.asking = Some((AwayCard::WifiOnly, size, false));
        }
    }

    fn watch_network(&mut self, status: &Status, cx: &mut Context<Self>) {
        if self.run.step == Step::Settings && self.asks() && self.streaming(cx).card.is_none() {
            self.quality.asking = None;
            return cx.notify();
        }
        let here = self.yoru.is_here();
        let whole = here && self.run.loaded.as_ref().is_some_and(|loaded| loaded.complete);
        let over = status.ended || self.run.ended.is_some();
        if self.run.step != Step::Ready || self.place().is_none() || self.run.held.is_some() || whole || over {
            return;
        }
        let net = Net { alone: here, away: self.away(cx), mobile: shell::on_mobile() };
        match options::crossed(&self.streaming(cx), net, self.quality.stopped, self.quality.told) {
            Crossed::Nothing => {}
            Crossed::Back => {
                self.quality.told = false;
                undo::withdraw(ON_MOBILE, cx);
                if std::mem::take(&mut self.quality.stopped) {
                    self.quality.asking = None;
                    cx.emit(Said::SteppedIn);
                }
                cx.notify();
            }
            Crossed::Stops => {
                let played = self.plays();
                self.quality.stopped = true;
                if played {
                    self.set_playing(false, cx);
                }
                if self.room.on {
                    cx.emit(Said::SteppedOut);
                }
                if played || self.room.on {
                    self.ask_on_wifi();
                }
                cx.notify();
            }
            Crossed::Goes { smaller } => {
                self.quality.told = true;
                let now = if net.mobile == Some(true) { ON_MOBILE_NOW } else { AWAY_NOW };
                if smaller {
                    let core = cx.weak_entity();
                    let sit = move |cx: &mut App| {
                        core.update(cx, |core, cx| core.sit(Sitting::Saver, cx)).ok();
                    };
                    undo::suggest_for(ON_MOBILE, now, "Data saver", sit, cx);
                } else {
                    cx.emit(Said::Notice(now.into()));
                }
            }
        }
    }

    fn keep_original(&mut self, cx: &mut Context<Self>) {
        (self.quality.lowered, self.quality.keep) = (None, true);
        cx.notify();
    }

    pub fn plays_saved(&self) -> bool {
        self.run.held.is_some()
    }

    pub fn open_here_again(&mut self, cx: &mut Context<Self>) {
        let playing = self.moving();
        self.restart(None, move |run| run.still = !playing, playing, cx);
    }

    fn measures(&self, status: &Status) -> (i64, f64, bool) {
        if let Some(made) = self.made().filter(|_| !self.plays_saved()) {
            let heard = usize::try_from(made.audio_track).ok().and_then(|at| made.audio.get(at));
            let height = made.video.as_ref().map_or(0, |video| video.height);
            return (height, made.duration, heard.is_some_and(|sound| sound.codec == "flac"));
        }
        let height = status.tracks.iter().map(|track| i64::from(track.size.1)).max().unwrap_or_default();
        let heard = status.tracks.iter().find(|track| Some(track.index) == status.picked.1);
        (height, status.length, heard.is_some_and(|sound| sound.codec == "flac"))
    }

    fn bitrate(&self, length: f64) -> f64 {
        let size = self.session().map_or(0, |session| session.size);
        if length > 0. { size as f64 * 8. / length } else { 0. }
    }

    fn line_is_to_blame(&self) -> bool {
        let fits = |health: &Health| {
            let arrives = health.complete || !health.slow;
            arrives && (self.run.made.is_none() || health.speed <= 0. || health.speed >= 1.)
        };
        !self.yoru_gone && self.run.health.as_ref().is_some_and(fits)
    }

    fn watch_line(&mut self, status: &Status, now: i64, cx: &mut Context<Self>) {
        let live = matches!(self.run.step, Step::Loading | Step::Ready) && self.run.ended.is_none() && !status.ended;
        let waits = self.quality.stopped || self.run.opened.is_none();
        if self.yoru.is_here() || self.place().is_none() || self.run.held.is_some() || !live || waits {
            return;
        }
        let word = device::of(cx).word(QUALITY);
        if self.quality.word != word {
            self.quality.word = word;
            (self.quality.lowered, self.quality.tell) = (None, None);
            (self.quality.lowerings, self.quality.keep) = (0, false);
        }
        if self.streaming(cx).step != self.run.asked {
            return self.open_here_again(cx);
        }
        let waiting = self.run.step == Step::Loading || status.waiting && self.run.wants_play;
        self.quality.line.read(status.read_to, now);
        if self.quality.line.is_slow(waiting, status.playing, status.seconds, now) {
            if self.line_is_to_blame() {
                self.lower(status, cx);
            }
        } else if status.playing && !self.room.on && status.length - status.seconds > LEAST_LEFT {
            self.look_up(status, cx);
        }
    }

    fn video_rate(&self, length: f64) -> f64 {
        let asked = self.run.asked.as_deref().filter(|_| self.run.made.is_some());
        asked.map_or(self.bitrate(length), options::step_rate)
    }

    pub fn network(&self, length: f64) -> Option<f64> {
        let far = !self.yoru.is_here() && self.run.held.is_none();
        let rate = Some(self.video_rate(length)).filter(|rate| far && *rate > 0.)?;
        self.quality.line.pace().filter(|pace| *pace > 0.).map(|pace| pace * rate / 1e6)
    }

    fn lower(&mut self, status: &Status, cx: &mut Context<Self>) {
        let auto = matches!(self.quality.word.as_str(), "" | "auto");
        let refused = self.run.asked.is_some() && self.run.made.is_none();
        if !auto || refused || self.quality.keep || !self.away(cx) {
            return;
        }
        let (height, length, lossless) = self.measures(status);
        let bitrate = if lossless { 0. } else { self.bitrate(length) };
        let asked = self.run.asked.as_deref();
        let now = self.video_rate(length);
        let line = self.quality.line.pace().filter(|_| now > 0.).map(|pace| pace * now);
        let Some(step) = options::lower_step(asked, height, bitrate, line) else { return };
        let shown = status.tracks.iter().find(|track| Some(track.index) == status.titles);
        if self.run.made.is_none() && shown.is_some_and(converted::is_pictures) {
            if !std::mem::replace(&mut self.quality.pictures_told, true) {
                cx.emit(Said::Notice(PICTURES_STAY.into()));
            }
            return;
        }
        (self.quality.lowered, self.quality.tell) = (Some(step), Some(step));
        self.quality.lowerings += 1;
        cx.emit(Said::Notice(SWITCHING.into()));
    }

    fn look_up(&mut self, status: &Status, cx: &mut Context<Self>) {
        let ready = self.quality.line.is_steady(self.quality.lowerings) && !self.run.measuring;
        let Some(made) = self.run.made.clone().filter(|_| ready && self.quality.lowered.is_some()) else { return };
        self.run.measuring = true;
        let at = status.seconds;
        self.poll(move |yoru| converted::line_speed(yoru, &made.playlist, at), Self::heard_line, cx);
    }

    fn heard_line(&mut self, speed: Option<f64>, cx: &mut Context<Self>) {
        self.run.measuring = false;
        self.quality.line.measured(self.quality.lowerings);
        let (Some(speed), Some(step)) = (speed, self.quality.lowered) else { return };
        let (height, length, _) = self.measures(&self.status());
        if let Some(higher) = options::higher_step(step, height, self.bitrate(length), speed) {
            self.quality.lowered = Some(higher).filter(|higher| *higher != "original");
            cx.notify();
        }
    }

    fn say_quality(&mut self, cx: &mut Context<Self>) {
        let told = self.quality.tell.take();
        let Some(made) = self.run.made.clone() else {
            if self.run.asked.is_some() {
                cx.emit(Said::Notice(NOT_SMALLER.into()));
            }
            return;
        };
        let (languages, with_dub) = self.titles_wanted(cx);
        let pictures = converted::best(&made, &languages, with_dub).is_some_and(|track| track.pictures);
        if pictures && self.run.titles.is_none() && !self.run.titles_picked {
            cx.emit(Said::Notice(PICTURES_GONE.into()));
        }
        if let Some(step) = told {
            let core = cx.weak_entity();
            let back = move |cx: &mut App| {
                core.update(cx, |core, cx| core.keep_original(cx)).ok();
            };
            undo::suggest(format!("{step}p: the connection couldn't keep up"), TO_ORIGINAL, back, cx);
        }
    }

    fn follow_subtitles(&mut self, cx: &mut Context<Self>) {
        self.wish_changed(cx);
        if let Some(made) = self.run.made.clone() {
            let best = self.best_titles(&made, cx);
            if !self.run.titles_picked && best != self.run.titles {
                self.show_titles(best, cx);
            }
            return;
        }
        let (languages, with_dub) = self.titles_wanted(cx);
        let Some(from) = &mut self.from else { return };
        let wanted = Wanted { languages, with_dub, voice: from.wanted.voice };
        if wanted == from.wanted {
            return;
        }
        from.wanted = wanted.clone();
        let status = self.status();
        if self.run.titles_picked || status.tracks.is_empty() {
            return;
        }
        let titles = titles_for(&status.tracks, status.picked.1, &wanted);
        if titles != status.titles
            && let Some(screen) = self.screen()
        {
            screen.set_titles(titles);
        }
    }

    fn show(&mut self, url: String, at: f64, cx: &mut Context<Self>) {
        let (languages, with_dub) = self.titles_wanted(cx);
        let voice = match self.chosen_audio(cx) {
            Audio::Sub => Voice::Sub,
            Audio::Dub => Voice::Dub,
            _ => Voice::Either,
        };
        self.drop_screen(cx);
        let made = self.run.made.is_some() && !self.plays_saved();
        let headers = link::for_film(self.yoru.place(), &url, made);
        let (url, headers) = relay::through(&self.yoru, url, headers);
        self.from = Some(Source {
            url,
            headers,
            volume: loudness(self.volume, self.muted),
            wanted: Wanted { languages, with_dub, voice },
        });
        self.run.step = Step::Loading;
        self.run.loading_since = clock();
        self.run.start_at = at;
        cx.notify();
    }

    pub fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = window.window_handle();
        let mut chosen = None;
        if self.screen.as_ref().is_some_and(|(_, shown_in)| *shown_in != handle) {
            let status = self.status();
            chosen = status.picked.1.map(|sound| (sound, status.titles));
            self.run.start_at = status.seconds;
            self.run.wants_play = status.playing;
            self.drop_screen(cx);
        }
        let Some(from) = self.from.clone().filter(|_| self.screen.is_none()) else { return };
        if self.last.as_ref().is_some_and(|(_, shown_in)| *shown_in != handle) {
            self.drop_last(cx);
        }
        match Screen::new(window, from) {
            Ok(screen) => {
                screen.set_wish(self.wish(cx));
                screen.set_delay(self.delay);
                screen.set_tune(voice::Settings { speed: self.running_speed(), ..self.tune });
                screen.set_motion(smooth::Wish { speed: self.running_speed(), ..self.motion });
                screen.set_sharper(self.sharper);
                screen.set_brighter(self.brighter);
                screen.set_fill(self.fill);
                screen.set_soften(self.soften);
                if !self.scripts.is_empty() {
                    screen.set_own(self.scripts.clone());
                }
                if let Some((sound, titles)) = chosen {
                    screen.set_sound(sound);
                    screen.set_titles(titles);
                } else if self.run.made.is_some() {
                    screen.set_titles(self.run.titles.map(raw));
                } else {
                    if let Some((_, sound)) = self.quality.sound {
                        screen.set_sound(sound);
                    }
                    if let Some(titles) = self.quality.titles {
                        screen.set_titles(titles);
                    }
                }
                if self.run.start_at > 0. {
                    screen.seek(self.run.start_at);
                }
                screen.set_playing(self.run.wants_play);
                self.screen = Some((screen, handle));
            }
            Err(error) => {
                self.from = None;
                self.broken("This video can't be shown.", &format!("{error:#}"), cx);
            }
        }
        cx.notify();
    }

    pub fn attached(&self, window: &Window) -> bool {
        let here = window.window_handle();
        self.from.is_none() || self.screen.as_ref().is_some_and(|(_, shown_in)| *shown_in == here)
    }

    pub fn lay(&mut self, bounds: Bounds<Pixels>, covered: f32, moving: bool, window: &Window, cx: &mut Context<Self>) {
        let scale = window.scale_factor();
        let room = bounds.to_device_pixels(scale);
        if self.last.as_ref().is_some_and(|(last, _)| !last.fits(room)) {
            self.drop_last(cx);
            cx.notify();
        }
        let Some((screen, _)) = &self.screen else { return };
        #[cfg(target_os = "linux")]
        screen.follow(window, cx);
        if let Err(error) = screen.place(room, (covered * scale).round() as u32, moving) {
            let error = format!("{error:#}");
            self.broken("This video can't be shown.", &error, cx);
        }
    }

    fn broken(&mut self, words: &str, cause: &str, cx: &mut Context<Self>) {
        self.run.step = Step::Broken { words: words.to_string().into(), cause: cause.to_string().into() };
        cx.notify();
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        let Some(place) = self.place().cloned() else { return };
        let alone = saved::cut_off(cx);
        let held = if alone || self.takes_saved() { self.find_held(cx) } else { None };
        let Some(prefs) = self.prefs(cx).or_else(|| held.as_ref().map(|held| held.prefs.clone())) else { return };
        let access = self.follow.as_ref().and_then(|follow| follow.access.as_ref());
        let asks = self.asks() || access.is_some_and(|access| matches!(access.look(cx), Look::Loading));
        if asks && held.is_none() {
            return;
        }
        if !alone && self.goes_to_tv(&place) {
            return self.put_on_tv(&place, cx);
        }
        let habits = Habits::read(&prefs);
        let sleep = cx.default_global::<Evening>();
        let waits = sleep.sleep.holds_start(self.run.wants_play, &sleep.alone);
        let opens = watching::opens_playing(habits.start_playing, self.run.wants_play, false) && !self.run.still;
        self.run.wants_play = opens && !waits && !self.room.follows();
        self.run.slept = opens && waits;
        if let Some(held) = held {
            if alone || self.run.from.is_some() {
                return self.play_held(held, cx);
            }
            return self.play_held_from_newest(held, cx);
        }
        self.run.step = Step::Finding;
        self.run.outside = self.run.asks_outside
            && !self.room.on
            && place.room.is_none()
            && matches!(prefs.word("playback.player"), "mpv" | "vlc")
            && self.yoru.is_here();
        self.ask_play(place, None, cx);
        cx.notify();
    }

    fn ask_play(&mut self, place: Place, media: Option<Media>, cx: &mut Context<Self>) {
        let streaming = self.streaming(cx);
        if media.is_none() {
            self.run.heard = Some(self.chosen_audio(cx));
            self.run.asked = streaming.step;
        }
        let at = if self.run.settled { self.status.seconds } else { self.run.from.unwrap_or_default() };
        let (voice, track) = (self.chosen_audio(cx), self.quality.sound.map(|(at, _)| at));
        let way = Way {
            smaller: self.run.asked.clone().map(|step| Smaller { step, voice, track, at }),
            asks: streaming.card.is_some() && !self.run.settled && !self.quality.told,
            alone: self.yoru.is_here(),
            show: place.show,
            episode: place.episode,
            release: place.release,
            audio: self.run.audio,
            raw: self.run.raw,
            outside: self.run.outside,
            arrival: if media.is_none() { self.run.arrival } else { "" },
            ticket: ticket(),
            media,
        };
        self.run.ticket = way.ticket.clone();
        let (yoru, gone, waits) = (self.yoru.clone(), self.run.gone.clone(), self.errands.done());
        let told = away("player start", move || {
            let _ = waits.recv_timeout(LAST_ERRANDS);
            link::start(&yoru, &way, &gone)
        });
        let turn = self.turn;
        cx.spawn(async move |core, cx| {
            let Ok(reply) = told.await else { return };
            let _ = core.update(cx, |core, cx| {
                if core.turn == turn {
                    core.found(reply, cx);
                }
            });
        })
        .detach();
    }

    fn found(&mut self, reply: link::Started, cx: &mut Context<Self>) {
        let away = matches!(&reply, Err(Fail::Play(fault) | Fail::Open(fault)) if fault.away());
        if self.run.held.is_some() || away && self.play_saved(cx) {
            return;
        }
        let resuming = self.run.settled;
        let (session, opening) = match reply {
            Ok(found) => found,
            Err(_) if resuming => {
                self.run.due.reopen = clock() + REOPEN_EVERY;
                return;
            }
            Err(Fail::Left) => return,
            Err(Fail::Play(fault)) => {
                let words = Box::new(fault);
                self.run.due.again = clock() + watching::LOOK_AGAIN_EVERY.as_millis() as i64;
                self.run.step = Step::Refused(words);
                cx.notify();
                return;
            }
            Err(Fail::Open(fault)) => {
                let words = fault.words.clone();
                return self.broken(&words, &fault.cause, cx);
            }
        };
        if let Some((spot, hash)) = self.let_go.take()
            && self.place().is_some_and(|place| (place.show, place.episode) == spot)
            && session.info_hash.eq_ignore_ascii_case(&hash)
        {
            cx.emit(Said::Notice(watching::SAME_RELEASE.into()));
        }
        let (mut opened, made) = match opening {
            Opening::Original(opened) => (opened, None),
            Opening::Converted(opened, made) => (opened, Some(made)),
            Opening::Asks => {
                self.quality.stopped = false;
                self.quality.asking = self.streaming(cx).card.map(|card| (card, session.size as f64, false));
                (self.run.step, self.run.arrival) = (Step::Settings, "");
                cx.notify();
                return;
            }
            Opening::Outside => {
                self.run.step = Step::Outside(Outside { running: true, ..Outside::default() });
                self.run.session = Some(session);
                self.run.from = None;
                self.run.due.again = clock();
                cx.notify();
                return;
            }
        };
        let url = if opened.path.is_empty() { opened.url.clone() } else { opened.path.clone() };
        let now = clock();
        self.run.due.health = now + (opened.beat.max(5) * 1000) as i64;
        self.run.due.loaded = now;
        if opened.complete {
            self.run.parts = preview::Arrived::Whole;
            self.run.loaded = Some(Loaded { complete: true, ranges: Vec::new() });
            self.run.due.loaded = NEVER;
        }
        let file = facts::file_of(&session);
        let another = self.file != file;
        let stopped = matches!(self.run.step, Step::Broken { .. }) || self.screen().and_then(Screen::trouble).is_some();
        let stuck = resuming && stopped;
        let fresh = !resuming || stuck || another || self.run.made.is_some() != made.is_some();
        let start = self.run.from.take().unwrap_or(session.start_at);
        let start = if resuming && fresh { self.status.seconds } else { start };
        let picks_kept = std::mem::take(&mut self.picks_kept);
        if another {
            if !picks_kept {
                (self.quality.sound, self.quality.titles) = (None, None);
            }
            self.quality.fonts = None;
            self.quality.inside.clear();
            self.run.fonts_asked = false;
        }
        if another || made.is_none() {
            self.scripts.retain(|own| !(SERVED..OWN_FILE).contains(&own.track));
        }
        if made.is_some() {
            opened.episodes = self.quality.inside.clone();
        } else {
            self.quality.inside = opened.episodes.clone();
        }
        self.run.made = made;
        if another {
            let kept = self.kept_delay(&session.title, cx).filter(|kept| *kept != 0.);
            if !picks_kept {
                self.delay = kept.unwrap_or_default();
            }
            self.run.delay_kept = kept == Some(self.delay);
            self.file = file;
        }
        self.run.session = Some(session);
        self.run.opened = Some(opened);
        self.yoru_gone = false;
        self.run.due.reopen = NEVER;
        if !fresh {
            let (url, _) = relay::through(&self.yoru, url, String::new());
            if let Some((screen, _)) = &self.screen {
                screen.renew(url.clone());
            }
            if let Some(from) = &mut self.from {
                from.url = url;
            }
        } else {
            if resuming {
                self.run.wants_play = if stuck { self.run.wants_play } else { self.status.playing };
                (self.run.settled, self.run.described) = (false, false);
            }
            let place = self.place().map_or((0, 0), |place| (place.show, place.episode));
            self.run.progress = Progress::new(place.0, place.1, start, now);
            self.show(url, start, cx);
            self.begin_titles(cx);
        }
        cx.notify();
    }

    pub fn place(&self) -> Option<&Place> {
        match &self.what {
            What::Episode(place) => Some(place),
            What::Address { .. } => None,
        }
    }

    pub fn step(&self) -> &Step {
        &self.run.step
    }

    pub fn status(&self) -> Status {
        if let Some(status) = self.tv_status() {
            return status;
        }
        self.screen.as_ref().map(|(screen, _)| screen.status()).unwrap_or_default()
    }

    pub fn screen(&self) -> Option<&Screen> {
        self.screen.as_ref().map(|(screen, _)| screen)
    }

    pub fn facts(&self) -> &Arc<Facts> {
        &self.facts
    }

    pub fn session(&self) -> Option<&Session> {
        self.run.session.as_ref()
    }

    pub fn opened(&self) -> Option<&Opened> {
        self.run.opened.as_ref()
    }

    pub fn described(&self) -> Option<&str> {
        self.run.opened.as_ref().filter(|_| self.run.described).map(|opened| opened.id.as_str())
    }

    pub fn film(&self) -> Option<preview::Episode> {
        let opened = self.run.opened.as_ref().filter(|_| self.run.made.is_none() || self.plays_saved())?;
        let path = (opened.complete && !opened.path.is_empty()).then(|| opened.path.clone().into());
        let headers = link::for_film(self.yoru.place(), &opened.url, false);
        let (url, headers) = relay::through(&self.yoru, opened.url.clone(), headers);
        Some(preview::Episode { url, headers, path, room: PREVIEW_ROOM })
    }

    pub fn parts(&self) -> &preview::Arrived {
        &self.run.parts
    }

    pub fn loaded(&self) -> Option<&Loaded> {
        self.run.loaded.as_ref()
    }

    pub fn room(&self) -> Room {
        self.room
    }

    pub fn forget_room(&mut self) {
        if let What::Episode(place) = &mut self.what {
            place.room = None;
        }
    }

    pub fn set_room(&mut self, room: Room, cx: &mut Context<Self>) {
        (self.room, self.pull) = (room, 1.);
        self.retune();
        cx.notify();
    }

    pub fn prefs(&self, cx: &App) -> Option<Arc<Prefs>> {
        let own = self.follow.as_ref()?.prefs.data(cx);
        own.or_else(|| self.run.held.as_ref().map(|held| held.prefs.clone()))
    }

    pub fn habits(&self, cx: &App) -> Habits {
        self.prefs(cx).map(|prefs| Habits::read(&prefs)).unwrap_or_default()
    }

    pub fn skip_choice(&self, cx: &App) -> Choice {
        self.prefs(cx).map(|prefs| Choice::read(&prefs)).unwrap_or_default()
    }

    pub fn skips(&self, cx: &App) -> Option<Arc<Skips>> {
        let held = self.run.held.as_ref().map(|held| held.skips.clone());
        self.live_skips(cx).filter(|live| held.is_none() || !live.finding).or(held)
    }

    fn live_skips(&self, cx: &App) -> Option<Arc<Skips>> {
        self.follow.as_ref()?.skips.as_ref()?.data(cx)
    }

    pub fn volume(&self) -> (f32, bool) {
        if let Some(volume) = self.tv_volume() {
            return (volume, volume <= 0.);
        }
        (self.volume, self.muted)
    }

    pub fn delay(&self) -> f64 {
        self.picked_on_tv().map_or(self.delay, |(_, delay)| delay)
    }

    pub fn told_delay(&mut self) -> Option<f64> {
        std::mem::take(&mut self.run.delay_kept).then_some(self.delay)
    }

    pub fn speed(&self) -> f64 {
        if self.room.on { 1. } else { self.speed }
    }

    pub fn running_speed(&self) -> f64 {
        match self.room.on {
            true => self.pull,
            false if self.fast => FAST,
            false => self.speed,
        }
    }

    pub fn set_pull(&mut self, pull: f64) {
        self.pull = if pull.is_finite() { pull.clamp(0.5, FAST) } else { 1. };
        self.retune();
    }

    fn retune(&self) {
        let speed = self.running_speed();
        self.with_screen(|screen| {
            screen.set_tune(voice::Settings { speed, ..self.tune });
            screen.set_motion(smooth::Wish { speed, ..self.motion });
        });
    }

    pub fn set_speed(&mut self, speed: f64, cx: &mut Context<Self>) {
        if self.speed != speed {
            self.speed = speed;
            self.retune();
            cx.notify();
        }
    }

    pub fn can_go_fast(&self) -> bool {
        self.status().playing && !self.room.on && self.tv().is_none()
    }

    pub fn set_fast(&mut self, fast: bool) -> bool {
        let runs = !fast || self.can_go_fast();
        if runs && self.fast != fast {
            self.fast = fast;
            self.retune();
        }
        runs
    }

    pub fn set_tune(&mut self, tune: voice::Settings, motion: smooth::Wish) {
        if (self.tune, self.motion) != (tune, motion) {
            (self.tune, self.motion) = (tune, motion);
            self.retune();
        }
    }

    pub fn set_sharper(&mut self, wish: sharper::Wish) {
        if self.sharper != wish {
            self.sharper = wish;
            self.with_screen(|screen| screen.set_sharper(wish));
        }
    }

    pub fn set_brighter(&mut self, on: bool) {
        if self.brighter != on {
            self.brighter = on;
            self.with_screen(|screen| screen.set_brighter(on));
        }
    }

    pub fn set_picture(&mut self, fill: bool, soften: bool) {
        if (self.fill, self.soften) != (fill, soften) {
            (self.fill, self.soften) = (fill, soften);
            self.with_screen(|screen| {
                screen.set_fill(fill);
                screen.set_soften(soften);
            });
        }
    }

    pub fn chosen_audio(&self, cx: &App) -> Audio {
        let usual = || self.prefs(cx).map_or(Audio::Either, |prefs| Audio::from(prefs.word("audio.prefer")));
        self.run.audio.unwrap_or_else(usual)
    }

    pub fn add_script(&mut self, own: Own) {
        self.scripts.retain(|known| known.track != own.track);
        self.scripts.push(own);
        self.with_screen(|screen| screen.set_own(self.scripts.clone()));
    }

    pub fn sleep(&self, cx: &App) -> Sleep {
        cx.try_global::<Evening>().map(|evening| evening.sleep).unwrap_or_default()
    }

    pub fn marking(&self) -> bool {
        self.run.marking
    }

    pub fn yoru_gone(&self) -> bool {
        self.yoru_gone
    }

    pub fn set_lively(&mut self, lively: bool) {
        self.lively = lively;
    }

    pub fn moving(&self) -> bool {
        let status = self.status();
        status.playing || status.ended || self.run.wants_play && !self.run.settled
    }

    pub fn goes_on(&self) -> bool {
        let stuck = matches!(self.run.step, Step::Broken { .. } | Step::Refused(_));
        self.moving() && !stuck && (!self.status().ended || self.ended())
    }

    pub fn by_hand(&self) -> bool {
        self.session().is_some_and(|session| session.picked)
            || self.place().is_some_and(|place| !place.release.is_empty())
    }

    pub fn waited_here(&self) -> i64 {
        clock() - self.run.begun
    }

    pub fn seconds_here(&self) -> i64 {
        self.waited_here() / 1000
    }

    pub fn wants_play(&self) -> bool {
        self.run.wants_play
    }

    pub fn plays(&self) -> bool {
        if let Some(tv) = self.tv() {
            return tv.phase.lives() && tv.phase != tv::Phase::Paused;
        }
        if self.screen.is_some() && !self.switching() { self.status().playing } else { self.run.wants_play }
    }

    pub fn switching(&self) -> bool {
        self.run.step != Step::Ready && self.keeps_last() && self.before.length > 0.
    }

    pub fn seen(&self) -> Status {
        if self.switching() { Status { playing: self.run.wants_play, ..self.before.clone() } } else { self.status() }
    }

    pub fn slept(&self) -> bool {
        self.run.slept && self.run.step == Step::Ready && self.run.ended.is_none() && !self.status().playing
    }

    pub fn next_is_here(&self, cx: &App) -> bool {
        let around = Around { sleep: Sleep::Off, ..self.around(true, false, cx) };
        let ready = |ahead: &Ahead| {
            let card = ahead.card(watching::Spoilers::default(), &around, false);
            ahead.goal().is_some() && card.is_some_and(|card| card.play.is_some() && card.notes.is_empty())
        };
        self.with_ahead(cx, ready).unwrap_or(false)
    }

    pub fn starting(&self, cx: &App) -> Option<watching::Starting> {
        let episode = if self.facts.shown > 0 { self.facts.shown } else { self.place()?.episode };
        match &self.run.step {
            Step::Settings | Step::Finding => {
                let so_far = activity::size(self.run.finding.bytes);
                Some(watching::Starting::finding(&self.run.finding, false, episode, &so_far, self.seconds_here()))
            }
            Step::Loading => {
                let seconds = (clock() - self.run.loading_since) / 1000;
                Some(watching::Starting::loading(self.run.health.as_ref(), &self.net_speed(cx), seconds))
            }
            _ => None,
        }
    }

    pub fn starts_at(&self) -> f64 {
        self.run.from.unwrap_or(self.run.start_at)
    }

    pub fn offers_download(&self) -> bool {
        let since = match self.run.step {
            Step::Loading => Some(self.run.loading_since),
            Step::Ready => self.run.waiting_since,
            _ => None,
        };
        since.is_some_and(|since| watching::offers_download(self.run.health.as_ref(), (clock() - since) / 1000))
    }

    pub fn download_queued(&self) -> bool {
        self.run.downloading
    }

    fn net_speed(&self, cx: &App) -> String {
        let mbps = self.run.health.as_ref().map_or(0., |health| health.mbps);
        let unit = self.prefs(cx).map(|prefs| SpeedUnit::from_setting(prefs.word("display.speed")));
        activity::speed(mbps, unit.unwrap_or_default())
    }

    pub fn waits(&self, cx: &App) -> Option<(i64, Option<String>)> {
        let since = self.run.waiting_since?;
        let passed = clock() - since;
        let speed = self.net_speed(cx);
        let words = watching::buffering_words(self.yoru_gone, self.run.health.as_ref(), &speed, LATE);
        let words = words.or_else(|| self.status.trouble.clone());
        Some((passed, words.filter(|_| passed >= REASON_AFTER)))
    }

    pub fn refused(&self) -> Option<Refused> {
        let Step::Refused(fault) = &self.run.step else { return None };
        let episode = self.place()?.episode;
        Some(Refused::new(fault, self.run.again.as_ref(), episode, self.yoru.is_here(), self.run.raw))
    }

    pub fn resumed(&self) -> Option<f64> {
        let fresh = self.run.ready_at.is_some_and(|at| clock() - at < RESUMED_FOR);
        Some(self.run.start_at).filter(|at| fresh && *at >= LEAST_RESUME)
    }

    pub fn hold_resumed(&mut self) {
        if self.resumed().is_some() {
            self.run.ready_at = Some(clock());
        }
    }

    pub fn ended(&self) -> bool {
        self.run.ended.is_some() && !self.run.dismissed
    }

    pub fn over(&self) -> bool {
        self.run.ended.is_some()
    }

    pub fn end(&self) -> Option<&Ended> {
        self.run.ended.as_ref().filter(|_| !self.run.dismissed)
    }

    pub fn counting(&self) -> Option<i64> {
        self.was.count
    }

    pub fn with_ahead<T>(&self, cx: &App, read: impl FnOnce(&Ahead) -> T) -> Option<T> {
        let place = self.place()?;
        let follow = self.follow.as_ref()?;
        let alone = self.plays_alone(cx);
        let page = follow.page.data(cx).or_else(|| self.run.held.as_ref().map(|held| held.page.clone()));
        let list = self.listed(follow, cx);
        let seasons = follow.seasons.data(cx).filter(|_| !alone);
        let after = follow.after.data(cx).filter(|_| !alone);
        let later = follow.later.as_ref().and_then(|later| later.data(cx));
        let total = page.as_ref().map_or(0, |page| page.facts.episodes.or(page.episodes).unwrap_or_default());
        let status = page.as_ref().map(|page| page.facts.status.clone()).unwrap_or_default();
        let show = watching::Show {
            id: place.show,
            episode: facts::ends(place.episode, self.inside()).1,
            total,
            airing: status == "RELEASING",
            episodes: list.as_ref().map_or(&[], |list| &list.items),
            seasons: seasons.as_ref().map_or(&[], |seasons| &seasons.seasons),
            next_season_episodes: later.as_ref().map_or(&[], |later| &later.items),
            after: after.as_deref(),
            skip_filler: self.habits(cx).skip_filler,
        };
        Some(read(&Ahead::new(&show, unix_millis())))
    }

    pub fn around(&self, window_open: bool, small: bool, cx: &App) -> Around {
        let asking = self
            .follow
            .as_ref()
            .is_some_and(|follow| !matches!(follow.after.look(cx), Look::Shown(_) | Look::Failed(_) | Look::Away));
        Around {
            auto_next: self.habits(cx).next_by_itself && !self.room.follows(),
            asking_up_next: asking && !self.plays_alone(cx),
            window_open,
            small,
            sleep: self.sleep(cx),
        }
    }

    fn told(&self, cx: &App) -> Option<Told> {
        let follow = self.follow.as_ref()?;
        let alone = self.plays_alone(cx);
        Some(Told {
            page: follow.page.data(cx).or_else(|| self.run.held.as_ref().map(|held| held.page.clone())),
            list: self.listed(follow, cx),
            seasons: follow.seasons.data(cx).filter(|_| !alone),
            after: follow.after.data(cx).filter(|_| !alone),
            later: follow.later.as_ref().and_then(|later| later.data(cx)),
            prefs: self.prefs(cx),
            inside: self.inside().to_vec(),
        })
    }

    fn inside(&self) -> &[i64] {
        self.run.opened.as_ref().map_or(&[], |opened| &opened.episodes)
    }

    fn settle_facts(&mut self, cx: &mut Context<Self>) {
        let Some(place) = self.place().cloned() else { return };
        let told = self.told(cx);
        if told.is_none() || told == self.seen {
            return;
        }
        let needs = self.with_ahead(cx, |ahead| ahead.needs_episodes_of).flatten();
        if let Some(season) = needs
            && let Some(follow) = &mut self.follow
            && follow.later.is_none()
        {
            follow.later = Some(watch(EpisodeList(season), cx));
        }
        let next = self.with_ahead(cx, |ahead| (ahead.goal(), ahead.button_words())).unwrap_or_default();
        if let Some(told) = &told {
            self.facts = Arc::new(facts::gather(&place, told, next, unix_millis()));
        }
        self.seen = told;
        self.follow_subtitles(cx);
        cx.notify();
    }

    pub fn wish(&self, cx: &App) -> Wish {
        let prefs = self.prefs(cx);
        let look = prefs.as_ref().map(|prefs| SubtitleLook::parse(prefs.word("subtitle.look"))).unwrap_or_default();
        let raised = prefs.is_some_and(|prefs| prefs.on("subtitle.raise"));
        Wish { look, scale: device::of(cx).subtitle_size(), raised, covered: 0. }
    }

    pub fn wish_changed(&self, cx: &App) {
        if let Some(screen) = self.screen() {
            screen.set_wish(self.wish(cx));
        }
    }

    fn kept_delay(&self, release: &str, cx: &App) -> Option<f64> {
        facts::kept_delay(self.prefs(cx)?.word("subtitle.delay"), release)
    }

    fn report(&self, at: crate::server::watching::At, last: bool, cx: &mut App) {
        let at = crate::server::watching::At { friends: self.friends, ..at };
        if self.run.held.is_some() {
            if saved::finishes(&at, last, cx)
                && let Some(next) = self.with_ahead(cx, |ahead| ahead.to_save()).flatten()
            {
                saved::save_after((at.anime_id, at.episode), next, cx);
            }
            return;
        }
        if saved::moved_online(&at, cx)
            && let Some(next) = self.with_ahead(cx, |ahead| ahead.to_save()).flatten()
        {
            saved::save_after((at.anime_id, at.episode), next, cx);
        }
        let tell = self.tell.clone();
        self.errands.run(move |yoru| {
            let (show, episode) = (at.anime_id, at.episode);
            let reply = yoru.report_place(&at).map(|saved| saved.watched);
            let _ = tell.unbounded_send(Kept { show, episode, last, reply });
        });
    }

    fn hear(&mut self, news: &Kept) {
        let here = self.place().is_some_and(|place| (place.show, place.episode) == (news.show, news.episode));
        self.yoru_gone |= here && news.reply.as_ref().is_err_and(Fault::away);
    }

    pub fn note(&self, event: &'static str, detail: serde_json::Value) {
        if self.run.held.is_none()
            && let Some((show, episode)) = self.place().map(|place| (place.show, place.episode))
        {
            self.errands.run(move |yoru| drop(yoru.player_note(show, episode, event, detail)));
        }
    }

    pub fn tick(&mut self, window_open: bool, small: bool, cx: &mut Context<Self>) {
        let now = clock();
        self.settle_facts(cx);
        if self.run.step == Step::Settings {
            self.ask_settings_again(now, cx);
            self.find(cx);
        }
        self.polls(now, cx);
        let before = std::mem::take(&mut self.status);
        let status = self.status();
        self.status = status.clone();
        if self.run.step == Step::Loading && status.stage == Stage::Ready && self.shown_something() {
            self.became_ready(now, cx);
        }
        self.settle_last(cx);
        if self.run.step == Step::Ready
            && let Some(words) = self.screen().and_then(Screen::notice)
        {
            cx.emit(Said::Notice(words.into()));
        }
        self.look_for_trouble(cx);
        self.settles_on_tv(now, cx);
        if self.skips_on_tv() {
            self.skip_by_itself(&status, now, cx);
        }
        let waiting = self.run.step == Step::Ready && status.waiting;
        self.run.waiting_since = waiting.then(|| self.run.waiting_since.unwrap_or(now));
        if waiting && self.run.due.health > now + watching::HEALTH_EVERY.as_millis() as i64 {
            self.run.due.health = now + 1000;
        }
        if self.run.step == Step::Ready {
            let thin = status.read_to < (status.seconds + THIN).min(status.length - THIN_END);
            if status.playing && thin && self.run.held.is_none() {
                saved::give_way();
            }
            if status.playing {
                self.run.progress.moved(status.seconds, status.length);
            } else if !status.ended && !before.playing {
                self.run.progress.rests(status.seconds, status.length);
            }
            if before.playing != status.playing
                && !status.ended
                && let Some(at) = self.run.progress.changed(!status.playing)
            {
                self.report(at, false, cx);
            }
            if let Some(at) = self.run.progress.beat(status.playing, now) {
                self.report(at, false, cx);
            }
            self.skip_by_itself(&status, now, cx);
        }
        let evening = cx.default_global::<Evening>();
        if evening.sleep.fires(unix_millis()) {
            let held = evening.sleep.holds_start(false, &evening.alone);
            if status.playing {
                self.set_playing(false, cx);
                self.run.slept = true;
                cx.emit(Said::Paused);
                if small {
                    undo::say(watching::SLEPT, cx);
                }
            } else if held && self.screen.is_none() && self.run.wants_play {
                (self.run.wants_play, self.run.slept) = (false, true);
            }
        }
        if status.ended && self.run.ended.is_none() && self.run.settled {
            self.finished(now, cx);
        }
        self.count(window_open, small, now, cx);
        self.watch_network(&status, cx);
        self.watch_line(&status, now, cx);
        self.settle_votes(false);
        let still = self.still(&status, now, cx);
        if self.lively && status.playing || still != self.was {
            self.was = still;
            cx.notify();
        }
    }

    fn ask_settings_again(&mut self, now: i64, cx: &mut Context<Self>) {
        let Some(follow) = &self.follow else { return };
        let failed = matches!(follow.prefs.look(cx), Look::Failed(_) | Look::Away);
        if failed && now >= self.run.due.finding {
            self.yoru_gone = true;
            self.run.due.finding = now + watching::SETTINGS_AGAIN.as_millis() as i64;
            follow.prefs.again(cx);
            cx.notify();
        }
    }

    fn still(&mut self, status: &Status, now: i64, cx: &App) -> Still {
        let skip = self.skip_offered(cx).map(|skip| (skip.start.to_bits(), skip.end.to_bits()));
        let counts = !matches!(self.run.step, Step::Ready);
        let rests = self.lively && !status.playing;
        Still {
            place: if rests { (status.seconds * 10.).round() as i64 } else { 0 },
            read_to: if rests { status.read_to as i64 } else { 0 },
            playing: status.playing,
            waiting: self.run.waiting_since.is_some_and(|since| now - since >= RING_AFTER),
            ended: self.ended(),
            skip,
            count: self.was.count,
            second: if counts || status.waiting { now / 1000 } else { 0 },
            offered: self.run.skipper.offered(now).is_some(),
            resumed: self.resumed().is_some(),
            trouble: matches!(self.run.step, Step::Broken { .. }),
        }
    }

    fn shown_something(&self) -> bool {
        let blind = |status: &Status| status.ended || !status.tracks.iter().any(converted::is_film);
        let heard = |status: &Status| status.playing && status.seconds > self.run.start_at + HEARD_UNSEEN;
        self.screen().is_some_and(|screen| {
            let status = screen.status();
            screen.shown() > 0 || blind(&status) || heard(&status)
        })
    }

    fn became_ready(&mut self, now: i64, cx: &mut Context<Self>) {
        self.run.step = Step::Ready;
        self.run.settled = true;
        self.run.ready_at = Some(now);
        let length = self.status.length;
        self.lasts = self.place().map(|place| (place.show, place.episode)).zip(Some(length).filter(|all| *all > 0.));
        if self.run.held.is_none()
            && let (Some(place), Some(opened)) = (self.place().cloned(), self.run.opened.clone())
        {
            let media = self.screen().and_then(Screen::facts).map(facts::media).unwrap_or_default();
            let media = Media { duration: length, ..media };
            self.run.media = Some(media.clone());
            let yoru = self.yoru.clone();
            let turn = self.turn;
            let told = away("player media", move || yoru.describe_watch(&opened.id, &media));
            cx.spawn(async move |core, cx| {
                let _ = told.await;
                let _ = core.update(cx, |core, cx| {
                    let seconds = length.round() as i64;
                    if core.turn != turn {
                        return;
                    }
                    core.run.described = true;
                    if let Some(follow) = &mut core.follow {
                        follow.skips = Some(watch(SkipTimes(place.show, place.episode, seconds), cx));
                        cx.notify();
                    }
                });
            })
            .detach();
        } else if let Some((spot, length)) = self.lasts
            && !saved::cut_off(cx)
            && let Some(follow) = &mut self.follow
        {
            follow.skips = Some(watch(SkipTimes(spot.0, spot.1, length.round() as i64), cx));
        }
        self.say_quality(cx);
        cx.emit(Said::Opened);
        cx.notify();
    }

    fn look_for_trouble(&mut self, cx: &mut Context<Self>) {
        let Some(why) = self.screen().and_then(Screen::trouble) else { return };
        if matches!(self.run.step, Step::Broken { .. }) {
            return;
        }
        let words = facts::trouble_words(self.run.settled);
        if self.run.opened.is_some() {
            self.run.due.health = clock();
        }
        self.broken(words, &why, cx);
    }

    fn polls(&mut self, now: i64, cx: &mut Context<Self>) {
        let Some(place) = self.place().cloned() else { return };
        if self.run.step == Step::Finding && now >= self.run.due.finding {
            self.run.due.finding = NEVER;
            self.poll(
                move |yoru| yoru.play_stage(place.show, place.episode),
                |core, told, _| {
                    core.run.finding = told.unwrap_or_else(|_| core.run.finding.clone());
                    core.run.due.finding = clock() + 1000;
                },
                cx,
            );
            return;
        }
        if now >= self.run.due.health
            && self.run.held.is_none()
            && let Some(id) = self.run.opened.as_ref().map(|opened| opened.id.clone())
        {
            self.run.due.health = NEVER;
            self.poll(move |yoru| yoru.stream_health(&id), Self::heard_health, cx);
        }
        if now >= self.run.due.loaded
            && let Some(id) = self.run.opened.as_ref().map(|opened| opened.id.clone())
        {
            self.run.due.loaded = NEVER;
            self.poll(move |yoru| yoru.watch_arrived(&id), Self::heard_loaded, cx);
        }
        if now >= self.run.due.titles {
            self.run.due.titles = NEVER;
            self.load_titles(cx);
        }
        if wants_japanese_font() {
            let then = |core: &mut Self, font: Reply<Raw>, _: &mut Context<Self>| match font {
                Ok(font) => {
                    if give_japanese_font(font.bytes) {
                        core.with_screen(Screen::fonts_came);
                    }
                }
                Err(error) => eprintln!("no Japanese font: {error}"),
            };
            self.poll(|yoru| yoru.raw("/api/fonts/japanese"), then, cx);
        }
        if now >= self.run.due.reopen {
            self.run.due.reopen = NEVER;
            self.reopen(cx);
        }
        if now >= self.run.due.again {
            self.run.due.again = NEVER;
            self.look_again(&place, cx);
        }
    }

    fn poll<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&Client) -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let (yoru, turn) = (self.yoru.clone(), self.turn);
        let told = away("player look", move || ask(&yoru));
        cx.spawn(async move |core, cx| {
            let Ok(reply) = told.await else { return };
            let _ = core.update(cx, |core, cx| {
                if core.turn == turn {
                    then(core, reply, cx);
                }
            });
        })
        .detach();
    }

    fn heard_health(&mut self, told: Result<Health, Fault>, cx: &mut Context<Self>) {
        if self.run.held.is_some() {
            return;
        }
        let busy = self.run.step == Step::Loading || self.status.waiting;
        let beat = self.run.opened.as_ref().map_or(30, |opened| opened.beat.max(5)) as i64 * 1000;
        let soon = watching::HEALTH_EVERY.as_millis() as i64;
        self.run.due.health = clock() + if busy || self.yoru_gone { soon } else { beat };
        match told {
            Ok(health) => {
                self.yoru_gone = false;
                self.run.health = Some(health);
            }
            Err(fault) if fault.trouble == Trouble::Missing => {
                self.run.opened = None;
                self.run.due.reopen = clock();
            }
            Err(fault) => {
                self.yoru_gone |= fault.away();
                if busy && fault.away() && self.play_saved(cx) {
                    return;
                }
            }
        }
        cx.notify();
    }

    fn heard_loaded(&mut self, told: Result<Arrived, Fault>, cx: &mut Context<Self>) {
        if self.run.held.is_some() {
            return;
        }
        if let Ok(arrived) = told {
            self.run.parts = facts::parts(&arrived, self.status.seconds);
            self.run.loaded = Some(Loaded { complete: arrived.complete, ranges: arrived.ranges });
        }
        let again = loaded_again(self.run.loaded.as_ref(), !self.status.playing);
        self.run.due.loaded = again.map_or(NEVER, |wait| clock() + wait.as_millis() as i64);
        cx.notify();
    }

    fn reopen(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.place().cloned() {
            let media = self.run.media.clone();
            self.ask_play(place, media, cx);
        }
    }

    fn look_again(&mut self, place: &Place, cx: &mut Context<Self>) {
        if self.tv().is_some() {
            return self.look_at_tv(cx);
        }
        let (show, episode, audio) = (place.show, place.episode, self.run.audio);
        if matches!(self.run.step, Step::Outside(_)) {
            let then = move |core: &mut Self, told: Result<Outside, Fault>, cx: &mut Context<Self>| {
                core.run.due.again = clock() + OUTSIDE_EVERY;
                let Ok(told) = told else { return };
                if facts::outside_moved(&told, show, episode) {
                    let to = Place::new(told.anime_id, told.episode);
                    core.go(to, Start { arrival: Some("moved"), ..Start::default() }, cx);
                } else {
                    core.run.step = Step::Outside(told);
                    cx.notify();
                }
            };
            return self.poll(|yoru| yoru.outside_player(), then, cx);
        }
        let not_out = matches!(&self.run.step, Step::Refused(fault) if fault.details.not_out);
        if !not_out {
            return;
        }
        let then = |core: &mut Self, told: Result<LookedAgain, Fault>, cx: &mut Context<Self>| {
            core.run.due.again = clock() + watching::LOOK_AGAIN_EVERY.as_millis() as i64;
            if let Ok(told) = told {
                core.run.again = Some(told);
                cx.notify();
            }
        };
        self.poll(move |yoru| yoru.look_again(show, episode, audio), then, cx);
    }

    pub fn set_playing(&mut self, playing: bool, cx: &mut Context<Self>) {
        if playing && self.quality.stopped {
            self.ask_on_wifi();
            return cx.notify();
        }
        if playing {
            cx.default_global::<Evening>().sleep.woken();
            self.run.slept = false;
        }
        if self.drives_tv(if playing { tv::Do::Play } else { tv::Do::Pause }, cx) {
            return;
        }
        if playing && self.run.ended.is_some() {
            self.run.ended = None;
            self.run.dismissed = false;
            let from = self.run.cut_at.take().map_or(0., |at| (at - CUT_BACK).max(0.));
            let place = self.place().map_or((0, 0), |place| (place.show, place.episode));
            self.run.progress = Progress::new(place.0, place.1, from, clock());
            self.with_screen(|screen| screen.seek(from));
        }
        self.run.wants_play = playing;
        if let Some(screen) = self.screen() {
            screen.set_playing(playing);
        }
        cx.notify();
    }

    pub fn play_pause(&mut self, cx: &mut Context<Self>) {
        self.set_playing(!self.plays(), cx);
    }

    pub fn seek(&mut self, to: f64, cx: &mut Context<Self>) {
        let length = self.seen().length;
        let to = if length > 0. { to.clamp(0., length) } else { to.max(0.) };
        if self.drives_tv(tv::Do::Seek(to), cx) {
            self.run.skipper.sought(to, length);
            return;
        }
        let was_over = self.run.ended.is_some();
        if was_over && facts::stays_over(to, length) {
            return;
        }
        if self.switching() {
            (self.before.seconds, self.before.read_to) = (to, to);
            if self.screen.is_none() {
                self.run.from = Some(to);
            }
        }
        if let Some(screen) = self.screen() {
            screen.seek(to);
        }
        self.quality.line.sought(clock());
        self.run.progress.sought(to);
        self.run.skipper.sought(to, length);
        self.run.ready_at = None;
        self.run.cut_at = None;
        if self.run.ended.take().is_some() {
            self.run.dismissed = false;
        }
        self.run.due.loaded = self.run.due.loaded.min(clock() + 1000);
        if was_over && !self.room.follows() {
            self.set_playing(true, cx);
        }
        cx.notify();
    }

    pub fn arrived_at(&self, seconds: f64) -> bool {
        self.run.loaded.as_ref().is_none_or(|loaded| has_arrived(loaded, seconds))
    }

    pub fn set_volume(&mut self, volume: f32, muted: bool, cx: &mut Context<Self>) {
        let on_tv = if muted { 0. } else { f64::from(volume).clamp(0., 1.) };
        if self.drives_tv(tv::Do::Volume(on_tv), cx) {
            return;
        }
        self.volume = if volume.is_finite() { volume.clamp(0., 1.) } else { 1. };
        self.muted = muted;
        let loud = loudness(self.volume, muted);
        if let Some(screen) = self.screen() {
            screen.set_volume(loud);
        }
        if let Some(from) = &mut self.from {
            from.volume = loud;
        }
        device::keep_volume(self.volume, muted, cx);
        cx.notify();
    }

    pub fn set_delay(&mut self, delay: f64, cx: &mut Context<Self>) {
        let delay = (delay * 10.).round() / 10.;
        if self.delay_on_tv(delay, cx) {
            return;
        }
        self.delay = delay;
        if let Some(screen) = self.screen() {
            screen.set_delay(self.delay);
        }
        cx.notify();
    }

    pub fn set_sleep(&mut self, sleep: Sleep, cx: &mut Context<Self>) {
        cx.default_global::<Evening>().sleep = sleep;
        cx.notify();
    }

    pub fn touched(&mut self, cx: &mut Context<Self>) {
        cx.default_global::<Evening>().alone.touched();
    }

    fn skip_auto(&self, cx: &App) -> skipping::Auto {
        self.skip_choice(cx).auto(self.facts.first_or_last, self.room.follows(), self.run.marking)
    }

    fn skip_by_itself(&mut self, status: &Status, now: i64, cx: &mut Context<Self>) {
        let Some(skips) = self.skips(cx) else { return };
        if status.ended || !status.playing {
            return;
        }
        let auto = self.skip_auto(cx);
        if let Some(to) = self.run.skipper.tick(status.seconds, &skips.ranges, auto, now) {
            self.jump(to, cx);
        }
    }

    fn jump(&mut self, to: f64, cx: &mut Context<Self>) {
        let length = self.status().length;
        let to = if length > 0. { to.min(length) } else { to };
        if self.drives_tv(tv::Do::Seek(to), cx) {
            cx.emit(Said::Sought(to));
            return;
        }
        if let Some(screen) = self.screen() {
            screen.seek(to);
        }
        self.quality.line.sought(clock());
        self.run.progress.sought(to);
        cx.emit(Said::Sought(to));
        cx.notify();
    }

    fn skips_on_tv(&self) -> bool {
        self.tv().is_some_and(|tv| tv.phase.lives() && !tv.phase.opens() && tv.length > 0.) && !self.lost_tv()
    }

    pub fn skip_offered(&self, cx: &App) -> Option<Skip> {
        if self.run.step != Step::Ready && !self.skips_on_tv() || self.run.ended.is_some() {
            return None;
        }
        let skips = self.skips(cx)?;
        skipping::button(&skips.ranges, self.status().seconds, &self.skip_choice(cx)).cloned()
    }

    pub fn skip(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(skip) = self.skip_offered(cx) else { return false };
        let to = self.run.skipper.skip(&skip, clock());
        self.jump(to, cx);
        true
    }

    pub fn skipped(&mut self) -> Option<Skip> {
        self.run.skipper.offered(clock()).cloned()
    }

    pub fn shares_skips(&self, cx: &App) -> bool {
        self.prefs(cx).is_some_and(|prefs| prefs.on("skips.share"))
    }

    pub fn undo_skip(&mut self, wrong: bool, cx: &mut Context<Self>) {
        let Some(skip) = self.run.skipper.undo(clock()) else { return };
        self.jump(skip.start, cx);
        if wrong && let Some((show, episode)) = self.place().map(|place| (place.show, place.episode)) {
            self.errands.run(move |yoru| drop(yoru.vote_skip(show, episode, &skip, false)));
            self.skips_again(cx);
        }
    }

    fn skips_again(&self, cx: &mut Context<Self>) {
        if let Some(skips) = self.follow.as_ref().and_then(|follow| follow.skips.as_ref()) {
            skips.again(cx);
        }
    }

    fn settle_votes(&mut self, leaving: bool) {
        if leaving {
            self.run.skipper.next_episode();
        }
        let sharing = self.seen.as_ref().and_then(|told| told.prefs.as_ref()).is_some_and(|p| p.on("skips.share"));
        let Some((show, episode)) = self.place().map(|place| (place.show, place.episode)) else { return };
        for skip in self.run.skipper.votes(sharing) {
            self.errands.run(move |yoru| drop(yoru.vote_skip(show, episode, &skip, true)));
        }
    }

    pub fn set_marking(&mut self, marking: bool, cx: &mut Context<Self>) {
        if self.run.marking != marking {
            self.run.marking = marking;
            cx.notify();
        }
    }

    fn stopped_early(&mut self, cx: &mut Context<Self>) {
        let (at, length) = (self.status.seconds, self.status.length);
        self.run.progress.rests(at, length);
        if let Some(at) = self.run.progress.changed(true) {
            self.report(at, false, cx);
        }
        cx.default_global::<Evening>().sleep.episode_ended();
        (self.run.ended, self.run.dismissed) = (Some(Ended::default()), true);
        self.run.cut_at = Some(at);
        cx.emit(Said::Notice(facts::stops_early(at, length).into()));
        cx.notify();
    }

    fn finished(&mut self, now: i64, cx: &mut Context<Self>) {
        if self.status.cut {
            return self.stopped_early(cx);
        }
        self.run.cut_at = None;
        if let Some(at) = self.run.progress.ended() {
            self.report(at, true, cx);
        }
        self.say_gap(cx);
        let habits = self.habits(cx);
        let auto_next = habits.next_by_itself && !self.room.follows();
        let alone = {
            let evening = cx.default_global::<Evening>();
            evening.sleep.episode_ended();
            evening.alone.clone()
        };
        if let Some(follow) = &self.follow {
            follow.after.again(cx);
        }
        let (scored, count) = (self.facts.scored, self.seen.as_ref().and_then(|told| told.list.as_ref()));
        let count = count.map_or(0, |list| list.items.len());
        let ended = self.with_ahead(cx, |ahead| {
            let ended = Ended::new(ahead, &habits, auto_next, scored, &alone, now);
            let note = ended.note(ahead, auto_next, count, &alone);
            (ended, note)
        });
        let Some((ended, note)) = ended else {
            self.run.ended = Some(Ended::default());
            self.run.dismissed = true;
            return;
        };
        self.run.ended = Some(ended);
        self.run.dismissed = false;
        self.note("ended", note);
        cx.emit(Said::Ended);
        cx.notify();
    }

    fn count(&mut self, window_open: bool, small: bool, now: i64, cx: &mut Context<Self>) {
        let Some(mut ended) = self.run.ended.take() else {
            self.was.count = None;
            return;
        };
        let around = self.around(window_open, small, cx);
        let left = if self.run.dismissed {
            None
        } else {
            self.with_ahead(cx, |ahead| ended.seconds_left(ahead, &around, now)).flatten()
        };
        self.run.ended = Some(ended);
        if left != self.was.count {
            self.was.count = left;
            cx.notify();
        }
        if left == Some(0) {
            self.next(By::Countdown, cx);
        }
    }

    pub fn next(&mut self, by: By, cx: &mut Context<Self>) -> bool {
        if self.room.guest() {
            return false;
        }
        let Some(goal) = self.with_ahead(cx, |ahead| ahead.goal()).flatten() else { return false };
        let moving = self.moving() || self.run.ended.is_some();
        let evening = cx.default_global::<Evening>();
        let carried = watching::go_next(by, &goal, moving, &mut evening.sleep, &mut evening.alone);
        let room = self.place().and_then(|place| place.room.clone());
        let to = Place { room, ..Place::new(goal.anime_id, goal.episode) };
        self.note("next", serde_json::json!({ "by": by.word(), "to": format!("/watch/{}/{}", to.show, to.episode) }));
        self.go(to, Start { carried, ..Start::default() }, cx);
        true
    }

    pub fn end_and_next(&mut self, cx: &mut Context<Self>) {
        if let Some(skip) = self.skip_offered(cx) {
            self.run.skipper.skip(&skip, clock());
        }
        let status = self.status();
        if status.length > 0. {
            self.run.progress.sought(status.length);
            if let Some(at) = self.run.progress.ended() {
                self.report(at, true, cx);
            }
        }
        self.next(By::Card, cx);
    }

    pub fn previous(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(number) = self.facts.previous.filter(|_| !self.room.guest()) else { return false };
        let Some((show, room)) = self.place().map(|place| (place.show, place.room.clone())) else { return false };
        self.note("previous", serde_json::json!({ "to": format!("/watch/{show}/{number}") }));
        let carried = self.moving();
        self.go(Place { room, ..Place::new(show, number) }, Start { carried, ..Start::default() }, cx);
        true
    }

    pub fn dismiss(&mut self, by: &str, cx: &mut Context<Self>) {
        if let Some(ended) = &self.run.ended {
            self.note("countdown-cleared", ended.cleared_note(by, clock()));
        }
        self.run.dismissed = true;
        cx.notify();
    }

    pub fn keep_watching(&mut self, cx: &mut Context<Self>) {
        cx.default_global::<Evening>().alone.touched();
        self.next(By::Card, cx);
    }

    pub fn rated(&mut self, cx: &mut Context<Self>) {
        if let Some(ended) = &mut self.run.ended {
            ended.rating = false;
        }
        cx.notify();
    }

    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        let carried = self.run.wants_play;
        self.restart(None, |_| {}, carried, cx);
    }

    fn restart(&mut self, place: Option<Place>, change: impl FnOnce(&mut Run), carried: bool, cx: &mut Context<Self>) {
        let (raw, audio, outside) = (self.run.raw, self.run.audio, self.run.asks_outside);
        let from = self.live_place();
        let before = Status { waiting: false, ..self.seen() };
        let last = self.rest(place.as_ref());
        self.leave(cx);
        (self.last, self.before) = (last, before);
        if let Some(onto) = self.turns.take() {
            self.onto = onto;
        }
        if let Some(place) = place.clone() {
            nav::yoru(cx).update(cx, |yoru, cx| {
                yoru.desk.play_next(place);
                cx.notify();
            });
        }
        let what = place.map_or_else(|| self.what.clone(), What::Episode);
        self.turn += 1;
        self.what = what.clone();
        self.run = Run::new(self.place(), clock());
        self.run.wants_play = carried;
        (self.run.raw, self.run.audio, self.run.asks_outside) = (raw, audio, outside);
        (self.run.arrival, self.run.from) = ("", from);
        change(&mut self.run);
        self.quality.line = Line::default();
        self.status = Status::default();
        match what {
            What::Address { url, .. } => {
                let at = self.run.from.take().unwrap_or_default();
                self.show(url, at, cx);
            }
            What::Episode(_) => self.find(cx),
        }
        cx.notify();
    }

    pub fn watch_raw(&mut self, cx: &mut Context<Self>) {
        self.restart(None, |run| run.raw = true, true, cx);
    }

    pub fn play_here(&mut self, cx: &mut Context<Self>) {
        self.restart(None, |run| (run.asks_outside, run.arrival) = (false, "open"), true, cx);
    }

    pub fn play_outside(&mut self, cx: &mut Context<Self>) {
        if self.tv().is_some() {
            return self.play_from_tv(|run| run.asks_outside = true, cx);
        }
        self.restart(None, |run| run.asks_outside = true, true, cx);
    }

    pub fn choose_audio(&mut self, audio: Audio, by_hand: bool, cx: &mut Context<Self>) {
        let playing = self.moving();
        let was = if by_hand { self.run.heard } else { self.run.audio.filter(|_| self.room.guest()) };
        let place = if was.is_some_and(|was| was != audio) { self.without_release() } else { None };
        (self.quality.sound, self.quality.titles) = (None, None);
        self.another_voice();
        self.restart(place, |run| run.audio = Some(audio), playing, cx);
    }

    fn without_release(&self) -> Option<Place> {
        let place = self.place().filter(|place| !place.release.is_empty())?;
        Some(Place { release: String::new(), ..place.clone() })
    }

    pub fn back_to_automatic(&mut self, cx: &mut Context<Self>) {
        let playing = self.moving() || self.run.wants_play;
        let hash = self.run.session.as_ref().map(|session| session.info_hash.clone()).filter(|hash| !hash.is_empty());
        self.let_go = self.place().map(|place| (place.show, place.episode)).zip(hash);
        self.restart(self.without_release(), |_| {}, playing, cx);
    }

    pub fn stop_outside(&mut self, cx: &mut Context<Self>) {
        if let Some((show, episode)) = self.place().map(|place| (place.show, place.episode)) {
            self.errands.run(move |yoru| drop(yoru.stop(show, episode)));
        }
        cx.notify();
    }

    pub fn download_instead(&mut self, cx: &mut Context<Self>) {
        let Some((show, episode)) = self.place().map(|place| (place.show, place.episode)) else { return };
        self.run.downloading = true;
        Change::<()>::new(move |yoru| yoru.download(show, episode, 0))
            .makes_old(Stale::after_download_change())
            .failing("Couldn't queue the download")
            .send(cx);
        cx.notify();
    }

    pub fn with_screen(&self, act: impl FnOnce(&Screen)) {
        if let Some(screen) = self.screen() {
            act(screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_release_goes_on_where_this_one_was() {
        assert_eq!(live_place(true, 60., 754., false), Some(754.));
        assert_eq!(live_place(false, 60., 0., false), Some(60.));
        assert_eq!(live_place(false, 0., 0., false), None);
        assert_eq!(live_place(true, 60., 1440., true), None);
    }

    #[test]
    fn no_chosen_language_means_english_subtitles() {
        assert_eq!(languages_wanted(None), ["en"]);
        assert_eq!(languages_wanted(Some(Vec::new())), ["en"]);
        assert_eq!(languages_wanted(Some(vec!["fr".to_string(), "en".to_string()])), ["fr", "en"]);
    }
}
