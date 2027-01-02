use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Error, Result, anyhow, bail, ensure};

use super::av::{Decoder, Frame, Kind, Look, Media, Mixed, Mixer, Packet, Read, Track};
use super::choose::{self, Wanted};
use super::facts::FileFacts;
use super::gpu::Device;
use super::smooth::{Feeder, Moment};
use super::soften::{self, Card, Softener};
use super::sound::{GAP, Shared as Sound, Speaker};
use super::subtitle_look::Wish;
use super::tones::Tones;
use super::voice::{Settings, Voice};
use super::words::{Draft, LOOK_BACK, Own, Setting, Words, Writer};
use crate::rules::watching::UNREADABLE;

const FRAMES: usize = 4;
const MOST_FAILED: u32 = 12;
const ENOUGH: usize = 48 << 20;
const MOST: usize = 256 << 20;
const MOST_VOICES: usize = 16;
const SOUND_AHEAD: f64 = 0.6;
const SOUND_START: f64 = 0.12;
const SPLICE: f64 = 0.05;
const PRIMING: f64 = 0.3;
const PATCH: f64 = 0.5;
const QUIET: f64 = 5.;
const REFILL: f64 = 3.;
const LATE: f64 = 0.25;
const FAR_BEHIND: f64 = 1.5;
const THREADED: f64 = 1.;
const SPELL: Duration = Duration::from_secs(10);
const SPELLS: u32 = 2;
const TOO_HEAVY: &str = concat!(
    "This video is too heavy for ",
    here!(),
    ", so some pictures are left out. A smaller quality plays better."
);
const EARLY: f64 = 0.005;
const OVERDUE: f64 = 0.002;
const HAIR: f64 = 0.002;
const SKIM: f64 = 12.;
const KEPT_BEHIND: f64 = 1.;
const RESUME_BACK: f64 = 2.;
const SHORT_BY: f64 = 5.;
const UNKNOWN: f64 = -1.;
const PLAIN_FRAME: f64 = 1. / 24.;
const ROUNDS: usize = 64;
const NAP: Duration = Duration::from_millis(40);
const PATIENCE: Duration = Duration::from_millis(300);
const FIRST_REST: Duration = Duration::from_millis(250);
const LONGEST_REST: Duration = Duration::from_secs(5);
const LOOK_UP: Duration = Duration::from_millis(250);
const SPEAKER_AGAIN: Duration = Duration::from_secs(2);
const SPEAKER_RESTS: Duration = Duration::from_secs(4);
const NO_SPEAKER: &str = if cfg!(target_os = "linux") {
    "No sound: the sound output can't be opened. Installing pipewire-alsa may help."
} else {
    "No sound: the sound output can't be opened. Yoru keeps trying."
};
const NO_VOICE: &str = "No sound: this release's sound can't be played here. Another release may work.";
const BACK_TIME: Duration = Duration::from_secs(2);
const BACK_IDLE: Duration = Duration::from_secs(3);
const HARD_TRIES: u32 = 2;
const SOFT_TRIES: u32 = 3;
const RENEW_TRIES: u32 = 8;
const PLAIN_RATE: u32 = 48000;
const MOST_EARLIER: usize = 64;
const PICTURES: [&str; 4] = ["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"];
const ENDS_EARLY: &str = "the file ends early";
const CHANGED: &str = "the file changed";

#[derive(Clone)]
pub struct Source {
    pub url: String,
    pub headers: String,
    pub volume: f32,
    pub wanted: Wanted,
}

