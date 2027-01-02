#[cfg_attr(any(feature = "cross", not(windows)), path = "../cross/smooth_brush.rs")]
mod brush;
#[cfg_attr(any(feature = "cross", not(windows)), path = "../cross/smooth_engine.rs")]
mod engine;
mod letters;
#[cfg(test)]
mod letters_cases;
mod plan;
#[cfg_attr(any(feature = "cross", not(windows)), path = "../cross/smooth_share.rs")]
mod share;

use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{Ordering, fence};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};

use super::film::Bright;
use super::gpu::{Gpu, Target, View};
use engine::{Engine, Library, Stream};
use letters::{Letters, Put};
use plan::{Can, Care, Change, Kind, Line, Pace, Part, Rest, Rhythm, Span, WINDOW, Window};
use share::{Canvas, Fence, card, is_lost, memory};

pub use brush::Brush;
pub use engine::Files;
pub use plan::{Due, Entry, Rate, choices, chosen, hint};
pub use share::Pen;

const INPUTS: usize = 6;
const KEPT: usize = 3;
const INBOX: usize = 5;
const TUNINGS: usize = 8;
const MISSES: u32 = 12;
const NAP: Duration = Duration::from_millis(20);
const LONGEST_CLOSE: Duration = Duration::from_millis(400);
const BREATH: Duration = Duration::from_secs(1);
const PAUSED: f64 = 0.25;
const LONGEST_CRAWL: f64 = 3.;
const CALM: f64 = 1.;
const NO_MORE: &str = "this screen can't show more frames than the episode has";
const TOO_FAST: &str = "not needed at this speed on this screen";
const NO_ROOM: &str = "too little free memory on the graphics card";
const RESET: &str = "the graphics card was reset";

pub const TOO_SLOW: &str = concat!("Smooth motion turned itself off: ", here!(), " was falling behind.");

static ALONE: Mutex<()> = Mutex::new(());
static PRECISE: Mutex<Option<Rest>> = Mutex::new(None);

type Size = (u32, u32);

pub trait Drawer: 'static {
    type Shot: Send + 'static;

    fn size(&self, shot: &Self::Shot) -> Result<Size, String>;

    fn is_hdr(&self, shot: &Self::Shot) -> bool;

    fn draw(&mut self, gpu: &Gpu, shot: &Self::Shot, target: &Target, bright: Option<Bright>) -> Result<f64>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wish {
    pub on: bool,
    pub rate: Rate,
    pub held: bool,
    pub speed: f64,
    pub screen: f64,
    pub sharper: bool,
    pub letters: bool,
    pub bright: Option<Bright>,
}

