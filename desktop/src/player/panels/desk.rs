use std::time::Instant;

use gpui::{App, Context, EventEmitter, SharedString};
use serde_json::{Value, json};

use super::kept;
use crate::here::alone;
use crate::parts::on_phone;
use crate::rules::skipping::Mark;
use crate::rules::watching::Sleep;
use crate::server::library::Pick;
use crate::server::live::{Stale, Topic};
use crate::server::settings::Prefs;
use crate::state::fetching::{PrefsOf, SkipTimes};
use crate::state::store::{Change, Look, Watch, Why, watch};

pub const SCALES: [(f64, &str, &str); 6] = [
    (0.75, "XS", "Extra small"),
    (0.9, "S", "Small"),
    (1., "M", "Medium"),
    (1.15, "L", "Large"),
    (1.3, "XL", "Extra large"),
    (1.5, "XXL", "Largest"),
];
pub const SPEEDS: [f64; 5] = [0.75, 1., 1.25, 1.5, 2.];
pub const DELAY_STEP: f64 = 0.1;
const LONGEST_DELAY: f64 = 60.;
const LONGEST_GUESS: f64 = 1.;

pub const SCALE: &str = "yoru.player.subScale";
pub const RATE: &str = "yoru.player.rate";
pub const SHARPER_HERE: &str = "yoru.anime4k";
pub const SMOOTH_HERE: &str = "yoru.smooth";
pub const MODE_HERE: &str = "yoru.anime4k.mode";
pub const RATE_HERE: &str = "yoru.smooth.rate";
pub const HELD_HERE: &str = "yoru.smooth.held";
pub const QUALITY: &str = "yoru.quality";

const PER_SHOW: [&str; 5] =
    ["audio.prefer", "playback.autoskip_op", "playback.autoskip_ed", "playback.skip_filler", "subtitle.delay"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playing {
    pub show: i64,
    pub episode: i64,
    pub title: SharedString,
    pub stream: String,
    pub source: String,
    pub hash: String,
    pub release: SharedString,
    pub picked: String,
    pub size: i64,
    pub local: bool,
    pub saved: bool,
    pub step: String,
    pub away: bool,
    pub first_or_last: bool,
    pub film: bool,
    pub lone: bool,
}

pub fn this_one(film: bool) -> &'static str {
    if film { "This film" } else { "This episode" }
}

impl Playing {
    pub fn pick(&self) -> Pick {
        Pick { anime_id: self.show, episode: self.episode }
    }