pub enum Kept {
    Frame(#[allow(dead_code)] Frame),
    Card(Arc<Card>),
    #[cfg_attr(any(feature = "cross", not(windows)), allow(dead_code))]
    Planes(#[allow(dead_code)] [Vec<u8>; 3]),
}

pub struct Shot {
    pub kept: Arc<Kept>,
    pub look: Look,
    words: Option<Arc<Words>>,
}

unsafe impl Send for Shot {}

impl Shot {
    pub fn new(kept: Kept, look: Look) -> Self {
        Self { kept: Arc::new(kept), look, words: None }
    }

    pub fn again(&self) -> Self {
        Self { kept: self.kept.clone(), look: self.look, words: None }
    }

    fn ends(&self) -> f64 {
        self.look.at + self.look.lasts
    }
}

#[derive(Default)]
pub struct Tick {
    pub shot: Option<Shot>,
    pub words: Option<Arc<Words>>,
    pub moment: Moment,
}

#[derive(Default)]
struct Script {
    active: bool,
    jumped: bool,
    packets: VecDeque<(i32, Packet)>,
    earlier: VecDeque<(i32, Packet)>,
    look_back: Option<f64>,
    runs: Vec<(f64, f64)>,
    run: Option<(f64, f64)>,
    setting: Setting,
    changed: bool,
    shown: Option<f64>,
    stale: bool,
    ready: Option<Arc<Words>>,
}

enum Job {
    Adjust(Setting),
    Jumped,
    Read(i32, Packet),
    Earlier(i32, Packet),
    Now(f64),
    Next(f64),
}

enum Taken {
    Packet(f64, Option<Packet>),
    Turn(u64, f64),
    Voice(i32),
    Tune(Settings),
    Silence,
    Repair,
    Rest(bool),
}

#[derive(Clone, Copy)]
struct Ear {
    track: i32,
    tune: Settings,
    rests: Option<bool>,
}

struct Lane {
    packets: VecDeque<(f64, Option<Packet>)>,
    read_to: f64,
    active: bool,
    done: bool,
}

impl Default for Lane {
    fn default() -> Self {
        Self { packets: VecDeque::new(), read_to: UNKNOWN, active: false, done: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Opening,
    Ready,
    Failed(String),
}

#[derive(Default)]
struct State {
    link: (String, String),
    turn: u64,
    target: f64,
    origin: f64,
    seek: Option<f64>,
    wish: Option<f64>,
    asked: Option<Instant>,
    first_sound: Option<i32>,
    first_titles: Option<Option<i32>>,
    seen: bool,
    video: Lane,
    sound: Lane,
    others: VecDeque<(i32, f64, Packet)>,
    voices: Vec<i32>,
    all_read: bool,
    script: Script,
    back_until: Option<Instant>,
    weight: usize,
    shots: VecDeque<Shot>,
    before: Option<Shot>,
    decoded: f64,
    fresh: bool,
    dry: bool,
    shown_until: f64,
    playing: bool,
    still: Option<Instant>,
    stage: Stage,
    trouble: Option<String>,
    hurry: bool,
    length: f64,
    facts: Option<FileFacts>,
    notice: Option<String>,
    tracks: Vec<Track>,
    picked: (Option<i32>, Option<i32>),
    tune: Settings,
    ended: bool,
    quit: bool,
    cut: bool,
    dropped: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub stage: Stage,
    pub seconds: f64,
    pub length: f64,
    pub read_to: f64,
    pub playing: bool,
    pub waiting: bool,
    pub ready: bool,
    pub trouble: Option<String>,
    pub ended: bool,
    pub cut: bool,
    pub dropped: u64,
    pub tracks: Vec<Track>,
    pub picked: (Option<i32>, Option<i32>),
    pub titles: Option<i32>,
}

struct Core {
    state: Mutex<State>,
    change: Condvar,
    stop: Arc<AtomicI32>,
    stop_back: Arc<AtomicI32>,
    sound: Arc<Sound>,
    early: Option<Feeder<Shot>>,
    soften: AtomicBool,
    softening: Mutex<soften::Status>,
}

struct Helper {
    device: Device,
    softener: Option<Softener>,
    on: bool,
    failed: u32,
}

#[derive(Default)]
struct Pace {
    hurries: bool,
    since: Option<Instant>,
    spells: u32,
    told: bool,
}

impl Pace {
    fn follow(&mut self, late: f64, now: Instant) {
        if late > LATE {
            self.spells += u32::from(!self.hurries);
            (self.hurries, self.since) = (true, Some(now));
        } else if self.since.is_some_and(|since| now.saturating_duration_since(since) > SPELL) {
            (self.hurries, self.since) = (false, None);
        }
        self.told |= self.spells >= SPELLS || late > FAR_BEHIND;
    }
}

struct Plan {
    always: Vec<i32>,
    drawn: Vec<i32>,
    shape: Vec<(Kind, String)>,
}

struct Reader<'a> {
    core: &'a Core,
    plan: Plan,
    media: Option<Media>,
    target: f64,
    place: Option<f64>,
    indexed: bool,
    reached: HashMap<i32, f64>,
    heard_to: f64,
    behind: HashMap<i32, f64>,
    tries: u32,
    hard: u32,
}

struct Heard {
    at: f64,
    mixed: Mixed,
    channels: u32,
}

struct Desk {
    speaker: Option<Speaker>,
    mixer: Mixer,
    voice: Voice,
    tune: Settings,
    kept: VecDeque<Heard>,
    made: Vec<f32>,
    next: Option<f64>,
    turn: u64,
    track: i32,
    splice: bool,
    rate: u32,
    tried: Instant,
    rests: bool,
}

pub struct Flow {
    core: Arc<Core>,
    reader: Mutex<Option<JoinHandle<()>>>,
}

fn is_due(at: f64, now: f64, instead: bool) -> bool {
    at <= if instead { now - OVERDUE } else { now + EARLY }
}

fn add_run(runs: &mut Vec<(f64, f64)>, (mut from, mut to): (f64, f64)) {
    if from >= to {
        return;
    }
    runs.retain(|run| {
        let apart = run.1 < from || run.0 > to;
        if !apart {
            (from, to) = (from.min(run.0), to.max(run.1));
        }
        apart
    });
    runs.push((from, to));
}

impl Desk {
    fn ear(&self) -> Ear {
        Ear { track: self.track, tune: self.tune, rests: self.speaker.as_ref().map(|_| self.rests) }
    }

    fn begin(&mut self, turn: u64, origin: f64) {
        self.mixer.clear();
        self.voice.clear();
        self.kept.clear();
        (self.turn, self.next, self.splice) = (turn, Some(origin), false);
    }

    fn take_over(&mut self, track: i32) {
        self.mixer.clear();
        self.voice.clear();
        self.kept.clear();
        (self.track, self.next, self.splice) = (track, None, true);
    }

    fn lasts(&self, heard: &Heard) -> f64 {
        (heard.mixed.stereo.len() / 2) as f64 / self.rate as f64
    }

    fn keep(&mut self, heard: Heard, now: f64) {
        self.kept.push_back(heard);
        while self.kept.front().is_some_and(|old| old.at + self.lasts(old) < now - PRIMING) {
            self.kept.pop_front();
        }
    }
}

impl Script {
    fn known_from(&self, target: f64) -> f64 {
        let mut from = target;
        while let Some(run) = self.runs.iter().chain(&self.run).find(|run| run.0 < from && run.1 >= from) {
            from = run.0;
        }
        from
    }
}

impl State {
    fn begin(&mut self, target: f64) {
        self.turn += 1;
        self.target = target;
        self.origin = target;
        self.wish = None;
        self.weight = 0;
        self.dry = false;
        self.fresh = true;
        self.decoded = target;
        self.shown_until = target;
        self.ended = false;
        self.cut = false;
        self.all_read = false;
        self.shots.clear();
        self.before = None;
        self.others.clear();
        self.script.packets.clear();
        self.script.earlier.clear();
        self.script.jumped = true;
        self.script.look_back = (target > 0.).then_some(target);
        if let Some((from, to)) = self.script.run.take() {
            add_run(&mut self.script.runs, (from, to - KEPT_BEHIND));
        }
        for lane in [&mut self.video, &mut self.sound] {
            lane.packets.clear();
            lane.read_to = UNKNOWN;
            lane.done = false;
        }
    }

    fn plays(&mut self, playing: bool) {
        self.playing = playing;
        self.still = if playing { None } else { self.still.or_else(|| Some(Instant::now())) };
    }

    fn rests_in(&self) -> Option<Duration> {
        self.still.map(|still| SPEAKER_RESTS.saturating_sub(still.elapsed()))
    }

    fn rest_due(&self, rests: Option<bool>) -> Option<bool> {
        let rest = self.rests_in().is_some_and(|left| left.is_zero());
        rests.filter(|rests| *rests != rest).map(|_| rest)
    }

    fn within(&self, seconds: f64) -> f64 {
        seconds.clamp(0., if self.length > 0. { (self.length - 0.1).max(0.) } else { f64::MAX })
    }

    fn awaiting(&self) -> bool {
        self.fresh && self.video.active && !(self.video.done && self.shots.is_empty())
    }

    fn near(&self, to: f64) -> bool {
        let read = |lane: &Lane, ahead: f64| !lane.active || self.all_read || lane.read_to >= to + ahead;
        self.video.active
            && self.stage == Stage::Ready
            && self.seek.is_none()
            && self.shots.front().is_some_and(|shot| shot.look.at <= to)
            && to - self.decoded <= SKIM
            && read(&self.video, 1.)
            && read(&self.sound, 0.1)
    }

    fn skim(&mut self, to: f64) {
        self.target = to;
        self.wish = None;
        self.fresh = true;
        self.shown_until = to;
        self.ended = false;
        while self.shots.front().is_some_and(|shot| shot.look.at <= to) {
            self.before = self.shots.pop_front();
        }
        if !self.shots.is_empty()
            && let Some(before) = self.before.take()
        {
            self.shots.push_front(before);
        }
    }

    fn full(&self) -> bool {
        let far = |lane: &Lane| lane.read_to - self.decoded > 2. * QUIET;
        let hungry = |lane: &Lane, other: &Lane| lane.active && lane.packets.is_empty() && !far(other);
        let either = hungry(&self.video, &self.sound) || hungry(&self.sound, &self.video);
        self.weight >= if either { MOST } else { ENOUGH }
    }

    fn lane(&mut self, kind: Kind) -> &mut Lane {
        if kind == Kind::Video { &mut self.video } else { &mut self.sound }
    }

    fn receive(&mut self, track: i32, at: f64, packet: Packet, now: f64) {
        let size = packet.size();
        if self.picked.0 == Some(track) {
            self.video.read_to = self.video.read_to.max(at);
            self.video.packets.push_back((at, Some(packet)));
            if at >= 0. {
                self.script.run = Some(self.script.run.map_or((at, at), |run| (run.0, run.1.max(at))));
            }
        } else if self.picked.1 == Some(track) {
            if !self.sound.active {
                return;
            }
            self.sound.read_to = self.sound.read_to.max(at);
            self.sound.packets.push_back((at, Some(packet)));
        } else if self.voices.contains(&track) {
            self.others.push_back((track, at, packet));
        } else if self.script.active {
            self.script.packets.push_back((track, packet));
        } else {
            return;
        }
        self.weight += size;
        while let Some((.., old)) = self.others.pop_front_if(|other| other.1 < now - KEPT_BEHIND) {
            self.weight = self.weight.saturating_sub(old.size());
        }
    }

    fn receive_end(&mut self) {
        self.all_read = true;
        for lane in [&mut self.video, &mut self.sound] {
            lane.packets.push_back((UNKNOWN, None));
        }
    }

    fn go_silent(&mut self) {
        self.sound.active = false;
        let left = std::mem::take(&mut self.sound.packets);
        let gone: usize = left.iter().filter_map(|(_, packet)| packet.as_ref()).map(Packet::size).sum();
        self.weight = self.weight.saturating_sub(gone);
    }

    fn go_wordless(&mut self) {
        let left = std::mem::take(&mut self.script).packets;
        self.weight = self.weight.saturating_sub(left.iter().map(|(_, packet)| packet.size()).sum());
    }

    fn switch_voice(&mut self, track: i32, now: f64) {
        let old = self.picked.1.replace(track);
        let queued = std::mem::take(&mut self.sound.packets);
        let (mine, mut others): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.others).into_iter().partition(|other| other.0 == track);
        others.extend(queued.into_iter().filter_map(|(at, packet)| Some((old?, at, packet?))));
        others.sort_by(|one, two| one.1.total_cmp(&two.1));
        self.others = others.into();
        self.sound.read_to = mine.last().map_or(UNKNOWN, |last| last.1);
        self.sound.done = false;
        for (_, at, packet) in mine {
            if at < now - PRIMING {
                self.weight = self.weight.saturating_sub(packet.size());
            } else {
                self.sound.packets.push_back((at, Some(packet)));
            }
        }
        if self.all_read {
            self.sound.packets.push_back((UNKNOWN, None));
        }
    }

    fn soundless(&self, filled_to: f64) -> bool {
        self.sound.packets.is_empty() && !self.all_read && self.video.read_to - QUIET > filled_to
    }

    fn pictureless(&self, now: f64) -> bool {
        self.video.packets.is_empty() && self.shots.is_empty() && self.sound.read_to - QUIET > now
    }

    fn next_shot(&mut self, now: f64) -> Option<Shot> {
        let mut shot = None;
        while let Some(next) = self.shots.front() {
            if !is_due(next.look.at, now, shot.is_some()) && !(self.fresh && shot.is_none()) {
                break;
            }
            if shot.is_some() {
                self.dropped += 1;
            }
            shot = self.shots.pop_front();
        }
        if let Some(shot) = &shot {
            self.fresh = false;
            self.shown_until = shot.ends();
            self.script.shown = Some(shot.look.at);
            self.script.stale = self.script.active && shot.words.is_none();
            self.script.ready = shot.words.clone();
        }
        shot
    }

    fn job(&mut self) -> Option<Job> {
        let script = &mut self.script;
        if std::mem::take(&mut script.changed) {
            return Some(Job::Adjust(script.setting.clone()));
        }
        if std::mem::take(&mut script.jumped) {
            return Some(Job::Jumped);
        }
        if let Some((track, packet)) = script.packets.pop_front() {
            self.weight = self.weight.saturating_sub(packet.size());
            return Some(Job::Read(track, packet));
        }
        if let Some((track, packet)) = script.earlier.pop_front() {
            return Some(Job::Earlier(track, packet));
        }
        if let Some(shown) = script.shown.filter(|_| script.stale) {
            return Some(Job::Now(shown));
        }
        self.shots.iter().find(|shot| shot.words.is_none()).map(|shot| Job::Next(shot.look.at))
    }

    fn outdate(&mut self, from: f64, to: f64) {
        let touched = |at: f64| at + EARLY >= from && at <= to;
        for shot in self.shots.iter_mut().filter(|shot| touched(shot.look.at)) {
            shot.words = None;
        }
        if self.script.shown.is_some_and(touched) {
            self.script.stale = true;
        }
    }

    fn written(&mut self, at: f64, words: Arc<Words>, now: bool) {
        if now {
            if self.script.shown == Some(at) {
                self.script.stale = false;
                self.script.ready = Some(words);
            }
        } else if let Some(shot) = self.shots.iter_mut().find(|shot| shot.look.at == at) {
            shot.words = Some(words);
        }
    }

    fn refilled(&self, now: f64) -> bool {
        self.all_read || self.full() || self.video.read_to.max(self.sound.read_to) >= now + REFILL
    }

    fn can_start(&self, now: f64, ahead: f64) -> bool {
        let video = !self.video.active || self.video.done || !self.shots.is_empty() || self.pictureless(now);
        let sound = !self.sound.active || self.sound.done || ahead >= SOUND_START;
        let filled = !self.dry || self.refilled(now);
        self.stage == Stage::Ready && !self.ended && self.wish.is_none() && filled && video && sound
    }

    fn starved(&self, now: f64, ahead: f64) -> bool {
        let empty = self.shots.is_empty() && self.video.packets.is_empty();
        let video = self.video.active && !self.video.done && empty && now > self.shown_until + LATE;
        let sound = self.sound.active && !self.sound.done && ahead <= 0.;
        (video && !self.pictureless(now)) || sound
    }

    fn late(&self, at: f64, now: f64) -> Option<f64> {
        let known = at != UNKNOWN && !self.fresh;
        known.then(|| (now - self.decoded).min(now - at + THREADED))
    }

    fn skip_to_key(&mut self, now: f64) -> bool {
        let is_key =
            |(at, packet): &(f64, Option<Packet>)| *at <= now + THREADED && packet.as_ref().is_some_and(Packet::is_key);
        let Some(key) = self.video.packets.iter().rposition(is_key) else { return false };
        let gone: usize = self.video.packets.drain(..key).filter_map(|(_, packet)| packet).map(|old| old.size()).sum();
        self.weight = self.weight.saturating_sub(gone);
        self.dropped += key as u64 + 1;
        true
    }

    fn over(&self, now: f64, ahead: f64) -> bool {
        let video = !self.video.active || (self.video.done && self.shots.is_empty() && now >= self.shown_until);
        let sound = !self.sound.active || (self.sound.done && ahead <= 0.);
        self.stage == Stage::Ready && self.wish.is_none() && video && sound
    }
}

impl Core {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("video state")
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.change.wait(state).expect("video state")
    }

    fn nap<'a>(&self, state: MutexGuard<'a, State>, most: Duration) -> MutexGuard<'a, State> {
        self.change.wait_timeout(state, most).expect("video state").0
    }

    fn ahead(&self) -> f64 {
        self.sound.ring.lock().expect("sound").seconds()
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire) != 0
    }

    fn stuck(&self, state: &State) -> bool {
        state.stage == Stage::Opening || state.awaiting() || (state.playing && !self.sound.clock.running())
    }

    fn take(&self, kind: Kind, turn: u64, ear: Option<Ear>) -> Option<Taken> {
        let mut state = self.lock();
        loop {
            if state.quit {
                return None;
            }
            if state.turn != turn {
                return Some(Taken::Turn(state.turn, state.origin));
            }
            let mut rests_in = None;
            if let Some(Ear { track, tune, rests }) = ear {
                if self.sound.lost.load(Ordering::Acquire) {
                    return Some(Taken::Repair);
                }
                if let Some(rest) = state.rest_due(rests) {
                    return Some(Taken::Rest(rest));
                }
                rests_in = state.rests_in().filter(|_| rests == Some(false));
                if let Some(picked) = state.picked.1.filter(|picked| *picked != track) {
                    return Some(Taken::Voice(picked));
                }
                if state.tune != tune {
                    return Some(Taken::Tune(state.tune));
                }
            }
            if let Some((at, packet)) = state.lane(kind).packets.pop_front() {
                if let Some(packet) = &packet {
                    state.weight = state.weight.saturating_sub(packet.size());
                }
                self.change.notify_all();
                return Some(Taken::Packet(at, packet));
            }
            if kind == Kind::Sound && state.soundless(self.sound.ring.lock().expect("sound").end()) {
                return Some(Taken::Silence);
            }
            state = match rests_in {
                Some(left) => self.nap(state, left),
                None => self.wait(state),
            };
        }
    }

    fn go(&self, state: &mut State, seconds: f64) {
        state.begin(seconds);
        state.seek = Some(seconds);
        state.asked = Some(Instant::now());
        state.hurry = true;
        if state.stage != Stage::Opening {
            self.stop.store(1, Ordering::Release);
        }
        self.stop_back.store(1, Ordering::Release);
        self.sound.ring.lock().expect("sound").clear(seconds);
        self.sound.clock.jump(seconds);
        self.change.notify_all();
    }

    fn leap(&self, state: &mut State, seconds: f64) {
        if !state.near(seconds) {
            return self.go(state, seconds);
        }
        state.skim(seconds);
        state.asked = Some(Instant::now());
        self.sound.clock.jump(seconds);
        self.sound.ring.lock().expect("sound").skip_to(seconds);
        self.change.notify_all();
    }

    fn finish(&self, kind: Kind, turn: u64) {
        let mut state = self.lock();
        if state.turn != turn {
            return;
        }
        if kind == Kind::Video
            && let Some(before) = state.before.take()
        {
            state.shots.push_back(before);
        }
        if kind == Kind::Video && !state.seen {
            state.stage = Stage::Failed("The picture of this video can't be decoded.".into());
            state.quit = true;
        }
        state.lane(kind).done = true;
        self.change.notify_all();
        drop(state);
        if let Some(early) = self.early.as_ref().filter(|_| kind == Kind::Video) {
            early.end(turn);
        }
    }

    fn give_shot(&self, shot: Shot, turn: u64) -> bool {
        let mut state = self.lock();
        while state.turn == turn && !state.quit && shot.look.at > state.target && state.shots.len() >= FRAMES {
            state = self.wait(state);
        }
        if state.turn != turn || state.quit {
            return false;
        }
        state.seen = true;
        state.decoded = shot.look.at;
        if shot.look.at <= state.target {
            state.before = Some(shot);
            return true;
        }
        let before = state.before.take();
        let wants = self.early.as_ref().filter(|early| early.wants());
        let early = wants.map(|early| (early, before.as_ref().map(Shot::again), shot.again()));
        if let Some(before) = before {
            state.shots.push_back(before);
        }
        state.shots.push_back(shot);
        if state.script.active {
            self.change.notify_all();
        }
        drop(state);
        if let Some((early, before, shot)) = early {
            for shot in before.into_iter().chain([shot]) {
                early.give(turn, shot.look.at, shot.look.lasts, shot);
            }
        }
        true
    }

    fn write(&self, mut writer: Writer) {
        loop {
            let mut state = self.lock();
            let job = loop {
                if state.quit {
                    return;
                }
                match state.job() {
                    Some(job) => break job,
                    None => state = self.wait(state),
                }
            };
            drop(state);
            match job {
                Job::Adjust(setting) => {
                    if let Err(error) = writer.adjust(setting) {
                        eprintln!("showing no subtitles: {error:#}");
                    }
                    self.lock().outdate(0., f64::MAX);
                }
                Job::Jumped => writer.jumped(),
                Job::Read(track, packet) => {
                    if let Some((from, to)) = writer.read(track, &packet, false) {
                        self.lock().outdate(from, to);
                    }
                }
                Job::Earlier(track, packet) => {
                    if let Some((from, to)) = writer.read(track, &packet, true) {
                        self.lock().outdate(from, to);
                    }
                    self.change.notify_all();
                }
                Job::Now(at) => {
                    let words = writer.draw(at);
                    self.lock().written(at, words, true);
                }
                Job::Next(at) => {
                    let words = writer.draw(at);
                    self.lock().written(at, words, false);
                }
            }
        }
    }

    fn give_sound(&self, desk: &mut Desk, at: f64) -> bool {
        let mut state = self.lock();
        loop {
            if state.turn != desk.turn || state.quit || state.picked.1 != Some(desk.track) {
                return false;
            }
            if state.tune != desk.tune {
                return true;
            }
            let lost = self.sound.lost.load(Ordering::Acquire);
            if !desk.splice && !lost && self.ahead() > SOUND_AHEAD {
                if let Some(rest) = state.rest_due(desk.ear().rests) {
                    drop(state);
                    if let Err(error) = self.rest_speaker(desk, rest) {
                        eprintln!("opening the sound output again: {error:#}");
                        return false;
                    }
                    if desk.made.is_empty() {
                        return true;
                    }
                    state = self.lock();
                    continue;
                }
                state = self.nap(state, NAP);
                continue;
            }
            let mut ring = self.sound.ring.lock().expect("sound");
            ring.set_speed(desk.tune.speed);
            if desk.splice {
                let point = at.max(self.sound.clock.now() + SPLICE * desk.tune.speed);
                if at + ring.lasting(desk.made.len()) <= point {
                    return true;
                }
                ring.cut_after(point);
                desk.splice = false;
            }
            if at - ring.end() <= PATCH {
                ring.push(Some(at), &desk.made);
                return true;
            }
            let filled = ring.end() + PATCH;
            ring.push(Some(filled), &[]);
        }
    }

    fn speak(&self, desk: &mut Desk, heard: &Heard) -> bool {
        if desk.next.is_some_and(|next| (heard.at - next).abs() > GAP) && !self.hush(desk) {
            return false;
        }
        let at = heard.at - desk.voice.lag();
        desk.made.clear();
        desk.voice.source(heard.channels);
        desk.voice.surround(&heard.mixed.stereo, &heard.mixed.centre, &mut desk.made);
        desk.next = Some(heard.at + desk.lasts(heard));
        desk.made.is_empty() || self.give_sound(desk, at)
    }

    fn hush(&self, desk: &mut Desk) -> bool {
        let Some(at) = desk.next.map(|next| next - desk.voice.lag()) else {
            return true;
        };
        desk.made.clear();
        desk.voice.finish(&mut desk.made);
        desk.made.is_empty() || self.give_sound(desk, at)
    }

    fn retune(&self, desk: &mut Desk, tune: Settings, over: bool) {
        desk.voice.clear();
        desk.voice.set(tune);
        (desk.tune, desk.next) = (tune, desk.kept.front().map(|heard| heard.at).or(desk.next));
        desk.splice |= self.ahead() > 0.;
        let kept = std::mem::take(&mut desk.kept);
        let all = kept.iter().all(|heard| self.speak(desk, heard));
        desk.kept = kept;
        if over && all {
            self.hush(desk);
        }
    }

    fn soften(&self, helper: &mut Helper, shot: Shot) -> Shot {
        let on = self.soften.load(Ordering::Acquire);
        if on != helper.on {
            (helper.on, helper.failed, helper.softener) = (on, 0, None);
            *self.softening.lock().expect("softening") = soften::Status { on, ..Default::default() };
        }
        if !on || helper.failed >= MOST_FAILED || shot.ends() <= self.lock().target {
            return shot;
        }
        let kept = shot.again();
        let done = match &mut helper.softener {
            Some(softener) => softener.soften(shot),
            missing => Softener::new(&helper.device).and_then(|new| missing.insert(new).soften(shot)),
        };
        match done {
            Ok((shot, softened)) => {
                helper.failed = 0;
                self.softening.lock().expect("softening").softened += softened as u64;
                shot
            }
            Err(error) => {
                helper.failed += 1;
                if helper.failed == MOST_FAILED {
                    eprintln!("not softening flashes: {error:#}");
                    helper.softener = None;
                    self.softening.lock().expect("softening").trouble = Some(format!("{error:#}"));
                }
                kept
            }
        }
    }

    fn keep_up(&self, pace: &mut Pace, decoder: &mut Decoder, at: f64) -> bool {
        let mut state = self.lock();
        let now = self.sound.clock.now();
        let Some(late) = state.late(at, now).filter(|_| self.sound.clock.running()) else { return false };
        let (was, told) = (pace.hurries, pace.told);
        pace.follow(late, Instant::now());
        if pace.told != told {
            state.notice = Some(TOO_HEAVY.into());
        }
        let skipped = late > FAR_BEHIND && state.skip_to_key(now);
        drop(state);
        if was != pace.hurries {
            decoder.hurry(pace.hurries);
        }
        if skipped {
            self.change.notify_all();
        }
        skipped
    }

    fn video(&self, mut decoder: Decoder, device: Device) {
        let mut helper = Helper { device, softener: None, on: false, failed: 0 };
        let (mut turn, mut next) = (0, 0.);
        let mut pace = Pace::default();
        while let Some(taken) = self.take(Kind::Video, turn, None) {
            let packet = match taken {
                Taken::Packet(at, packet) => {
                    if packet.is_some() && self.keep_up(&mut pace, &mut decoder, at) {
                        decoder.flush();
                        if let Some(softener) = &mut helper.softener {
                            softener.clear();
                        }
                        continue;
                    }
                    packet
                }
                Taken::Turn(now, origin) => {
                    decoder.flush();
                    if let Some(softener) = &mut helper.softener {
                        softener.clear();
                    }
                    (turn, next) = (now, origin);
                    continue;
                }
                _ => continue,
            };
            let mut current = true;
            for _ in 0..ROUNDS {
                let taken = decoder.send(packet.as_ref());
                while let Some(frame) = decoder.receive() {
                    let Some((frame, mut look)) = decoder.look(frame).filter(|_| current) else { continue };
                    if look.at == UNKNOWN {
                        look.at = next;
                    }
                    next = look.at + if look.lasts > 0. { look.lasts } else { PLAIN_FRAME };
                    let shot = self.soften(&mut helper, Shot::new(Kept::Frame(frame), look));
                    current = self.give_shot(shot, turn);
                }
                if taken || !current {
                    break;
                }
            }
            if packet.is_none() && current {
                self.finish(Kind::Video, turn);
            }
        }
    }

    fn desk(&self, rate: u32, track: i32) -> Result<Desk> {
        self.sound.lost.store(false, Ordering::Release);
        let speaker = Speaker::open(&self.sound);
        if let Err(error) = &speaker
            && !self.sound.absent.load(Ordering::Acquire)
        {
            eprintln!("playing without sound: {error:#}");
            self.lock().notice = Some(NO_SPEAKER.into());
        }
        let speaker = speaker.ok();
        let rate = speaker.as_ref().map_or(rate, |speaker| speaker.rate);
        self.sound.absent.store(speaker.is_none(), Ordering::Release);
        self.sound.resting.store(false, Ordering::Release);
        if speaker.is_none() {
            self.sound.lost.store(false, Ordering::Release);
        }
        let tune = self.lock().tune;
        let mut voice = Voice::new(rate);
        voice.set(tune);
        Ok(Desk {
            speaker,
            mixer: Mixer::new(rate)?,
            voice,
            tune,
            kept: VecDeque::new(),
            made: Vec::new(),
            next: Some(0.),
            turn: 0,
            track,
            splice: false,
            rate,
            tried: Instant::now(),
            rests: false,
        })
    }

    fn rest_speaker(&self, desk: &mut Desk, rest: bool) -> Result<()> {
        let Some(speaker) = &desk.speaker else { return Ok(()) };
        desk.rests = rest;
        if rest {
            self.sound.resting.store(speaker.rest(), Ordering::Release);
            return Ok(());
        }
        if let Err(error) = speaker.wake() {
            eprintln!("opening the sound output again: {error:#}");
            return self.reopen(desk);
        }
        self.sound.resting.store(false, Ordering::Release);
        Ok(())
    }

    fn reopen(&self, desk: &mut Desk) -> Result<()> {
        desk.speaker = None;
        let new = self.desk(desk.rate, desk.track)?;
        *desk = Desk { turn: desk.turn, next: desk.next, ..new };
        Ok(())
    }

    fn hear(&self, mut voices: Vec<(i32, Decoder)>, voice: i32) -> Result<()> {
        let mut desk = self.desk(PLAIN_RATE, voice)?;
        let mut over = false;
        while let Some(taken) = self.take(Kind::Sound, desk.turn, Some(desk.ear())) {
            if desk.speaker.is_none() && desk.tried.elapsed() > SPEAKER_AGAIN {
                self.reopen(&mut desk)?;
            }
            if let Taken::Voice(picked) = taken {
                desk.take_over(picked);
            }
            let Some((_, decoder)) = voices.iter_mut().find(|(track, _)| *track == desk.track) else {
                bail!("no such sound track");
            };
            let packet = match taken {
                Taken::Packet(_, packet) => packet,
                Taken::Turn(turn, origin) => {
                    decoder.flush();
                    desk.begin(turn, origin);
                    over = false;
                    continue;
                }
                Taken::Voice(_) => {
                    decoder.flush();
                    over = false;
                    continue;
                }
                Taken::Tune(tune) => {
                    self.retune(&mut desk, tune, over);
                    continue;
                }
                Taken::Silence => {
                    let end = self.sound.ring.lock().expect("sound").end();
                    desk.made.clear();
                    self.give_sound(&mut desk, end + PATCH);
                    continue;
                }
                Taken::Repair => {
                    self.reopen(&mut desk)?;
                    continue;
                }
                Taken::Rest(rest) => {
                    self.rest_speaker(&mut desk, rest)?;
                    continue;
                }
            };
            let mut current = true;
            for _ in 0..ROUNDS {
                let taken = decoder.send(packet.as_ref());
                while let Some(frame) = decoder.receive() {
                    let Some(mixed) = desk.mixer.mix(&frame).filter(|_| current) else { continue };
                    let known = decoder.time_of(&frame).or(desk.next);
                    let at = known.unwrap_or_else(|| self.sound.ring.lock().expect("sound").end());
                    let heard = Heard { at, mixed, channels: Mixer::channels(&frame) };
                    current = self.speak(&mut desk, &heard);
                    desk.keep(heard, self.sound.clock.now());
                }
                if taken || !current {
                    break;
                }
            }
            if packet.is_none() && current && self.hush(&mut desk) {
                over = true;
                self.finish(Kind::Sound, desk.turn);
            }
        }
        Ok(())
    }

    fn look_back(&self, video: i32, titles: &[(i32, bool)]) {
        let mut media = None;
        let mut state = self.lock();
        loop {
            let idle = Instant::now() + BACK_IDLE;
            while !state.quit && (state.script.look_back.is_none() || state.awaiting()) {
                state = if media.is_some() { self.nap(state, LOOK_UP) } else { self.wait(state) };
                if Instant::now() > idle {
                    media = None;
                }
            }
            if state.quit {
                return;
            }
            let Some(target) = state.script.look_back.take() else { continue };
            let late = state.script.setting.delay.max(0.);
            let (from, floor) = (state.script.known_from(target), (target - late - LOOK_BACK).max(0.));
            if from <= floor {
                continue;
            }
            let (turn, picked, link) = (state.turn, state.script.setting.picked, state.link.clone());
            self.stop_back.store(0, Ordering::Release);
            state.back_until = Some(Instant::now() + BACK_TIME);
            drop(state);
            if media.is_none() {
                media = Media::open(&link.0, &link.1, self.stop_back.clone()).ok();
            }
            let read = media.as_mut().is_some_and(|media| {
                media.want(video, true);
                for (track, always) in titles {
                    media.want(*track, *always || picked == Some(*track));
                }
                self.read_back(media, video, (floor, from), turn)
            });
            if !read {
                media = None;
            }
            state = self.lock();
            if state.turn == turn {
                state.back_until = None;
                if read {
                    add_run(&mut state.script.runs, (floor, from));
                }
            }
        }
    }

    fn read_back(&self, media: &mut Media, video: i32, (floor, until): (f64, f64), turn: u64) -> bool {
        if media.seek(floor).is_err() {
            return false;
        }
        loop {
            let (packet, track) = match media.read() {
                Ok(Read::Packet(packet, track)) => (packet, track),
                Ok(Read::End) => return true,
                _ => return false,
            };
            if track == video {
                if media.time_of(&packet) >= until {
                    return true;
                }
                continue;
            }
            let mut state = self.lock();
            while !state.quit && state.turn == turn && state.script.earlier.len() >= MOST_EARLIER {
                state = self.wait(state);
            }
            if state.quit || state.turn != turn {
                return false;
            }
            state.script.earlier.push_back((track, packet));
            self.change.notify_all();
        }
    }

    fn open(&self) -> Result<Media> {
        let state = self.lock();
        ensure!(!state.quit, "closed");
        self.stop.store(0, Ordering::Release);
        let link = state.link.clone();
        drop(state);
        Media::open(&link.0, &link.1, self.stop.clone())
    }

    fn rest(&self, error: &Error, tries: u32, hard: u32) -> Result<()> {
        let mut state = self.lock();
        let web = state.link.0.starts_with("http");
        let (words, limit) = explain(&format!("{error:#}"), web, state.stage == Stage::Opening);
        let until = Instant::now() + (FIRST_REST * (1 << tries.min(5))).min(LONGEST_REST);
        state.trouble = Some(words.to_string());
        state.hurry = false;
        while !state.quit && !state.hurry {
            if hard > limit && self.stuck(&state) {
                bail!(words);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self.nap(state, left.min(LOOK_UP));
        }
        Ok(())
    }

    fn start(
        self: &Arc<Self>,
        media: &mut Media,
        wanted: &Wanted,
        device: &Device,
        threads: &mut Vec<JoinHandle<()>>,
    ) -> Result<Plan> {
        let tracks = media.tracks();
        let of = |kind: Kind| tracks.iter().filter(move |track| track.kind == kind).map(|track| track.index);
        let video = pick(&tracks, Kind::Video);
        let mut voices: Vec<(i32, Decoder)> = Vec::new();
        for track in of(Kind::Sound).take(MOST_VOICES) {
            match media.decoder(track, None) {
                Ok(decoder) => voices.push((track, decoder)),
                Err(error) => eprintln!("leaving out a sound track: {error:#}"),
            }
        }
        let heard: Vec<i32> = voices.iter().map(|(track, _)| *track).collect();
        let mute = heard.is_empty() && of(Kind::Sound).next().is_some();
        let (first_sound, first_titles) = {
            let mut state = self.lock();
            (state.first_sound.take(), state.first_titles.take())
        };
        let chosen = first_sound.into_iter().chain(choose::sound(&tracks, wanted.voice));
        let usual = chosen.into_iter().find(|track| heard.contains(track));
        let sound = usual.or(heard.first().copied());
        if video.is_none() && sound.is_none() {
            bail!("This file has no video or sound.");
        }
        let titles = first_titles.unwrap_or_else(|| choose::titles(&tracks, sound, wanted));
        let notice = if first_titles.is_none() { choose::notice(&tracks, titles, wanted) } else { None };
        let decoder = video.map(|track| media.decoder(track, Some(device)).context("the video can't be decoded"));
        let decoder = decoder.transpose()?;
        let subtitles: Vec<i32> = of(Kind::Subtitles).collect();
        let draft = video.map(|_| Draft::new(media, &subtitles));
        let mut plan = Plan {
            always: video.into_iter().chain(heard.iter().copied()).collect(),
            drawn: draft.as_ref().map(Draft::drawn).unwrap_or_default(),
            shape: shape(&tracks),
        };
        let mut spawn = |name: &str, work: Box<dyn FnOnce(Arc<Core>) + Send>| -> Result<()> {
            let core = self.clone();
            threads.push(std::thread::Builder::new().name(name.into()).spawn(move || work(core))?);
            Ok(())
        };
        if let Some(draft) = &draft {
            plan.always.extend(draft.wants(None).iter().filter(|(_, always)| *always).map(|(track, _)| *track));
        }
        {
            let facts = media.facts(&tracks);
            let mut state = self.lock();
            state.video.active = video.is_some();
            state.sound.active = sound.is_some();
            state.voices = heard;
            state.picked = (video, sound);
            state.length = facts.length;
            state.facts = Some(facts);
            if draft.is_some() {
                state.script.active = true;
                state.script.changed = true;
                state.script.setting.picked = titles;
                state.notice = mute.then(|| NO_VOICE.to_string()).or(notice);
                state.script.setting.storage = tracks
                    .iter()
                    .find(|track| Some(track.index) == video)
                    .map_or((0, 0), |track| (track.size.0.max(0) as u32, track.size.1.max(0) as u32));
            }
        }
        if let Some(decoder) = decoder {
            let device = device.clone();
            spawn("video decode", Box::new(move |core| core.video(decoder, device)))?;
        }
        if let Some(sound) = sound {
            spawn(
                "sound decode",
                Box::new(move |core| {
                    if let Err(error) = core.hear(voices, sound) {
                        eprintln!("playing without sound: {error:#}");
                        core.sound.resting.store(false, Ordering::Release);
                        let mut state = core.lock();
                        state.go_silent();
                        state.notice = Some(NO_VOICE.into());
                        drop(state);
                        core.change.notify_all();
                    }
                }),
            )?;
        }
        if let (Some(video), Some(draft)) = (video, draft) {
            let lanes = draft.wants(None);
            if !lanes.is_empty() {
                spawn("earlier subtitles", Box::new(move |core| core.look_back(video, &lanes)))?;
            }
            spawn(
                "subtitles",
                Box::new(move |core| match draft.writer() {
                    Ok(writer) => core.write(writer),
                    Err(error) => {
                        eprintln!("playing without subtitles: {error:#}");
                        core.lock().go_wordless();
                        core.change.notify_all();
                    }
                }),
            )?;
        }
        let mut state = self.lock();
        state.tracks = tracks;
        state.stage = Stage::Ready;
        state.trouble = None;
        if let Some(target) = state.seek {
            let within = state.within(target);
            self.go(&mut state, within);
        }
        Ok(plan)
    }

    fn work(self: &Arc<Self>, wanted: &Wanted, device: &Device) -> Result<()> {
        super::library::ready().map_err(|why| anyhow!(why))?;
        let mut tries = 0;
        let mut media = loop {
            match self.open() {
                Ok(media) => break media,
                Err(_) if self.lock().quit => return Ok(()),
                Err(error) => {
                    tries += 1;
                    self.rest(&error, tries, tries)?;
                }
            }
        };
        let mut threads = Vec::new();
        let done = match self.start(&mut media, wanted, device, &mut threads) {
            Ok(plan) => Reader::new(self, media, plan).run(),
            Err(error) => Err(error),
        };
        self.lock().quit = true;
        self.stop_back.store(1, Ordering::Release);
        self.change.notify_all();
        for thread in threads {
            let _ = thread.join();
        }
        self.sound.clock.run(false);
        done
    }
}