impl Default for Wish {
    fn default() -> Self {
        Self {
            on: false,
            rate: Rate::Auto,
            held: false,
            speed: 1.,
            screen: 0.,
            sharper: false,
            letters: false,
            bright: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Off,
    Starting,
    On,
    Idle(String),
    Missing(String),
    Failed(String),
    Slow,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub stage: Stage,
    pub fps: f64,
    pub shown: u32,
    pub source: Option<f64>,
    pub precise: bool,
    pub deep: bool,
    pub held: bool,
    pub card: String,
    pub library: String,
    pub late: u64,
    pub skipped: u64,
    pub lost: u64,
    pub sharper_down: u32,
}

impl Status {
    pub fn text(&self) -> String {
        match &self.stage {
            Stage::Off => "Off".into(),
            Stage::Starting => "Starting".into(),
            Stage::Idle(why) => format!("Not used, {why}"),
            Stage::Missing(file) => format!("Off, {file} is missing"),
            Stage::Failed(why) => format!("Stopped, it couldn't run: {why}"),
            Stage::Slow => concat!("Off for this episode, ", here!(), " fell behind").into(),
            Stage::On => {
                let mut parts = vec!["On".to_string(), format!("{:.0} fps", self.fps)];
                if self.deep {
                    parts.push("HDR".into());
                }
                if self.precise {
                    parts.push("precise".into());
                }
                if self.held {
                    parts.push("held drawings smoothed".into());
                }
                if self.late > 0 {
                    parts.push(format!("{} not ready in time", self.late));
                }
                parts.push(self.card.clone());
                parts.join(" · ")
            }
        }
    }
}

#[derive(Clone)]
pub struct Picture {
    canvas: Arc<Canvas>,
    letters: Option<Arc<Put>>,
    light: Light,
    pub size: Size,
    pub shape: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Light {
    Plain,
    Hdr(Option<Bright>),
}

impl Light {
    fn fits(self, film_is_hdr: bool, screen: Option<Bright>) -> bool {
        match self {
            Self::Plain => true,
            Self::Hdr(bright) => film_is_hdr && bright == screen,
        }
    }

    fn bright(self) -> Option<Bright> {
        match self {
            Self::Plain => None,
            Self::Hdr(bright) => bright,
        }
    }
}

impl Picture {
    pub fn fits(&self, film_is_hdr: bool, screen: Option<Bright>) -> bool {
        self.light.fits(film_is_hdr, screen)
    }

    pub fn view(&self) -> &View {
        &self.canvas.view
    }

    pub fn finish(&self, gpu: &Gpu, brush: &mut Option<Brush>) -> Result<()> {
        let Some(letters) = &self.letters else {
            return Ok(());
        };
        if brush.is_none() {
            *brush = Some(Brush::new(gpu)?);
        }
        brush.as_ref().map_or(Ok(()), |brush| letters.onto(gpu, brush, &self.canvas))
    }
}

enum Given<S> {
    Frame { turn: u64, at: f64, lasts: f64, fresh: bool, shot: S },
    End { turn: u64 },
}

struct Watch {
    window: Window,
    began: Instant,
    last: Option<Instant>,
    calm: Instant,
    shown: u32,
    counted: Instant,
}

impl Watch {
    fn new(now: Instant) -> Self {
        Self { window: Window::default(), began: now, last: None, calm: now, shown: 0, counted: now }
    }

    fn settle(&mut self, now: Instant) {
        self.window = Window::default();
        self.began = now;
        self.calm = now + Duration::from_secs_f64(CALM);
    }
}

struct State<S> {
    wish: Wish,
    stop: bool,
    over: bool,
    halted: bool,
    leave: bool,
    open: bool,
    turn: u64,
    asked: f64,
    ended: bool,
    gap: bool,
    inbox: VecDeque<Given<S>>,
    line: Line<Picture>,
    done: Option<Arc<Fence>>,
    care: Care,
    watch: Watch,
    status: Status,
}

struct Core<S> {
    state: Mutex<State<S>>,
    change: Condvar,
}

impl<S> State<S> {
    fn wanted(&self) -> bool {
        self.wish.on && !self.halted && !self.stop && !self.leave
    }

    fn change(&mut self, wish: Wish) {
        let before = std::mem::replace(&mut self.wish, wish);
        if wish.rate != before.rate || wish.screen != before.screen {
            self.care = Care::default();
        }
        if !wish.on {
            self.shut();
            (self.halted, self.leave) = (false, true);
            self.line.clear();
            self.status = Status::default();
        } else if !before.on {
            self.status.stage = Stage::Starting;
        } else if self.status.stage == Stage::Slow && (wish.rate, wish.held) != (before.rate, before.held) {
            (self.halted, self.leave) = (false, true);
            self.care = Care::default();
            self.status.stage = Stage::Starting;
        }
    }

    fn begin(&mut self) -> bool {
        self.leave = false;
        self.wanted()
    }

    fn arrive(&mut self, turn: u64) -> bool {
        if turn > self.turn {
            self.turn = turn;
            self.ended = false;
            self.inbox.clear();
            self.line.clear();
            self.watch.settle(Instant::now());
        }
        turn == self.turn
    }

    fn shut(&mut self) {
        self.open = false;
        self.inbox.clear();
    }

    fn halt(&mut self, stage: Stage) {
        self.shut();
        self.halted = true;
        self.line.clear();
        (self.status.stage, self.status.shown) = (stage, 0);
    }

    fn put(&mut self, given: Given<S>) {
        if self.inbox.len() >= INBOX {
            self.watch.window.lost += self.inbox.len() as u32;
            self.status.lost += self.inbox.len() as u64;
            self.inbox.clear();
            self.gap = true;
            return;
        }
        self.inbox.push_back(given);
    }

    fn pace(&self, source: f64) -> Pace {
        plan::pace(self.wish.rate, self.wish.screen, source * self.wish.speed, self.care.down)
    }

    fn follows(&self, moment: Moment) -> bool {
        moment.running && moment.turn == self.turn && self.wanted()
    }

    fn crawls(&self, went_on: f64) -> bool {
        let step = self.watch.last.map_or(0., |last| last.elapsed().as_secs_f64());
        (PAUSED..LONGEST_CRAWL).contains(&step) && (step * 0.5..step * 1.5).contains(&went_on)
    }

    fn see(&mut self, shown: bool, made: bool, plain: bool, crawls: bool, passed: plan::Passed) {
        let now = Instant::now();
        self.status.late += passed.late as u64;
        self.status.skipped += passed.skipped as u64;
        let step = self.watch.last.replace(now).map_or(0., |last| now.duration_since(last).as_secs_f64());
        if step > PAUSED && !crawls {
            self.watch.settle(now);
            (self.watch.shown, self.watch.counted) = (0, now);
        }
        self.watch.shown += shown as u32;
        let counted = now.duration_since(self.watch.counted).as_secs_f64();
        if counted >= 1. {
            self.status.shown = (self.watch.shown as f64 / counted).round() as u32;
            (self.watch.shown, self.watch.counted) = (0, now);
        }
        if self.status.stage != Stage::On || now < self.watch.calm || self.ended {
            self.watch.began = now;
            self.watch.window = Window::default();
            return;
        }
        let window = &mut self.watch.window;
        window.asked += step;
        window.made += made as u32;
        window.late += passed.late;
        window.skipped += passed.skipped;
        if plain || crawls {
            window.bare += step;
        }
        if now.duration_since(self.watch.began).as_secs_f64() >= WINDOW {
            self.judge(now);
        }
    }

    fn judge(&mut self, now: Instant) {
        let window = std::mem::take(&mut self.watch.window);
        self.watch.began = now;
        let source = self.status.source.unwrap_or_default() * self.wish.speed;
        let can = Can {
            precise: self.status.precise,
            rate: plan::can_drop(self.wish.rate, self.wish.screen, source, self.care.down),
            sharper: self.wish.sharper,
        };
        let Some(change) = self.care.judge(&window, can) else {
            return;
        };
        self.watch.settle(now);
        match change {
            Change::PreciseOff => rest_precise(),
            Change::SharperDown => self.status.sharper_down += 1,
            Change::Stop => self.halt(Stage::Slow),
            Change::RateDown | Change::RateUp => {}
        }
    }
}

impl<S> Core<S> {
    fn lock(&self) -> MutexGuard<'_, State<S>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn nap<'a>(&self, state: MutexGuard<'a, State<S>>, longest: Duration) -> MutexGuard<'a, State<S>> {
        self.change.wait_timeout(state, longest).unwrap_or_else(PoisonError::into_inner).0
    }

    fn give(&self, turn: u64, given: impl FnOnce(bool) -> Given<S>) {
        let mut state = self.lock();
        if !state.arrive(turn) || !state.open || !state.wanted() {
            return;
        }
        let fresh = std::mem::take(&mut state.gap);
        state.put(given(fresh));
        self.change.notify_all();
    }

    fn end(&self, turn: u64) {
        self.give(turn, |_| Given::End { turn });
        let mut state = self.lock();
        state.ended |= state.turn == turn;
    }

    fn goes_on(&self, turn: u64) -> bool {
        let state = self.lock();
        state.turn == turn && state.wanted()
    }

    fn hold_on(&self, turn: u64) -> bool {
        let state = self.nap(self.lock(), NAP);
        state.turn == turn && state.wanted()
    }

    fn add(&self, turn: u64, entry: Entry<Picture>) -> bool {
        let mut state = self.lock();
        let current = state.turn == turn && state.wanted();
        if current {
            state.line.add(entry);
        }
        current
    }

    fn say(&self, stage: Stage) {
        let mut state = self.lock();
        if state.wanted() && state.status.stage != stage {
            state.status.stage = stage;
        }
    }
}

fn clock() -> f64 {
    static BORN: OnceLock<Instant> = OnceLock::new();
    BORN.get_or_init(Instant::now).elapsed().as_secs_f64()
}

fn rest_precise() {
    let mut rest = PRECISE.lock().unwrap_or_else(PoisonError::into_inner);
    rest.get_or_insert_default().start(clock());
}

fn precise_allowed() -> bool {
    let rest = PRECISE.lock().unwrap_or_else(PoisonError::into_inner);
    rest.is_none_or(|rest| rest.over(clock()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    size: Size,
    precise: bool,
    held: bool,
    letters: bool,
    deep: bool,
}

impl Key {
    fn places(self) -> usize {
        INPUTS + usize::from(self.letters)
    }

    fn pictures(self) -> usize {
        self.places() * (1 + usize::from(self.letters))
    }
}

struct Pool {
    stream: Stream,
    letters: Option<Letters>,
    key: Key,
    ins: Vec<Arc<Canvas>>,
    outs: Vec<Arc<Canvas>>,
    read: Vec<u64>,
    free: Vec<usize>,
}

fn is_free<T>(canvas: &Arc<T>) -> bool {
    let free = Arc::strong_count(canvas) == 1;
    fence(Ordering::Acquire);
    free
}

impl Pool {
    fn open(gpu: &Gpu, engine: &Rc<Engine>, key: Key, outputs: usize) -> Result<Self> {
        let stream = Stream::open(engine, key.size, key.precise, key.held, key.deep)?;
        let places = key.places();
        let letters = key.letters.then(|| Letters::new(gpu, key.size, places, key.deep)).transpose()?;
        let mut pool = Self { stream, letters, key, ins: vec![], outs: vec![], read: vec![0; places], free: vec![] };
        for _ in 0..places {
            let canvas = Canvas::new(gpu, key.size, key.deep)?;
            ensure!(pool.stream.add_input(&canvas)? == pool.ins.len(), "a source picture got a wrong place");
            pool.ins.push(Arc::new(canvas));
        }
        pool.grow(gpu, outputs)?;
        pool.stream.warm_up()?;
        Ok(pool)
    }

    fn grow(&mut self, gpu: &Gpu, outputs: usize) -> Result<()> {
        while self.outs.len() < outputs {
            let canvas = Canvas::new(gpu, self.key.size, self.key.deep)?;
            ensure!(self.stream.add_output(&canvas)? == self.outs.len(), "a made picture got a wrong place");
            self.free.push(self.outs.len());
            self.outs.push(Arc::new(canvas));
        }
        Ok(())
    }

    fn is_free(&self, place: usize) -> bool {
        is_free(&self.ins[place]) && self.letters.as_ref().is_none_or(|letters| letters.is_free(place))
    }

    fn own(&self, place: usize) -> Arc<Canvas> {
        self.letters.as_ref().map_or_else(|| self.ins[place].clone(), |letters| letters.own(place))
    }

    fn unused(&self) -> Vec<usize> {
        (0..self.outs.len()).filter(|at| is_free(&self.outs[*at])).collect()
    }
}

#[derive(Clone, Copy, Debug)]
struct Past {
    slot: usize,
    at: f64,
    lasts: f64,
    kind: Kind,
    shape: f64,
    light: Light,
}

struct Session<D: Drawer> {
    core: Arc<Core<D::Shot>>,
    gpu: Gpu,
    drawer: D,
    pen: Pen,
    pool: Option<Pool>,
    engine: Rc<Engine>,
    sent: Fence,
    done: Arc<Fence>,
    at_sent: u64,
    at_done: u64,
    turn: u64,
    rhythm: Rhythm,
    past: VecDeque<Past>,
    misses: u32,
}

impl<D: Drawer> Session<D> {
    fn open(core: &Arc<Core<D::Shot>>, gpu: &Gpu, files: &Files, drawer: &dyn Fn(&Gpu) -> Result<D>) -> Result<Self> {
        let library = Library::open(files)?;
        let (name, id) = card(gpu)?;
        let (sent, done) = (Fence::new(gpu)?, Arc::new(Fence::new(gpu)?));
        let speaks = format!("{}.{}", library.speaks.0, library.speaks.1);
        let engine = Engine::open(gpu, library, files, &id, &done)?;
        let pen = Pen::new(gpu)?;
        let gpu = gpu.clone();
        let drawer = drawer(&gpu)?;
        let mut state = core.lock();
        state.done = Some(done.clone());
        (state.status.card, state.status.library) = (name, speaks);
        state.open = true;
        let turn = state.turn;
        drop(state);
        Ok(Self {
            core: core.clone(),
            gpu,
            drawer,
            pen,
            pool: None,
            engine,
            sent,
            done,
            at_sent: 0,
            at_done: 0,
            turn,
            rhythm: Rhythm::default(),
            past: VecDeque::new(),
            misses: 0,
        })
    }

    fn run(&mut self) -> Result<()> {
        loop {
            let mut state = self.core.lock();
            let given = loop {
                if !state.wanted() {
                    return Ok(());
                }
                match state.inbox.pop_front() {
                    Some(given) => break given,
                    None => state = self.core.change.wait(state).unwrap_or_else(PoisonError::into_inner),
                }
            };
            drop(state);
            match given {
                Given::Frame { turn, at, lasts, fresh, shot } => {
                    if fresh || turn != self.turn {
                        self.restart(turn)?;
                    }
                    self.frame(at, lasts, shot)?;
                }
                Given::End { turn } if turn == self.turn => self.end()?,
                Given::End { .. } => {}
            }
        }
    }

    fn restart(&mut self, turn: u64) -> Result<()> {
        self.turn = turn;
        self.rhythm.jumped();
        self.forget()
    }

    fn forget(&mut self) -> Result<()> {
        self.past.clear();
        match &self.pool {
            Some(pool) => pool.stream.reset(),
            None => Ok(()),
        }
    }

    fn rest(&mut self, why: impl Into<String>) -> Result<()> {
        self.core.say(Stage::Idle(why.into()));
        self.forget()
    }

    fn frame(&mut self, at: f64, lasts: f64, shot: D::Shot) -> Result<()> {
        if !at.is_finite() {
            return Ok(());
        }
        if self.past.back().is_some_and(|past| at <= past.at) {
            self.restart(self.turn)?;
        }
        let size = match self.drawer.size(&shot) {
            Ok(size) => size,
            Err(why) => return self.rest(why),
        };
        self.rhythm.note(at, lasts);
        let source = self.rhythm.rate();
        let (pace, held, letters, faster, bright) = {
            let mut state = self.core.lock();
            state.status.source = self.rhythm.known();
            let wish = state.wish;
            (state.pace(source), wish.held, wish.letters, wish.speed > 1., wish.bright)
        };
        let light = if self.drawer.is_hdr(&shot) { Light::Hdr(bright) } else { Light::Plain };
        let deep = light.bright().is_some();
        if !pace.adds() {
            return self.rest(if faster { TOO_FAST } else { NO_MORE });
        }
        let precise = plan::wants_precise(size) && precise_allowed();
        let same = self.pool.as_ref().is_some_and(|pool| {
            let stays_plain = precise && !pool.key.precise && !self.past.is_empty();
            pool.key == Key { size, precise: precise && !stays_plain, held, letters, deep }
        });
        if !same {
            drop(shot);
            return self.refill(Key { size, precise, held, letters, deep }, source);
        }
        self.show_pace(pace);
        let Some(slot) = self.empty_input()? else {
            return Ok(());
        };
        let Some(pool) = &self.pool else {
            return Ok(());
        };
        let (into, before) = (&pool.ins[slot], self.past.back().map(|past| past.slot));
        let drawn = self.pen.draw(|gpu| match &pool.letters {
            None => self.drawer.draw(gpu, &shot, &into.target, light.bright()),
            Some(letters) => {
                let shape = self.drawer.draw(gpu, &shot, letters.target(slot), light.bright())?;
                letters.lift(gpu, before, slot, into)?;
                Ok(shape)
            }
        });
        drop(shot);
        let shape = match drawn {
            Ok(shape) => shape,
            Err(error) => {
                self.misses += 1;
                if self.misses >= MISSES || is_lost(&self.gpu) {
                    return Err(error);
                }
                return self.restart(self.turn);
            }
        };
        self.misses = 0;
        if !self.settle()? {
            return Ok(());
        }
        let kind = match (self.past.back(), &self.pool) {
            (Some(past), Some(pool)) => pool.stream.compare(past.slot, slot)?,
            _ => Kind::Moving,
        };
        self.advance(Past { slot, at, lasts, kind, shape, light }, pace, source)
    }

    fn end(&mut self) -> Result<()> {
        let Some(last) = self.past.back().copied().filter(|_| self.past.len() > 1) else {
            return self.restart(self.turn);
        };
        let Some(slot) = self.empty_input()? else {
            return Ok(());
        };
        if let Some(pool) = &self.pool {
            match &pool.letters {
                None => pool.ins[slot].copy_from(&self.gpu, &pool.ins[last.slot]),
                Some(letters) => self.pen.draw(|gpu| {
                    letters.repeat(gpu, last.slot, slot);
                    letters.lift(gpu, Some(last.slot), slot, &pool.ins[slot])
                })?,
            }
        }
        if !self.settle()? {
            return Ok(());
        }
        let source = self.rhythm.rate();
        let pace = self.core.lock().pace(source);
        let lasts = if last.lasts > 0. { last.lasts } else { 1. / source };
        self.advance(Past { slot, at: last.at + lasts, kind: Kind::Held, ..last }, pace, source)?;
        self.restart(self.turn)
    }

    fn show_pace(&self, pace: Pace) {
        let (precise, deep) = self.pool.as_ref().map_or((false, false), |pool| (pool.key.precise, pool.key.deep));
        let mut state = self.core.lock();
        if !state.wanted() {
            return;
        }
        state.status.fps = pace.fps();
        (state.status.precise, state.status.deep) = (precise, deep);
        state.status.held = state.wish.held;
        if state.status.stage != Stage::On {
            state.status.stage = Stage::On;
            state.watch.settle(Instant::now());
        }
    }

    fn fits(&self, key: Key, outputs: usize) -> bool {
        let needed = plan::card_room(key.size, key.pictures() + outputs, key.deep);
        memory(&self.gpu).is_none_or(|(used, budget)| used.saturating_add(needed) <= budget)
    }

    fn refill(&mut self, key: Key, source: f64) -> Result<()> {
        {
            let mut state = self.core.lock();
            state.shut();
            if state.status.stage != Stage::On && state.wanted() {
                state.status.stage = Stage::Starting;
            }
        }
        self.past.clear();
        self.pool = None;
        let outputs = loop {
            let mut state = self.core.lock();
            let (wish, down) = (state.wish, state.care.down);
            let outputs = plan::room_for(state.pace(source), source * wish.speed, key.held);
            drop(state);
            if self.fits(key, outputs) {
                break Some(outputs);
            }
            if !plan::can_drop(wish.rate, wish.screen, source * wish.speed, down) {
                break None;
            }
            state = self.core.lock();
            state.care.down = down + 1;
        };
        if let Some(outputs) = outputs {
            self.pool = Some(Pool::open(&self.gpu, &self.engine, key, outputs)?);
        }
        let mut state = self.core.lock();
        state.open = true;
        state.watch.settle(Instant::now());
        drop(state);
        if outputs.is_none() { self.rest(NO_ROOM) } else { self.restart(self.turn) }
    }

    fn empty_input(&self) -> Result<Option<usize>> {
        let Some(pool) = &self.pool else {
            return Ok(None);
        };
        let slot = loop {
            let kept = |slot: usize| self.past.iter().any(|past| past.slot == slot);
            let busy: Vec<u32> =
                (0..pool.ins.len()).filter(|at| kept(*at) || !pool.is_free(*at)).map(|at| at as u32).collect();
            if busy.len() < pool.ins.len()
                && let Some(slot) = pool.stream.next_input(&busy).filter(|slot| *slot < pool.ins.len())
            {
                break slot;
            }
            if !self.core.hold_on(self.turn) {
                return Ok(None);
            }
        };
        let ready = self.done.wait(pool.read[slot], || !self.core.goes_on(self.turn))?;
        Ok(ready.then_some(slot))
    }

    fn settle(&mut self) -> Result<bool> {
        let unused = self.pool.as_ref().map(Pool::unused).unwrap_or_default();
        self.at_sent += 1;
        self.sent.mark(self.at_sent)?;
        let settled = self.sent.wait(self.at_sent, || self.core.lock().stop)?;
        if let Some(pool) = &mut self.pool
            && settled
        {
            pool.free = unused;
        }
        Ok(settled)
    }

    fn empty_output(&mut self) -> Result<Option<usize>> {
        loop {
            let pool = self.pool.as_mut().context("no pictures")?;
            if let Some(out) = pool.free.pop() {
                return Ok(Some(out));
            }
            if pool.unused().is_empty() {
                if self.core.hold_on(self.turn) {
                    continue;
                }
                return Ok(None);
            }
            if !self.settle()? {
                return Ok(None);
            }
        }
    }

    fn finish(&mut self) -> Result<u64> {
        self.at_done += 1;
        self.engine.finish(self.at_done)?;
        if let Some(pool) = &mut self.pool {
            for past in &self.past {
                pool.read[past.slot] = self.at_done;
            }
        }
        Ok(self.at_done)
    }

    fn advance(&mut self, next: Past, pace: Pace, source: f64) -> Result<()> {
        let speed = self.core.lock().wish.speed;
        let pool = self.pool.as_mut().context("no pictures")?;
        let key = pool.key;
        pool.grow(&self.gpu, plan::room_for(pace, source * speed, key.held))?;
        let ready = pool.stream.push(next.slot, next.at)?;
        self.past.push_back(next);
        self.finish()?;
        if let Some(ready) = ready {
            let base = self.past.iter().position(|past| past.slot == ready.base);
            let pair = base.and_then(|at| Some((*self.past.get(at)?, *self.past.get(at + 1)?)));
            let Some((start, end)) = pair else {
                bail!("FlyHigh named an unknown source frame");
            };
            self.fill(start, end, ready.replaced, pace, speed)?;
        }
        while self.past.len() > KEPT {
            self.past.pop_front();
        }
        Ok(())
    }

    fn fill(&mut self, start: Past, end: Past, replaced: bool, pace: Pace, speed: f64) -> Result<()> {
        let span = Span { start: start.at, end: end.at, kind: end.kind };
        let moments = plan::moments(span, pace, speed);
        {
            let mut state = self.core.lock();
            if state.turn != self.turn || !state.wanted() {
                return Ok(());
            }
            state.line.reach(span, moments.first().map(|(at, _)| *at));
        }
        let (shape, mut first) = (start.shape, true);
        let letters = self.pool.as_ref().and_then(|pool| pool.letters.as_ref());
        let still = letters.filter(|_| span.kind != Kind::Cut).map(|letters| letters.put(start.slot, end.slot));
        for (at, part) in moments {
            let share = match part {
                Part::Own => 0.,
                Part::Made(share) => share,
            };
            let made = if part != Part::Own || replaced { self.make(share)? } else { None };
            let (canvas, value) = match (made, &self.pool) {
                (Some(made), _) => made,
                (None, Some(pool)) if first => (pool.own(start.slot), 0),
                _ if self.core.goes_on(self.turn) => continue,
                _ => return Ok(()),
            };
            first = false;
            let size = self.pool.as_ref().map(|pool| pool.key.size).unwrap_or_default();
            let letters = still.as_ref().filter(|_| value > 0).map(|put| Arc::new(put.another()));
            let picture = Picture { canvas, letters, light: start.light, size, shape };
            if !self.core.add(self.turn, Entry { at, value, made: value > 0, picture }) {
                return Ok(());
            }
        }
        Ok(())
    }

    fn make(&mut self, share: f32) -> Result<Option<(Arc<Canvas>, u64)>> {
        let Some(out) = self.empty_output()? else {
            return Ok(None);
        };
        let pool = self.pool.as_mut().context("no pictures")?;
        if !pool.stream.make(share, out)? {
            pool.free.push(out);
            return Ok(None);
        }
        let canvas = pool.outs[out].clone();
        Ok(Some((canvas, self.finish()?)))
    }
}

struct Over<S>(Arc<Core<S>>);

impl<S> Drop for Over<S> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.shut();
        state.line.clear();
        state.over = true;
        self.0.change.notify_all();
    }
}

fn alone<S>(core: &Core<S>) -> Option<MutexGuard<'static, ()>> {
    loop {
        match ALONE.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(guard)) => return Some(guard.into_inner()),
            Err(TryLockError::WouldBlock) => {}
        }
        if !core.nap(core.lock(), NAP).wanted() {
            return None;
        }
    }
}

fn rest_a_moment<S>(core: &Core<S>) {
    let until = Instant::now() + BREATH;
    let mut state = core.lock();
    while state.wanted() && Instant::now() < until {
        state = core.nap(state, NAP);
    }
}

fn tidy(folder: &Path) {
    let Ok(inside) = std::fs::read_dir(folder) else { return };
    let mut kept: Vec<_> = inside
        .flatten()
        .filter(|file| {
            let name = file.file_name();
            ["tune-", "stages-", "costs-"].iter().any(|start| name.to_string_lossy().starts_with(start))
        })
        .filter_map(|file| Some((file.metadata().ok()?.modified().ok()?, file.path())))
        .collect();
    kept.sort();
    for (_, old) in kept.iter().rev().skip(TUNINGS) {
        let _ = std::fs::remove_file(old);
    }
}

fn work<D: Drawer>(core: &Arc<Core<D::Shot>>, gpu: &Gpu, files: &Files, drawer: &dyn Fn(&Gpu) -> Result<D>) {
    tidy(&files.tuning);
    let mut failed = false;
    loop {
        let mut state = core.lock();
        loop {
            failed &= !state.leave;
            if state.begin() {
                break;
            }
            if state.stop {
                return;
            }
            state = core.change.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        if let Some(file) = files.missing() {
            state.halt(Stage::Missing(file.into()));
            continue;
        }
        state.status.stage = Stage::Starting;
        drop(state);
        let Some(_guard) = alone(core) else { continue };
        let ran = Session::open(core, gpu, files, drawer).and_then(|mut session| session.run());
        let mut state = core.lock();
        state.shut();
        state.line.clear();
        state.done = None;
        let Err(error) = ran else { continue };
        if !state.wanted() {
            continue;
        }
        if is_lost(gpu) {
            state.halt(Stage::Failed(RESET.into()));
        } else if std::mem::replace(&mut failed, true) {
            state.halt(Stage::Failed(format!("{error:#}")));
        } else {
            state.status.stage = Stage::Starting;
            drop(state);
            rest_a_moment(core);
        }
    }
}

pub struct Smooth<S: Send + 'static> {
    core: Arc<Core<S>>,
    worker: Option<JoinHandle<()>>,
}

pub struct Feeder<S>(Arc<Core<S>>);

impl<S> Clone for Feeder<S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<S> Feeder<S> {
    pub fn wants(&self) -> bool {
        let state = self.0.lock();
        state.open && state.wanted()
    }