    pub fn group(&self) -> Option<&str> {
        let (group, _) = self.release.strip_prefix('[')?.split_once(']')?;
        (!group.is_empty()).then_some(group)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub id: i32,
    pub name: SharedString,
    pub language: String,
    pub pictures: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Words {
    #[default]
    Off,
    Track(i32),
    Jimaku(i64),
    Own,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tracks {
    pub ready: bool,
    pub sounds: Vec<Track>,
    pub sound: Option<i32>,
    pub words: Vec<Track>,
    pub shown: Words,
    pub unshown: Vec<String>,
    pub no_dub: bool,
    pub one_voice: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moment {
    pub position: f64,
    pub length: f64,
    pub ahead: f64,
    pub playing: bool,
    pub waiting: bool,
    pub ready: bool,
    pub seeking: bool,
    pub ended: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub height: i64,
    pub fps: f64,
    pub shown_fps: Option<f64>,
    pub screen: f64,
    pub best_screen: f64,
    pub method: SharedString,
    pub source: SharedString,
    pub encoder: SharedString,
    pub sent: SharedString,
    pub network: Option<f64>,
    pub picture: SharedString,
    pub decoder: SharedString,
    pub hdr: SharedString,
    pub sharper: SharedString,
    pub smooth: SharedString,
    pub smooth_stopped: bool,
    pub rates: Vec<(SharedString, SharedString)>,
    pub rate: SharedString,
    pub rate_hint: SharedString,
    pub drawn: u64,
    pub dropped: u64,
    pub lag: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cannot {
    pub speed: Option<SharedString>,
    pub sharper: Option<SharedString>,
    pub smooth: Option<SharedString>,
    pub soften: Option<SharedString>,
    pub fill: Option<SharedString>,
    pub sound: Option<SharedString>,
    pub files: Option<SharedString>,
    pub screenshot: Option<SharedString>,
    pub own_window: Option<SharedString>,
    pub release: Option<SharedString>,
    pub next: Option<SharedString>,
    pub previous: Option<SharedString>,
}

impl Cannot {
    pub fn nothing_yet() -> Self {
        let not = |what: &str| Some(SharedString::from(format!("Yoru's own player can't {what} yet")));
        Self {
            speed: not("change the speed"),
            sharper: not("sharpen the picture"),
            smooth: not("add frames"),
            soften: None,
            fill: None,
            sound: not("change the sound"),
            files: not("show subtitle files"),
            screenshot: not("take screenshots"),
            own_window: not("move to its own window"),
            release: not("change the release from here"),
            next: None,
            previous: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tune {
    pub sharper: bool,
    pub mode: String,
    pub sharper_here: String,
    pub smooth: bool,
    pub rate: String,
    pub held: bool,
    pub smooth_here: String,
    pub soften: bool,
    pub brighter: bool,
    pub fill: bool,
    pub voice: String,
    pub boost: String,
    pub night: bool,
    pub headphones: bool,
    pub mono: bool,
    pub look: String,
    pub raised: bool,
    pub scale: f64,
    pub quality: String,
}

impl Default for Tune {
    fn default() -> Self {
        Self::of(&Prefs::default(), &Own::default(), |_| String::new())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Own {
    pub sharper: Option<bool>,
    pub mode: Option<String>,
    pub smooth: Option<bool>,
    pub rate: Option<String>,
    pub held: Option<bool>,
    pub fill: bool,
}

fn or(word: &str, usual: &str) -> String {
    if word.is_empty() { usual } else { word }.to_string()
}

impl Tune {
    pub fn of(prefs: &Prefs, own: &Own, device: impl Fn(&str) -> String) -> Self {
        let scale = device(SCALE).parse::<f64>().ok().filter(|scale| scale.is_finite());
        let usual = |here: &str, key: &str| or(&device(here), prefs.word(key));
        Self {
            sharper: own.sharper.unwrap_or_else(|| shares() && prefs.on("playback.anime4k")),
            mode: own.mode.clone().unwrap_or_else(|| or(&usual(MODE_HERE, "playback.anime4k_mode"), "A")),
            sharper_here: or(&device(SHARPER_HERE), "auto"),
            smooth: own.smooth.unwrap_or_else(|| shares() && prefs.on("playback.smooth")),
            rate: own.rate.clone().unwrap_or_else(|| or(&usual(RATE_HERE, "playback.smooth_rate"), "auto")),
            held: own.held.unwrap_or_else(|| usual(HELD_HERE, "playback.smooth_held") == "true"),
            smooth_here: or(&device(SMOOTH_HERE), "auto"),
            soften: prefs.on("playback.soften_flashing"),
            brighter: prefs.on("playback.gpu_hdr"),
            fill: own.fill,
            voice: or(prefs.word("playback.voice"), "off"),
            boost: or(prefs.word("playback.boost"), "off"),
            night: prefs.on("playback.night"),
            headphones: prefs.on("playback.headphones"),
            mono: prefs.on("playback.mono"),
            look: prefs.word("subtitle.look").to_string(),
            raised: prefs.on("subtitle.raise"),
            scale: scale.map_or(1., |scale| scale.clamp(0.5, 2.)),
            quality: or(&device(QUALITY), "auto"),
        }
    }

    pub fn sharpens(&self) -> bool {
        forced(&self.sharper_here).unwrap_or(self.sharper)
    }

    pub fn smooths(&self) -> bool {
        forced(&self.smooth_here).unwrap_or(self.smooth)
    }
}

pub fn shares() -> bool {
    !on_phone() || alone()
}

pub fn forced(here: &str) -> Option<bool> {
    (here != "auto").then_some(here != "off")
}

impl Own {
    pub fn sharper_differs(&self, prefs: &Prefs, device: impl Fn(&str) -> String) -> bool {
        let usual = Tune::of(prefs, &Self::default(), device);
        self.sharper.is_some_and(|on| on != usual.sharper) || self.mode.as_ref().is_some_and(|mode| *mode != usual.mode)
    }

    pub fn smooth_differs(&self, prefs: &Prefs, device: impl Fn(&str) -> String) -> bool {
        let usual = Tune::of(prefs, &Self::default(), device);
        self.smooth.is_some_and(|on| on != usual.smooth)
            || self.held.is_some_and(|on| on != usual.held)
            || self.rate.as_ref().is_some_and(|rate| *rate != usual.rate)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Play,
    Pause,
    Seek(f64),
    Speed(f64),
    Pull(f64),
    Sound(i32),
    Words(Words),
    Script { shown: Words, name: String, ass: String },
    Delay(f64),
    Tune(Box<Tune>),
    Sleep(Sleep),
    Open { pick: Pick, release: String, from: Option<f64> },
    Next,
    Previous,
    ChooseRelease,
    AskAudio(String),
    PickAudio(String),
    Screenshot,
    OwnWindow,
    HideDock,
    Reopen,
    Outside,
    ToShow,
    Say(SharedString),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Did {
    Played,
    Paused,
    Sought(f64),
    SteppedOut,
    SteppedIn,
}

pub fn saves_at(key: &str, show: i64, prefs: &Prefs) -> i64 {
    if PER_SHOW.contains(&key) || prefs.overridden(key) { show } else { 0 }
}

pub fn delay_words(delay: f64) -> String {
    match (delay * 10.).round() / 10. {
        0. => "0.0 s".into(),
        delay if delay > 0. => format!("+{delay:.1} s"),
        delay => format!("−{:.1} s", -delay),
    }
}

pub fn stepped(delay: f64, by: f64) -> f64 {
    let to = ((delay + by) * 10.).round() / 10.;
    if to == 0. { 0. } else { to.clamp(-LONGEST_DELAY, LONGEST_DELAY) }
}

pub fn kept_delay(saved: &str, group: Option<&str>) -> Option<f64> {
    let kept: Value = serde_json::from_str(saved).ok()?;
    let same = kept.get("group")?.as_str()? == group?;
    kept.get("delay")?.as_f64().filter(|delay| same && delay.is_finite())
}

pub fn delay_saved(group: &str, delay: f64) -> String {
    if delay == 0. { String::new() } else { json!({ "group": group, "delay": delay }).to_string() }
}

pub struct Desk {
    pub playing: Playing,
    pub tracks: Tracks,
    pub picked: Option<((i64, i64), Words)>,
    pub loaded: Vec<(Words, SharedString)>,
    pub moment: Moment,
    pub facts: Facts,
    pub cannot: Cannot,
    pub own: Own,
    pub speed: f64,
    pub delay: f64,
    pub sleep: Sleep,
    pub mark: Option<Mark>,
    pub together: bool,
    pub jumped: bool,
    prefs: Watch<PrefsOf>,
    skips: Option<Watch<SkipTimes>>,
    tuned: Tune,
    told: Instant,
}

impl EventEmitter<Do> for Desk {}
impl EventEmitter<Did> for Desk {}

impl Desk {
    pub fn new(playing: Playing, cx: &mut Context<Self>) -> Self {
        let speed = kept::word(RATE, cx).parse().ok().filter(|speed| SPEEDS.contains(speed)).unwrap_or(1.);
        let prefs = watch(PrefsOf(playing.show), cx);
        cx.observe(prefs.slot(), |desk, _, cx| desk.settle(cx)).detach();
        let mut desk = Self {
            playing,
            tracks: Tracks::default(),
            picked: None,
            loaded: Vec::new(),
            moment: Moment::default(),
            facts: Facts::default(),
            cannot: Cannot::default(),
            own: Own::default(),
            speed,
            delay: 0.,
            sleep: Sleep::Off,
            mark: None,
            together: false,
            jumped: false,
            prefs,
            skips: None,
            tuned: Tune::default(),
            told: Instant::now(),
        };
        desk.tuned = desk.tune(cx);
        desk
    }

    pub fn plays(&mut self, playing: Playing, cx: &mut Context<Self>) {
        if self.playing == playing {
            return;
        }
        let moved = self.playing.pick() != playing.pick();
        if self.playing.show != playing.show {
            self.prefs.turn(PrefsOf(playing.show), cx);
            cx.observe(self.prefs.slot(), |desk, _, cx| desk.settle(cx)).detach();
        }
        self.playing = playing;
        if moved {
            (self.own, self.mark, self.skips) = (Own::default(), None, None);
            (self.tracks, self.moment) = (Tracks::default(), Moment::default());
            self.loaded.clear();
        }
        self.settle(cx);
        cx.notify();
    }

    pub fn tell(&mut self, tracks: Tracks, facts: Facts, cx: &mut Context<Self>) {
        if self.tracks != tracks || self.facts != facts {
            (self.tracks, self.facts) = (tracks, facts);
            cx.notify();
        }
    }

    pub fn moves(&mut self, moment: Moment, cx: &mut Context<Self>) {
        let was = std::mem::replace(&mut self.moment, moment);
        self.told = Instant::now();
        if moment.length > 0. && self.skips.is_none() && self.playing.show != 0 {
            self.skips = Some(watch(self.times(), cx));
        }
        let state = |of: Moment| (of.playing, of.waiting, of.seeking, of.ended, of.ready, of.length);
        if std::mem::take(&mut self.jumped) || state(was) != state(moment) {
            cx.notify();
        }
    }

    pub fn now(&self) -> f64 {
        let Moment { position, length, playing, waiting, seeking, .. } = self.moment;
        if !playing || waiting || seeking {
            return position;
        }
        let since = self.told.elapsed().as_secs_f64().min(LONGEST_GUESS);
        let now = position + since * if self.together { 1. } else { self.speed };
        if length > 0. { now.min(length) } else { now }
    }

    pub fn did(&mut self, did: Did, cx: &mut Context<Self>) {
        cx.emit(did);
    }

    pub fn asked(&mut self, order: Do, cx: &mut Context<Self>) {
        let did = match order {
            Do::Play => Some(Did::Played),
            Do::Pause => Some(Did::Paused),
            Do::Seek(to) => Some(Did::Sought(to)),
            _ => None,
        };
        cx.emit(order);
        if let Some(did) = did {
            cx.emit(did);
        }
    }

    fn times(&self) -> SkipTimes {
        SkipTimes(self.playing.show, self.playing.episode, self.moment.length.round() as i64)
    }

    pub fn skips(&self) -> Option<&Watch<SkipTimes>> {
        self.skips.as_ref()
    }

    pub fn prefs(&self, cx: &App) -> Prefs {
        self.prefs.data(cx).map(|prefs| (*prefs).clone()).unwrap_or_default()
    }

    pub fn prefs_known(&self, cx: &App) -> bool {
        !matches!(self.prefs.look(cx), Look::Loading | Look::Old(_, Why::Before))
    }

    pub fn tune(&self, cx: &App) -> Tune {
        Tune::of(&self.prefs(cx), &self.own, |key| kept::word(key, cx))
    }

    pub fn kept_delay(&self, cx: &App) -> Option<f64> {
        kept_delay(self.prefs(cx).word("subtitle.delay"), self.playing.group())
    }

    pub fn settle(&mut self, cx: &mut Context<Self>) {
        let tune = self.tune(cx);
        if self.tuned != tune {
            self.tuned = tune.clone();
            cx.emit(Do::Tune(Box::new(tune)));
        }
        cx.notify();
    }

    pub fn own(&mut self, change: impl FnOnce(&mut Own), cx: &mut Context<Self>) {
        change(&mut self.own);
        self.settle(cx);
    }

    pub fn device(&mut self, key: &'static str, value: &str, cx: &mut Context<Self>) {
        kept::keep(key, value, cx);
        self.settle(cx);
    }

    pub fn save(&mut self, key: &'static str, value: impl Into<String>, cx: &mut Context<Self>) {
        let value = value.into();
        let at = saves_at(key, self.playing.show, &self.prefs(cx));
        let shown = value.clone();
        Change::new(move |yoru| yoru.set_pref(at, key, &value))
            .show::<PrefsOf>(move |ask, prefs| {
                if at != 0 && ask.0 != at {
                    return;
                }
                if at != 0 {
                    prefs.overrides.insert(key.into(), shown.clone());
                } else if prefs.overridden(key) {
                    return;
                }
                prefs.effective.insert(key.into(), shown.clone());
            })
            .in_line("prefs")
            .makes_old(Stale::of(&[Topic::Prefs]))
            .failing("Couldn't save the setting")
            .send(cx);
        self.settle(cx);
    }

    pub fn set_delay(&mut self, delay: f64, cx: &mut Context<Self>) {
        if self.delay != delay {
            self.delay = delay;
            cx.emit(Do::Delay(delay));
            cx.notify();
        }
    }

    pub fn set_speed(&mut self, speed: f64, cx: &mut Context<Self>) {
        self.speed = speed;
        kept::keep(RATE, &speed.to_string(), cx);
        cx.emit(Do::Speed(speed));
        cx.notify();
    }

    pub fn set_sleep(&mut self, sleep: Sleep, cx: &mut Context<Self>) {
        self.sleep = sleep;
        cx.emit(Do::Sleep(sleep));
        cx.notify();
    }

    fn pick(&mut self, shown: Words) {
        self.tracks.shown = shown;
        self.picked = Some(((self.playing.show, self.playing.episode), shown));
    }

    pub fn show_words(&mut self, shown: Words, cx: &mut Context<Self>) {
        self.pick(shown);
        cx.emit(Do::Words(shown));
        cx.notify();
    }

    pub fn show_script(&mut self, shown: Words, name: String, ass: String, cx: &mut Context<Self>) {
        self.pick(shown);
        self.loaded.retain(|(words, _)| *words != shown);
        self.loaded.push((shown, name.clone().into()));
        cx.emit(Do::Script { shown, name, ass });
        cx.notify();
    }

    pub fn all_words(&self) -> Vec<(Words, SharedString)> {
        let tracks = self.tracks.words.iter().map(|track| (Words::Track(track.id), track.name.clone()));
        tracks.chain(self.loaded.iter().cloned()).collect()
    }

    pub fn set_sound(&mut self, track: i32, cx: &mut Context<Self>) {
        self.tracks.sound = Some(track);
        cx.emit(Do::Sound(track));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs(set: &[(&str, &str)], overrides: &[&str]) -> Prefs {
        let mut prefs = Prefs::default();
        for (key, value) in set {
            prefs.effective.insert(key.to_string(), value.to_string());
        }
        for key in overrides {
            prefs.overrides.insert(key.to_string(), "x".into());
        }
        prefs
    }

    #[test]
    fn nothing_saved_gives_todays_defaults() {
        let tune = Tune::default();
        assert!(!tune.sharper && !tune.smooth && !tune.held && !tune.soften && !tune.night && !tune.raised);
        assert_eq!((tune.mode.as_str(), tune.rate.as_str(), tune.voice.as_str()), ("A", "auto", "off"));
        assert_eq!((tune.sharper_here.as_str(), tune.smooth_here.as_str()), ("auto", "auto"));
        assert_eq!((tune.scale, tune.look.as_str()), (1., ""));
    }

    #[test]
    fn a_change_for_one_episode_wins_and_can_become_the_default() {
        let saved = prefs(&[("playback.anime4k", "true"), ("playback.anime4k_mode", "B")], &[]);
        let own = Own { sharper: Some(false), ..Own::default() };
        assert!(!Tune::of(&saved, &own, |_| String::new()).sharper);
        let none = |_: &str| String::new();
        assert!(own.sharper_differs(&saved, none) && !own.smooth_differs(&saved, none));
        let same = Own { sharper: Some(true), mode: Some("B".into()), ..Own::default() };
        assert!(!same.sharper_differs(&saved, none));
        let here = |key: &str| if key == MODE_HERE { "C".to_string() } else { String::new() };
        assert_eq!(Tune::of(&saved, &Own::default(), here).mode, "C");
        assert!(same.sharper_differs(&saved, here));
    }

    #[test]
    fn settings_are_saved_where_todays_yoru_saves_them() {
        let saved = prefs(&[], &["playback.autonext"]);
        assert_eq!(saves_at("playback.autoplay", 7, &saved), 0);
        assert_eq!(saves_at("playback.autonext", 7, &saved), 7);
        for key in PER_SHOW {
            assert_eq!(saves_at(key, 7, &saved), 7, "{key}");
        }
    }

    #[test]
    fn delays_step_and_read_as_words() {
        assert_eq!(delay_words(0.), "0.0 s");
        assert_eq!(delay_words(0.30000000000000004), "+0.3 s");
        assert_eq!(delay_words(-1.2), "−1.2 s");
        assert_eq!(stepped(0.2, DELAY_STEP), 0.3);
        assert_eq!(stepped(0.1, -DELAY_STEP).to_string(), "0");
        assert_eq!(stepped(60., DELAY_STEP), 60.);
    }

    #[test]
    fn a_kept_delay_counts_only_for_its_group() {
        let saved = delay_saved("SubsPlease", 0.4);
        assert_eq!(kept_delay(&saved, Some("SubsPlease")), Some(0.4));
        assert_eq!(kept_delay(&saved, Some("Erai")), None);
        assert_eq!(kept_delay(&saved, None), None);
        assert_eq!(kept_delay("null", Some("SubsPlease")), None);
        assert_eq!(delay_saved("SubsPlease", 0.), "");
    }

    #[test]
    fn the_group_comes_from_the_release_name() {
        let of = |name: &str| Playing { release: name.to_string().into(), ..Playing::default() };
        assert_eq!(of("[SubsPlease] Frieren - 01.mkv").group(), Some("SubsPlease"));
        assert_eq!(of("Frieren [Group] 01").group(), None);
        assert_eq!(of("[] Frieren").group(), None);
    }
}