impl<'a> Reader<'a> {
    fn new(core: &'a Core, mut media: Media, plan: Plan) -> Self {
        for track in &plan.always {
            media.want(*track, true);
        }
        Self {
            core,
            plan,
            media: Some(media),
            target: 0.,
            place: None,
            indexed: false,
            reached: HashMap::new(),
            heard_to: UNKNOWN,
            behind: HashMap::new(),
            tries: 0,
            hard: 0,
        }
    }

    fn run(mut self) -> Result<()> {
        let (mut ended, mut cut) = (false, false);
        loop {
            let mut state = self.core.lock();
            while !state.quit && state.seek.is_none() && (ended || state.full()) {
                state = self.core.wait(state);
            }
            if state.quit {
                return Ok(());
            }
            if let Some(target) = state.seek.take() {
                self.core.stop.store(0, Ordering::Release);
                (self.target, self.place) = (target, Some(target));
                (self.tries, self.hard) = (0, 0);
                self.reached.clear();
                self.heard_to = UNKNOWN;
                self.behind.clear();
                (ended, cut) = (false, false);
            }
            let (turn, length) = (state.turn, state.length);
            drop(state);
            let read = self.next(turn);
            if self.core.stopped() {
                if !self.indexed {
                    self.media = None;
                }
                continue;
            }
            match read {
                Ok(Read::Packet(packet, track)) => self.give(packet, track, turn),
                Ok(Read::Interrupted) => {}
                Ok(Read::End) if self.ends_early(length) => {
                    cut = self.mend(&anyhow!(ENDS_EARLY)).is_err();
                    ended = cut;
                }
                Ok(Read::End) => ended = true,
                Err(error) => self.mend(&error)?,
            }
            if ended {
                let mut state = self.core.lock();
                state.trouble = None;
                if state.turn == turn {
                    state.cut = cut;
                    state.receive_end();
                    self.core.change.notify_all();
                }
            }
        }
    }