    pub fn give(&self, turn: u64, at: f64, lasts: f64, shot: S) {
        self.0.give(turn, |fresh| Given::Frame { turn, at, lasts, fresh, shot });
    }

    pub fn end(&self, turn: u64) {
        self.0.end(turn);
    }
}

impl<S: Send + 'static> Smooth<S> {
    pub fn open<D: Drawer<Shot = S>>(
        gpu: &Gpu,
        files: Files,
        wish: Wish,
        drawer: impl Fn(&Gpu) -> Result<D> + Send + 'static,
    ) -> Result<Self> {
        let state = State {
            wish: sane(wish),
            stop: false,
            over: false,
            halted: false,
            leave: false,
            open: false,
            turn: 0,
            asked: 0.,
            ended: false,
            gap: false,
            inbox: VecDeque::new(),
            line: Line::default(),
            done: None,
            care: Care::default(),
            watch: Watch::new(Instant::now()),
            status: Status::default(),
        };
        let core = Arc::new(Core { state: Mutex::new(state), change: Condvar::new() });
        let gpu = gpu.clone();
        let worker = std::thread::Builder::new().name("smooth motion".into()).spawn({
            let core = core.clone();
            move || {
                let over = Over(core);
                work(&over.0, &gpu, &files, &drawer);
            }
        })?;
        Ok(Self { core, worker: Some(worker) })
    }