    fn next(&mut self, turn: u64) -> Result<Read> {
        let opened = self.media.is_none();
        if opened {
            self.indexed = false;
            self.media = Some(self.reopen()?);
            if self.core.lock().seek.is_some() {
                return Ok(Read::Interrupted);
            }
        }
        let media = self.media.as_mut().context("the file isn't open")?;
        let titles = self.core.lock().script.setting.picked;
        for track in &self.plan.drawn {
            media.want(*track, titles == Some(*track));
        }
        if let Some(place) = self.place.filter(|place| !opened || *place > 0.) {
            if let Err(error) = media.seek(place) {
                if self.tries == 0 || !format!("{error:#}").contains("not permitted") {
                    return Err(error);
                }
                self.media = Some(self.reopen()?);
                self.place = None;
                self.behind.clear();
                self.core.read_from_start(turn);
                return Ok(Read::Interrupted);
            }
            if self.core.stopped() {
                return Ok(Read::Interrupted);
            }
            self.indexed = true;
        }
        self.place = None;
        media.read()
    }

    fn reopen(&self) -> Result<Media> {
        let mut media = self.core.open()?;
        ensure!(shape(&media.tracks()) == self.plan.shape, CHANGED);
        for track in &self.plan.always {
            media.want(*track, true);
        }
        Ok(media)
    }

    fn give(&mut self, packet: Packet, track: i32, turn: u64) {
        let at = self.media.as_ref().map_or(UNKNOWN, |media| media.time_of(&packet));
        if let Some(seen) = self.behind.get(&track) {
            if at <= *seen {
                return;
            }
            self.behind.remove(&track);
        }
        self.reached.insert(track, at);
        self.heard_to = self.media.as_ref().map_or(at, |media| media.end_of(&packet)).max(self.heard_to);
        (self.tries, self.hard) = (0, 0);
        let mut state = self.core.lock();
        if state.turn == turn {
            state.trouble = None;
            state.receive(track, at, packet, self.core.sound.clock.now());
            self.core.change.notify_all();
        }
    }

    fn far(&self) -> f64 {
        self.reached.values().copied().fold(UNKNOWN, f64::max)
    }

    fn ends_early(&self, length: f64) -> bool {
        let far = if self.reached.is_empty() { self.target } else { self.far().max(self.heard_to) };
        far != UNKNOWN && far < length - SHORT_BY
    }

    fn mend(&mut self, error: &Error) -> Result<()> {
        self.tries += 1;
        self.media = None;
        if self.place.is_none() {
            let video = self.core.lock().picked.0;
            let from = video.and_then(|video| self.reached.get(&video).copied()).unwrap_or_else(|| self.far());
            if self.reached.is_empty() {
                self.place = Some(self.target);
            } else if from == UNKNOWN {
                let now = self.core.sound.clock.now();
                self.core.go(&mut self.core.lock(), now);
            } else {
                self.place = Some((from - RESUME_BACK).max(0.));
                self.behind = self.reached.clone();
            }
        }
        let web = self.core.lock().link.0.starts_with("http");
        let heals = explain(&format!("{error:#}"), web, false).1 == u32::MAX;
        self.hard = if heals { 0 } else { self.hard + 1 };
        self.core.rest(error, self.tries, self.hard)
    }
}