    pub fn feeder(&self) -> Feeder<S> {
        Feeder(self.core.clone())
    }

    pub fn set_wish(&self, wish: Wish) {
        let mut state = self.core.lock();
        if sane(wish) != state.wish {
            state.change(sane(wish));
            self.core.change.notify_all();
        }
    }

    pub fn due(&self, turn: u64, now: f64) -> Due<Picture> {
        let mut state = self.core.lock();
        if !state.arrive(turn) || !state.wanted() {
            return Due::Plain;
        }
        let done = state.done.clone();
        let reached = done.as_ref().map_or(0, |done| done.reached());
        let speed = state.wish.speed;
        let (due, passed) = state.line.take(now, speed, reached);
        let went_on = (now - std::mem::replace(&mut state.asked, now)) / speed;
        let crawls = state.crawls(went_on);
        let passed = if went_on.abs() > PAUSED && !crawls { plan::Passed::default() } else { passed };
        let made = matches!(&due, Due::Show(entry) if entry.made);
        state.see(matches!(due, Due::Show(_)), made, matches!(due, Due::Plain), crawls, passed);
        drop(state);
        self.core.change.notify_all();
        if let (Due::Show(entry), Some(done)) = (&due, &done)
            && entry.made
        {
            done.order_after(entry.value);
        }
        due
    }