impl Core {
    fn read_from_start(&self, turn: u64) {
        let mut state = self.lock();
        if state.turn == turn {
            let target = state.target;
            state.begin(target);
            state.origin = 0.;
            state.script.look_back = None;
            self.change.notify_all();
        }
    }
}

fn explain(error: &str, web: bool, opening: bool) -> (&'static str, u32) {
    let says = |parts: &[&str]| parts.iter().any(|part| error.contains(part));
    let soft = if web && !opening { u32::MAX } else { SOFT_TRIES };
    let refused = if web && !opening { RENEW_TRIES } else { HARD_TRIES };
    if says(&["returned 404", "No such file"]) {
        ("The video isn't there anymore.", refused)
    } else if says(&["returned 401", "returned 403", "Permission denied"]) {
        ("Opening this video isn't allowed.", refused)
    } else if says(&["Invalid data"]) {
        ("This file is damaged or isn't a video.", HARD_TRIES)
    } else if says(&[CHANGED]) {
        ("The video changed. Open it again.", HARD_TRIES)
    } else if says(&[ENDS_EARLY]) {
        ("The rest of the video isn't here yet.", HARD_TRIES)
    } else if says(&["returned 4XX"]) {
        (UNREADABLE, refused)
    } else if says(&["Server returned"]) {
        ("The server can't send the video right now.", soft)
    } else if web {
        ("The connection to the video broke.", if opening { HARD_TRIES } else { u32::MAX })
    } else {
        (UNREADABLE, SOFT_TRIES)
    }
}

fn shape(tracks: &[Track]) -> Vec<(Kind, String)> {
    tracks.iter().map(|track| (track.kind, track.codec.clone())).collect()
}

fn pick(tracks: &[Track], kind: Kind) -> Option<i32> {
    let all = || tracks.iter().filter(|track| track.kind == kind);
    all().find(|track| track.default).or_else(|| all().next()).map(|track| track.index)
}

impl Flow {
    pub fn open(from: Source, device: Device, early: Option<Feeder<Shot>>) -> Result<Self> {
        let Source { url, headers, volume, wanted } = from;
        let core = Arc::new(Core {
            state: Mutex::new(State { link: (url, headers), playing: true, fresh: true, ..State::default() }),
            change: Condvar::new(),
            stop: Arc::new(AtomicI32::new(0)),
            stop_back: Arc::new(AtomicI32::new(0)),
            sound: Arc::new(Sound::new()),
            early,
            soften: AtomicBool::new(false),
            softening: Mutex::new(soften::Status::default()),
        });
        core.sound.volume.store(volume.to_bits(), Ordering::Relaxed);
        let reader = std::thread::Builder::new().name("video read".into()).spawn({
            let core = core.clone();
            move || {
                if let Err(error) = core.work(&wanted, &device) {
                    core.lock().stage = Stage::Failed(format!("{error:#}"));
                }
            }
        })?;
        Ok(Self { core, reader: Mutex::new(Some(reader)) })
    }

    pub fn tick(&self) -> Tick {
        let core = &self.core;
        let clock = &core.sound.clock;
        clock.beat();
        let mut state = core.lock();
        let patient = state.awaiting() && state.asked.is_some_and(|asked| asked.elapsed() < PATIENCE);
        if let Some(wish) = state.wish.filter(|_| !patient) {
            core.leap(&mut state, wish);
        }
        if state.back_until.take_if(|until| Instant::now() > *until).is_some() {
            core.stop_back.store(1, Ordering::Release);
        }
        if core.sound.lost.load(Ordering::Acquire) {
            core.change.notify_all();
        }
        core.sound.pass(state.tune.speed);
        let ahead = core.ahead();
        if !state.playing {
            clock.run(false);
        } else if !clock.running() {
            if state.can_start(clock.now(), ahead) && !core.sound.resting.load(Ordering::Acquire) {
                state.dry = false;
                clock.run(true);
            }
        } else if state.starved(clock.now(), ahead) {
            state.dry = true;
            clock.run(false);
        }
        let now = clock.now();
        let due = if state.playing { now } else { f64::MIN };
        let shot = state.next_shot(due);
        if let Some(shot) = &shot {
            core.change.notify_all();
            if !state.playing && state.wish.is_none() && shot.look.at > now + EARLY {
                clock.jump(shot.look.at);
                core.sound.ring.lock().expect("sound").skip_to(shot.look.at);
            }
        } else if !state.ended && state.playing && state.over(now, ahead) {
            state.ended = true;
            state.plays(false);
            core.change.notify_all();
            clock.run(false);
        }
        let moment = Moment { turn: state.turn, now, running: clock.running() };
        Tick { shot, words: state.script.ready.take(), moment }
    }

    fn adjust(&self, change: impl FnOnce(&mut Setting)) -> bool {
        let mut state = self.core.lock();
        let before = state.script.setting.clone();
        change(&mut state.script.setting);
        let changed = state.script.setting != before;
        if changed {
            state.script.changed = true;
            self.core.change.notify_all();
        }
        changed
    }

    pub fn set_room(&self, room: (u32, u32), film: Tones) {
        self.adjust(|setting| (setting.room, setting.film) = (room, Some(film)));
    }

    pub fn set_wish(&self, wish: Wish) {
        self.adjust(|setting| setting.wish = wish);
    }

    pub fn set_delay(&self, delay: f64) {
        self.adjust(|setting| setting.delay = delay);
    }

    pub fn set_own(&self, own: Vec<Own>) {
        self.adjust(|setting| setting.own = own);
    }

    pub fn set_titles(&self, track: Option<i32>) {
        {
            let mut state = self.core.lock();
            if state.stage == Stage::Opening {
                state.first_titles = Some(track);
                return;
            }
        }
        if self.adjust(|setting| setting.picked = track) && self.is_drawn(track) {
            let mut state = self.core.lock();
            state.script.run = None;
            state.script.runs.clear();
            let now = self.core.sound.clock.now();
            self.core.go(&mut state, now);
        }
    }

    pub fn fonts_came(&self) {
        self.adjust(|setting| setting.fonts += 1);
    }

    fn is_drawn(&self, track: Option<i32>) -> bool {
        let state = self.core.lock();
        state.tracks.iter().any(|other| Some(other.index) == track && PICTURES.contains(&other.codec.as_str()))
    }

    pub fn set_sound(&self, track: i32) {
        let mut state = self.core.lock();
        if state.stage == Stage::Opening {
            state.first_sound = Some(track);
        } else if state.picked.1 != Some(track) && state.voices.contains(&track) {
            state.switch_voice(track, self.core.sound.clock.now());
            self.core.change.notify_all();
        }
    }

    pub fn renew(&self, url: String) {
        let mut state = self.core.lock();
        state.link.0 = url;
        state.hurry = true;
        self.core.change.notify_all();
    }

    pub fn next_due(&self) -> Option<Duration> {
        if !self.core.sound.clock.running() {
            return None;
        }
        let state = self.core.lock();
        let next = state.shots.front()?;
        let left = (next.look.at - EARLY - self.core.sound.clock.now()) / state.tune.speed;
        Some(Duration::from_secs_f64(left.clamp(0., 1.)))
    }

    pub fn rests(&self) -> bool {
        let state = self.core.lock();
        !state.playing && state.stage == Stage::Ready && !state.awaiting() && state.wish.is_none()
    }

    pub fn tune(&self) -> Settings {
        self.core.lock().tune
    }

    pub fn may_have_letters(&self) -> bool {
        let state = self.core.lock();
        let known = state.tracks.iter().any(|track| track.kind == Kind::Video);
        known && state.script.setting.own.is_empty() && state.tracks.iter().all(|track| track.kind != Kind::Subtitles)
    }

    pub fn set_tune(&self, tune: Settings) {
        let mut state = self.core.lock();
        let tune = tune.sane();
        if state.tune != tune {
            state.tune = tune;
            self.core.change.notify_all();
        }
    }

    pub fn notice(&self) -> Option<String> {
        self.core.lock().notice.take()
    }

    pub fn facts(&self) -> Option<FileFacts> {
        self.core.lock().facts.clone()
    }

    pub fn status(&self) -> Status {
        let state = self.core.lock();
        let running = self.core.sound.clock.running();
        let seconds = self.core.sound.clock.now();
        let read_to = if state.all_read { state.length } else { state.video.read_to.max(state.sound.read_to) };
        Status {
            stage: state.stage.clone(),
            seconds: if state.length > 0. { seconds.clamp(0., state.length) } else { seconds.max(0.) },
            length: state.length,
            read_to: read_to.max(0.),
            playing: state.playing,
            waiting: state.playing && !running && !self.core.sound.resting.load(Ordering::Acquire),
            ready: running || state.ended || state.can_start(seconds, self.core.ahead()),
            trouble: state.trouble.clone().filter(|_| self.core.stuck(&state)),
            ended: state.ended,
            cut: state.cut,
            dropped: state.dropped,
            tracks: state.tracks.clone(),
            picked: state.picked,
            titles: state.script.setting.picked,
        }
    }

    pub fn aim(&self) -> f64 {
        let state = self.core.lock();
        state.wish.unwrap_or_else(|| self.core.sound.clock.now())
    }

    pub fn set_soften(&self, soften: bool) {
        self.core.soften.store(soften, Ordering::Release);
    }

    pub fn softening(&self) -> soften::Status {
        self.core.softening.lock().expect("softening").clone()
    }

    pub fn set_playing(&self, playing: bool) {
        let mut state = self.core.lock();
        if playing && state.ended {
            self.core.go(&mut state, 0.);
        }
        state.plays(playing);
        if !playing {
            self.core.sound.clock.run(false);
        }
        self.core.change.notify_all();
    }

    pub fn seek(&self, seconds: f64) {
        let mut state = self.core.lock();
        if matches!(state.stage, Stage::Failed(_)) || !seconds.is_finite() {
            return;
        }
        let to = state.within(seconds);
        let patient = state.awaiting() && state.asked.is_some_and(|asked| asked.elapsed() < PATIENCE);
        if state.stage == Stage::Ready && patient {
            state.wish = Some(to);
            self.core.sound.clock.jump(to);
        } else {
            self.core.leap(&mut state, to);
        }
    }

    pub fn step_frame(&self, forward: bool) {
        let mut state = self.core.lock();
        if state.playing || state.stage != Stage::Ready || state.awaiting() {
            return;
        }
        if forward {
            let over = state.video.done && state.shots.is_empty();
            state.fresh = !over;
        } else if let Some(shown) = state.script.shown.filter(|shown| *shown > 0.) {
            self.core.go(&mut state, (shown - HAIR).max(0.));
        }
    }

    pub fn set_volume(&self, volume: f32) {
        self.core.sound.volume.store(volume.to_bits(), Ordering::Relaxed);
    }

    pub fn close(&self) {
        self.core.lock().quit = true;
        self.core.stop.store(1, Ordering::Release);
        self.core.stop_back.store(1, Ordering::Release);
        self.core.change.notify_all();
        let reader = self.reader.lock().expect("video reader").take();
        if let Some(reader) = reader {
            let _ = reader.join();
        }
    }
}

impl Drop for Flow {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(index: i32, kind: Kind, default: bool) -> Track {
        Track {
            index,
            kind,
            size: (0, 0),
            channels: 2,
            default,
            forced: false,
            rate: 0.,
            codec: String::new(),
            language: String::new(),
            title: String::new(),
        }
    }

    #[test]
    fn the_marked_track_wins_over_the_first() {
        let tracks = [track(0, Kind::Video, false), track(1, Kind::Sound, false), track(2, Kind::Sound, true)];
        assert_eq!(pick(&tracks, Kind::Video), Some(0));
        assert_eq!(pick(&tracks, Kind::Sound), Some(2));
        assert_eq!(pick(&tracks, Kind::Subtitles), None);
    }