    pub fn wait(&self, moment: Moment) -> Option<Duration> {
        let state = self.core.lock();
        let seconds = state.line.wait(moment.now, state.wish.speed).filter(|_| state.follows(moment))?;
        Some(Duration::from_secs_f64(seconds.min(1.)))
    }

    pub fn status(&self) -> Status {
        self.core.lock().status.clone()
    }

    pub fn unseen(&self) {
        self.core.lock().watch.settle(Instant::now());
    }

    pub fn close(&mut self) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        let mut state = self.core.lock();
        state.stop = true;
        state.shut();
        state.line.clear();
        self.core.change.notify_all();
        let until = Instant::now() + LONGEST_CLOSE;
        while !state.over && Instant::now() < until {
            state = self.core.nap(state, NAP);
        }
        let over = state.over;
        drop(state);
        if over {
            let _ = worker.join();
        }
    }
}

impl<S: Send + 'static> Drop for Smooth<S> {
    fn drop(&mut self) {
        self.close();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moment {
    pub turn: u64,
    pub now: f64,
    pub running: bool,
}

#[derive(Debug, PartialEq)]
pub enum Next<S> {
    Same,
    Load(S),
    Made,
}

pub struct Shown<S, P = Picture> {
    source: Option<(u64, f64, S)>,
    made: Option<(u64, f64, P)>,
}

impl<S, P> Default for Shown<S, P> {
    fn default() -> Self {
        Self { source: None, made: None }
    }
}

impl<S, P> Shown<S, P> {
    fn choose(&mut self, moment: Moment, shot: Option<(f64, S)>, due: Due<P>) -> Next<S> {
        let came = shot.is_some();
        if let Some((at, shot)) = shot {
            self.source = Some((moment.turn, at, shot));
        }
        match due {
            Due::Show(entry) => {
                self.made = Some((moment.turn, entry.at, entry.picture));
                Next::Made
            }
            Due::Keep => Next::Same,
            Due::Plain if !moment.running && !came => Next::Same,
            Due::Plain => {
                let Some((turn, at, shot)) = self.source.take() else {
                    return Next::Same;
                };
                if !came && self.made.as_ref().is_some_and(|made| made.0 == turn && made.1 >= at) {
                    return Next::Same;
                }
                self.made = None;
                Next::Load(shot)
            }
        }
    }

    pub fn made(&self) -> Option<&P> {
        self.made.as_ref().map(|made| &made.2)
    }

    pub fn source(&self) -> Option<&S> {
        self.source.as_ref().map(|source| &source.2)
    }

    pub fn give_up_made(&mut self) -> Next<S> {
        self.made = None;
        self.source.take().map_or(Next::Same, |(_, _, shot)| Next::Load(shot))
    }
}

impl<S: Send + 'static> Shown<S> {
    pub fn next(&mut self, smooth: &Smooth<S>, moment: Moment, shot: Option<(f64, S)>) -> Next<S> {
        let due = if moment.running { smooth.due(moment.turn, moment.now) } else { Due::Plain };
        self.choose(moment, shot, due)
    }
}

fn sane(wish: Wish) -> Wish {
    let speed = if wish.speed.is_finite() && wish.speed > 0. { wish.speed.clamp(0.1, 8.) } else { 1. };
    let screen = if wish.screen.is_finite() { wish.screen.max(0.) } else { 0. };
    Wish { speed, screen, ..wish }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_tunings_do_not_pile_up() {
        let folder = std::env::temp_dir().join(format!("yoru-tunings-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("other.txt"), "").unwrap();
        let start = std::time::SystemTime::now() - Duration::from_secs(1000);
        for at in 0..TUNINGS + 3 {
            let file = std::fs::File::create(folder.join(format!("tune-{at:02}.txt"))).unwrap();
            file.set_modified(start + Duration::from_secs(at as u64)).unwrap();
        }
        tidy(&folder);
        let left = |name: &str| folder.join(name).is_file();
        let told = [left("other.txt"), left("tune-02.txt"), left("tune-03.txt"), left("tune-10.txt")];
        let count = std::fs::read_dir(&folder).unwrap().count();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!((told, count), ([true, false, true, true], TUNINGS + 1));
    }

    fn state() -> State<u32> {
        State {
            wish: Wish { on: true, screen: 120., ..Wish::default() },
            stop: false,
            over: false,
            halted: false,
            leave: false,
            open: true,
            turn: 1,
            asked: 0.,
            ended: false,
            gap: false,
            inbox: VecDeque::new(),
            line: Line::default(),
            done: None,
            care: Care::default(),
            watch: Watch::new(Instant::now()),
            status: Status { stage: Stage::On, source: Some(24.), ..Status::default() },
        }
    }

    fn core() -> Core<u32> {
        Core { state: Mutex::new(state()), change: Condvar::new() }
    }

    fn give(core: &Core<u32>, turn: u64, shot: u32) {
        core.give(turn, |fresh| Given::Frame { turn, at: shot as f64, lasts: 0.04, fresh, shot });
    }

    #[test]
    fn a_jump_forgets_everything_of_the_old_place() {
        let core = core();
        give(&core, 1, 1);
        core.end(1);
        core.lock().line.reach(Span { start: 0., end: 9., kind: Kind::Moving }, Some(0.));
        give(&core, 2, 2);
        let mut state = core.lock();
        assert_eq!((state.turn, state.inbox.len(), state.ended), (2, 1, false));
        assert!(!state.line.covers(5., 1.));
        assert!(!state.arrive(1) && state.turn == 2);
    }

    #[test]
    fn frames_are_only_kept_while_they_can_be_used() {
        let core = core();
        core.lock().open = false;
        give(&core, 1, 1);
        assert!(core.lock().inbox.is_empty());
        core.lock().open = true;
        core.lock().halted = true;
        give(&core, 1, 1);
        assert!(core.lock().inbox.is_empty());
    }

    #[test]
    fn too_many_waiting_frames_are_dropped_and_told() {
        let core = core();
        for shot in 0..=INBOX as u32 {
            give(&core, 1, shot);
        }
        let kept = core.lock().inbox.len();
        assert_eq!((kept, core.lock().status.lost), (0, INBOX as u64));
        give(&core, 1, 50);
        assert!(matches!(core.lock().inbox.front(), Some(Given::Frame { fresh: true, shot: 50, .. })));
        give(&core, 1, 51);
        assert!(matches!(core.lock().inbox.back(), Some(Given::Frame { fresh: false, .. })));
    }

    #[test]
    fn a_slow_card_ends_with_off_and_an_empty_line() {
        let mut state = state();
        state.wish.rate = Rate::Lowest;
        for _ in 0..3 {
            state.watch.window = Window { asked: 2., bare: 2., ..Window::default() };
            state.judge(Instant::now());
        }
        assert_eq!(state.status.stage, Stage::Slow);
        assert!(!state.wanted() && !state.open);
    }

    #[test]
    fn the_sharper_picture_is_asked_to_step_down_first() {
        let mut state = state();
        (state.wish.rate, state.wish.sharper) = (Rate::Highest, true);
        for _ in 0..3 {
            state.watch.window = Window { asked: 2., lost: 9, ..Window::default() };
            state.judge(Instant::now());
        }
        assert_eq!((state.status.sharper_down, state.status.stage.clone()), (1, Stage::On));
    }

    #[test]
    fn off_and_on_again_always_starts_anew() {
        let mut state = state();
        let on = state.wish;
        state.change(Wish { on: false, ..on });
        assert_eq!((state.open, state.status.stage.clone()), (false, Stage::Off));
        state.change(on);
        assert!(!state.wanted());
        assert_eq!(state.status.stage, Stage::Starting);
        assert!(state.begin() && state.wanted());
    }

    #[test]
    fn a_switch_off_and_on_forgives_an_earlier_failure() {
        let mut state = state();
        let on = state.wish;
        state.halt(Stage::Failed("no".into()));
        assert!(!state.begin());
        state.change(Wish { on: false, ..on });
        state.change(on);
        assert!(state.begin());
    }

    #[test]
    fn a_pause_is_no_slowness() {
        let mut state = state();
        let long_ago = Instant::now() - Duration::from_secs(30);
        (state.watch.began, state.watch.last, state.watch.calm) = (long_ago, Some(long_ago), long_ago);
        state.see(false, false, true, false, plan::Passed::default());
        assert_eq!(state.watch.window, Window::default());
        assert!(state.watch.calm > Instant::now());
    }

    #[test]
    fn a_picture_that_crawls_is_slowness() {
        let mut state = state();
        let ago = |seconds: f64| Instant::now() - Duration::from_secs_f64(seconds);
        (state.watch.began, state.watch.last, state.watch.calm) = (ago(1.), Some(ago(0.5)), ago(9.));
        assert!(state.crawls(0.5) && !state.crawls(0.) && !state.crawls(90.));
        state.see(true, true, false, true, plan::Passed::default());
        assert!(state.watch.window.bare > 0.4);
        state.watch.last = Some(ago(30.));
        assert!(!state.crawls(30.));
    }

    fn shows(at: f64) -> Due<u32> {
        Due::Show(Entry { at, value: 1, made: true, picture: 7 })
    }

    fn moment(now: f64, running: bool) -> Moment {
        Moment { turn: 1, now, running }
    }

    #[test]
    fn source_frames_wait_behind_made_pictures() {
        let mut shown = Shown::<u32, u32>::default();
        assert_eq!(shown.choose(moment(1., true), Some((1., 1)), Due::Keep), Next::Same);
        assert_eq!(shown.choose(moment(1.02, true), None, shows(1.02)), Next::Made);
        assert_eq!(shown.choose(moment(1.04, true), Some((1.04, 2)), Due::Plain), Next::Load(2));
        assert_eq!(shown.made(), None);
        assert_eq!(shown.choose(moment(1.05, true), None, Due::Plain), Next::Same);
    }

    #[test]
    fn a_waiting_frame_is_used_when_nothing_better_comes() {
        let mut shown = Shown::<u32, u32>::default();
        assert_eq!(shown.choose(moment(1., true), Some((1., 1)), Due::Keep), Next::Same);
        assert_eq!(shown.choose(moment(1.02, true), None, Due::Plain), Next::Load(1));
    }

    #[test]
    fn a_pause_never_jumps_back_to_the_frame_before() {
        let mut shown = Shown::<u32, u32>::default();
        shown.choose(moment(1., true), Some((1., 1)), shows(1.));
        shown.choose(moment(1.02, true), None, shows(1.02));
        assert_eq!(shown.choose(moment(1.03, false), None, Due::Plain), Next::Same);
        assert_eq!(shown.made(), Some(&7));
        assert_eq!(shown.choose(moment(1.03, true), None, Due::Plain), Next::Same);
        assert_eq!(shown.choose(moment(1.04, false), Some((1.04, 2)), Due::Plain), Next::Load(2));
        assert_eq!(shown.made(), None);
    }

    #[test]
    fn an_hdr_picture_made_for_another_screen_gives_way_to_the_frame() {
        let (dim, strong) = (Bright { white: 200., peak: 400. }, Bright { white: 200., peak: 1000. });
        assert!(Light::Plain.fits(false, None) && Light::Plain.fits(true, Some(dim)));
        assert!(Light::Hdr(None).fits(true, None) && Light::Hdr(Some(dim)).fits(true, Some(dim)));
        assert!(!Light::Hdr(Some(dim)).fits(true, None) && !Light::Hdr(None).fits(true, Some(dim)));
        assert!(!Light::Hdr(Some(dim)).fits(true, Some(strong)) && !Light::Hdr(None).fits(false, None));
        let mut shown = Shown::<u32, u32>::default();
        shown.choose(moment(1., true), Some((1., 1)), shows(1.));
        assert_eq!((shown.source(), shown.made()), (Some(&1), Some(&7)));
        assert_eq!((shown.give_up_made(), shown.give_up_made()), (Next::Load(1), Next::Same));
        assert_eq!(shown.made(), None);
    }

    #[test]
    fn nothing_is_waited_for_while_the_film_stands_still() {
        let mut state = state();
        assert!(state.follows(moment(1., true)));
        assert!(!state.follows(moment(1., false)));
        assert!(!state.follows(Moment { turn: 2, ..moment(1., true) }));
        state.halt(Stage::Slow);
        assert!(!state.follows(moment(1., true)));
    }

    #[test]
    fn a_step_back_or_a_jump_shows_the_frame_at_once() {
        let mut shown = Shown::<u32, u32>::default();
        shown.choose(moment(5., true), None, shows(5.));
        assert_eq!(shown.choose(moment(4.9, false), Some((4.9, 3)), Due::Plain), Next::Load(3));
    }

    #[test]
    fn silly_wishes_are_put_right() {
        let wish = sane(Wish { speed: 0., screen: f64::NAN, ..Wish::default() });
        assert_eq!((wish.speed, wish.screen), (1., 0.));
        assert_eq!(sane(Wish { speed: 2., screen: -5., ..Wish::default() }).screen, 0.);
    }

    #[test]
    fn playback_info_says_what_runs() {
        let mut status = Status { stage: Stage::On, fps: 119.88, card: "Card".into(), ..Status::default() };
        status.precise = true;
        assert_eq!(status.text(), "On · 120 fps · precise · Card");
        (status.shown, status.held, status.precise, status.late) = (118, true, false, 3);
        let all = "On · 120 fps · held drawings smoothed · 3 not ready in time · Card";
        assert_eq!(status.text(), all);
        status.stage = Stage::Missing("flyhigh.dll".into());
        assert_eq!(status.text(), "Off, flyhigh.dll is missing");
    }
}