    #[test]
    fn playing_waits_for_both_picture_and_sound() {
        let mut state = State { stage: Stage::Ready, ..State::default() };
        state.sound.active = true;
        assert!(!state.can_start(0., 0.05));
        assert!(state.can_start(0., 0.2));
        state.video.active = true;
        assert!(!state.can_start(0., 0.2));
        state.video.done = true;
        assert!(state.can_start(0., 0.2));
        state.wish = Some(40.);
        assert!(!state.can_start(0., 0.2));
    }

    #[test]
    fn after_running_dry_it_collects_a_few_seconds_first() {
        let mut state = State { stage: Stage::Ready, dry: true, ..State::default() };
        state.sound.active = true;
        state.sound.read_to = 21.;
        assert!(!state.can_start(20., 0.5));
        state.sound.read_to = 23.;
        assert!(state.can_start(20., 0.5));
        state.sound.read_to = 21.;
        state.all_read = true;
        assert!(state.can_start(20., 0.5));
    }

    #[test]
    fn the_sound_output_rests_after_a_long_pause_and_wakes_with_play() {
        let Some(long_ago) = Instant::now().checked_sub(SPEAKER_RESTS) else { return };
        let mut state = State { stage: Stage::Ready, ..State::default() };
        state.plays(false);
        assert_eq!(state.rest_due(Some(false)), None);
        state.still = Some(long_ago);
        assert_eq!(state.rest_due(Some(false)), Some(true));
        assert_eq!(state.rest_due(Some(true)), None);
        assert_eq!(state.rest_due(None), None);

        state.begin(40.);
        assert_eq!(state.rest_due(Some(true)), None);
        state.plays(false);
        assert_eq!(state.rest_due(Some(false)), Some(true));
        state.plays(true);
        assert_eq!(state.rest_due(Some(true)), Some(false));
        assert_eq!(state.rest_due(Some(false)), None);
    }

    #[test]
    fn a_change_while_paused_draws_the_shown_picture_again() {
        let mut state = State::default();
        state.script.active = true;
        state.script.shown = Some(10.);
        assert!(state.job().is_none());
        state.outdate(12., 14.);
        assert!(state.job().is_none());
        state.outdate(9., 11.);
        assert!(matches!(state.job(), Some(Job::Now(at)) if at == 10.));
        state.written(10., Words::none(), true);
        assert!(state.job().is_none());
        assert!(state.script.ready.is_some());
    }

    #[test]
    fn a_jump_looks_back_for_lines_that_already_began() {
        let mut state = State::default();
        state.script.active = true;
        state.begin(20.);
        assert_eq!(state.script.look_back, Some(20.));
        assert!(matches!(state.job(), Some(Job::Jumped)));
        assert!(state.job().is_none());
        state.begin(0.);
        assert_eq!(state.script.look_back, None);
    }

    #[test]
    fn a_part_already_read_is_not_read_again_for_its_lines() {
        let mut state = State::default();
        state.script.run = Some((0., 61.));
        assert_eq!(state.script.known_from(50.), 0.);
        state.begin(200.);
        assert_eq!(state.script.runs, [(0., 60.)]);
        assert_eq!(state.script.known_from(50.), 0.);
        assert_eq!(state.script.known_from(200.), 200.);
        state.script.run = Some((190., 240.));
        assert_eq!(state.script.known_from(200.), 190.);
        add_run(&mut state.script.runs, (170., 190.));
        assert_eq!(state.script.known_from(200.), 170.);
        add_run(&mut state.script.runs, (55., 175.));
        assert_eq!(state.script.runs, [(0., 190.)]);
        assert_eq!(state.script.known_from(200.), 0.);
    }

    #[test]
    fn words_for_a_picture_already_gone_are_dropped() {
        let mut state = State::default();
        state.script.shown = Some(10.);
        state.script.stale = true;
        state.written(9., Words::none(), true);
        assert!(state.script.stale && state.script.ready.is_none());
    }

    #[test]
    fn it_ends_only_when_everything_was_heard_and_seen() {
        let mut state = State { stage: Stage::Ready, shown_until: 10., ..State::default() };
        state.video.active = true;
        state.sound.active = true;
        state.video.done = true;
        state.sound.done = true;
        assert!(!state.over(9.5, 0.));
        assert!(!state.over(10.5, 0.3));
        assert!(state.over(10.5, 0.));
    }

    #[test]
    fn reading_goes_on_while_one_side_is_empty() {
        let mut state = State { weight: ENOUGH + 1, ..State::default() };
        state.video.active = true;
        state.video.packets.push_back((UNKNOWN, None));
        assert!(state.full());
        state.sound.active = true;
        assert!(!state.full());
        state.video.read_to = 11.;
        assert!(state.full());
        state.video.read_to = 3.;
        state.weight = MOST;
        assert!(state.full());
    }

    #[test]
    fn a_part_without_sound_or_picture_does_not_stop_the_film() {
        let mut state = State { stage: Stage::Ready, ..State::default() };
        state.video.active = true;
        state.sound.active = true;
        state.video.read_to = 14.;
        assert!(state.soundless(3.));
        assert!(!state.soundless(12.));
        state.all_read = true;
        assert!(!state.soundless(3.));
        state.sound.read_to = 40.;
        assert!(!state.starved(30., 0.5) && state.can_start(30., 0.5));
        assert!(state.starved(38., 0.5));
    }

    fn shown_for(film: f64, screen: f64, seconds: f64) -> (Vec<usize>, usize) {
        let (mut dice, mut shown, mut skipped) = (7u64, Vec::new(), 0);
        let mut jitter = |most: f64| {
            dice = dice.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (dice >> 33) as f64 / (1u64 << 31) as f64 * most
        };
        let (mut time, mut free_at, mut next) = (0., 0., 0);
        while time < seconds {
            let now = time + jitter(0.0006) - 0.0003;
            let at = |frame: usize| (frame as f64 / film * 1000.).round() / 1000.;
            if !is_due(at(next), now, false) {
                time += (at(next) - EARLY - now).clamp(0.0005, 0.008) + jitter(0.0006);
                continue;
            }
            while is_due(at(next + 1), now, true) {
                next += 1;
                skipped += 1;
            }
            let ready = f64::max(time, free_at) + 0.0005 + jitter(0.0008);
            let refresh = (ready * screen).ceil();
            shown.push(refresh as usize);
            (free_at, time, next) = (refresh / screen, ready, next + 1);
        }
        (shown.windows(2).map(|two| two[1] - two[0]).collect(), skipped)
    }

    #[test]
    fn frames_are_neither_doubled_nor_skipped() {
        for (film, screen) in [(23.976, 60.), (23.976, 120.), (23.976, 239.76), (25., 60.), (59.94, 60.), (60., 120.)] {
            let (each, skipped) = shown_for(film, screen, 600.);
            let usual = (screen / film).round() as usize;
            assert_eq!(skipped, 0, "{film} at {screen}");
            assert!(each.iter().all(|count| count.abs_diff(usual) <= 1), "{film} at {screen}");
        }
        assert!(shown_for(60., 60., 600.).0.iter().all(|count| *count == 1));
        assert!(shown_for(60., 59.94, 600.).1 <= 37);
    }

    #[test]
    fn a_broken_connection_heals_and_a_missing_file_does_not() {
        assert_eq!(explain("I/O error", true, false).1, u32::MAX);
        assert_eq!(explain("Error number -138 occurred", true, true).1, HARD_TRIES);
        assert_eq!(explain("Server returned 5XX Server Error reply", true, true).1, SOFT_TRIES);
        assert_eq!(explain("Server returned 5XX Server Error reply", true, false).1, u32::MAX);
        assert_eq!(explain("Server returned 404 Not Found", true, true).1, HARD_TRIES);
        assert_eq!(explain("Server returned 404 Not Found", true, false).1, RENEW_TRIES);
        assert_eq!(explain("I/O error", false, false), (UNREADABLE, SOFT_TRIES));
        let refused = "Server returned 4XX Client Error, but not one of 40{0,1,3,4}";
        assert_eq!(explain(refused, true, false), (UNREADABLE, RENEW_TRIES));
    }

    #[test]
    fn a_slow_decoder_leaves_pictures_out_and_keeps_the_sound() {
        let mut state = State { stage: Stage::Ready, shown_until: 10., decoded: 10., ..State::default() };
        state.video.active = true;
        assert!(state.starved(10.5, 0.5));
        state.video.packets.push_back((10.1, None));
        assert!(!state.starved(10.5, 0.5));
        assert_eq!(state.late(10.1, 10.5), Some(0.5));
        assert!(state.late(40., 30.).is_some_and(|late| late < 0.));
        state.fresh = true;
        assert_eq!(state.late(10.1, 10.5), None);
    }

    #[test]
    fn it_hurries_while_late_and_says_so_the_second_time() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut pace = Pace::default();
        pace.follow(0.1, start);
        assert!(!pace.hurries);
        pace.follow(0.3, after(1));
        pace.follow(-0.1, after(5));
        assert!(pace.hurries && !pace.told);
        pace.follow(-0.1, after(12));
        assert!(!pace.hurries);
        pace.follow(0.3, after(20));
        assert!(pace.hurries && pace.told);
    }
}
