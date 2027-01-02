mod av;
#[cfg_attr(any(feature = "cross", not(windows)), path = "cross/brighter.rs")]
mod brighter;
mod brighter_facts;
#[cfg_attr(any(feature = "cross", not(windows)), path = "cross/caption.rs")]
mod caption;
mod caption_math;
mod choose;
#[cfg_attr(target_os = "macos", path = "cross/clipboard_mac.rs")]
#[cfg_attr(target_os = "linux", path = "cross/clipboard_linux.rs")]
#[cfg_attr(target_os = "android", path = "cross/clipboard_android.rs")]
mod clipboard;
mod clock;
#[cfg(test)]
mod extras_cases;
mod facts;
pub mod files;
#[cfg_attr(any(feature = "cross", not(windows)), path = "cross/film.rs")]
mod film;
#[cfg(test)]
mod film_cases;
mod film_math;
mod flow;
#[cfg_attr(any(feature = "cross", not(windows)), path = "cross/gpu.rs")]
mod gpu;
mod library;
mod light_math;
#[cfg_attr(not(windows), path = "cross/monitor.rs")]
mod monitor;
mod monitor_facts;
#[cfg(test)]
mod motion_cases;
#[cfg(test)]
mod pairs;
mod piece;
mod pointer;
pub mod preview;
#[cfg(all(windows, not(feature = "cross")))]
mod shade;
#[cfg_attr(any(feature = "cross", not(windows)), path = "cross/sharp.rs")]
mod sharp;
mod sharp_plan;
pub mod sharper;
pub mod smooth;
#[cfg_attr(any(feature = "cross", not(windows)), path = "cross/snapshot.rs")]
mod snapshot;
mod snapshot_file;
#[cfg_attr(any(feature = "cross", not(windows)), path = "cross/soften.rs")]
mod soften;
mod soften_judge;
mod sound;
mod subtitle_look;
mod titles;
mod tones;
pub mod voice;
mod words;

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use gpui::{Bounds, DevicePixels, PlatformSurfaceAttachment, Window, WindowCompositionSurface};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

pub use av::Track as AnyTrack;
use brighter::Brighter;
pub use brighter::Status as Brightening;
use caption::Captions;
pub use choose::{Voice, Wanted, WithDub, name as titles_name, titles as titles_for};
pub use facts::{Chapter, FileFacts};
use film::{Bright, Film, is_hdr};
use flow::{Flow, Shot, Tick};
pub use flow::{Source, Stage, Status};
use gpu::{Chain, Content, Gpu, Target, attach, is_lost};
pub use library::MISSING as NO_PLAYER;
use monitor::Watch;
pub use monitor_facts::Hdr;
pub use pointer::Pointer;
use sharper::Sharper;
use smooth::{Drawer, Files, Next, Shown, Smooth};
pub use snapshot::Saved;
pub use soften::Status as Softening;
pub use subtitle_look::{Look as SubtitleLook, Wish};
pub use titles::{give_japanese_font, wants_japanese_font};
pub use words::Own;
use words::Words;

use crate::parts::on_phone;

const LAYS_AGAIN: bool = cfg!(all(windows, feature = "cross"));
const LOOK_AGAIN: Duration = Duration::from_millis(8);
const SHORTEST: Duration = Duration::from_micros(500);
const CARD_AGAIN: Duration = Duration::from_secs(1);
const CARD_TRIES: u32 = 10;
const CARD_RESETS: u32 = 3;
const CARD_CALM: Duration = Duration::from_secs(30);
const RESTS: Duration = Duration::from_millis(40);
const PAINTER_ENDS: Duration = Duration::from_secs(3);
const MOST_BAD: u32 = 48;

const HIGHEST_LIFT: f64 = 0.5;
const LIFT_STEPS: f64 = 200.;
const TALLEST_SD: u32 = 576;
const CROPPED: f32 = 1.02;

type Area = (f32, f32, f32, f32);

pub fn about_file(file: &std::path::Path) -> Result<FileFacts> {
    let media = av::Media::open(&file.to_string_lossy(), "", Arc::default())?;
    Ok(media.facts(&media.tracks()))
}

struct Shared {
    size: Mutex<(u32, u32)>,
    wish: Mutex<Wish>,
    motion: Mutex<smooth::Wish>,
    covered: AtomicU32,
    lost: AtomicBool,
    shown: AtomicU64,
    shape: AtomicU64,
    trouble: Mutex<Option<String>>,
    wanted: Mutex<Vec<Screenshot>>,
    sharper: Mutex<sharper::Wish>,
    sharp: Mutex<sharper::Status>,
    brighter: AtomicBool,
    bright: Mutex<Brightening>,
    hdr: Mutex<Option<Hdr>>,
    best_rate: AtomicU32,
    fill: AtomicBool,
    soften: AtomicBool,
    moving: AtomicBool,
    turned: AtomicBool,
}

impl Shared {
    fn give_up(&self, why: String) {
        *self.trouble.lock().expect("video trouble") = Some(why);
        self.wanted.lock().expect("screenshots").clear();
    }

    fn ask(&self, wanted: Screenshot) {
        self.wanted.lock().expect("screenshots").push(wanted);
        if self.trouble.lock().expect("video trouble").is_some() {
            self.wanted.lock().expect("screenshots").clear();
        }
    }
}

type Answer = Box<dyn FnOnce(Result<Saved>) + Send>;

struct Screenshot {
    title: String,
    episode: String,
    answer: Answer,
}

struct Engine {
    flow: Arc<Flow>,
    smooth: Arc<Smooth<Shot>>,
    stop: Arc<AtomicBool>,
    painter: Option<JoinHandle<()>>,
}

pub struct Screen {
    engine: RefCell<Engine>,
    content: Rc<RefCell<Content>>,
    surface: WindowCompositionSurface,
    shared: Arc<Shared>,
    window: isize,
    display: Option<RawDisplayHandle>,
    from: RefCell<Source>,
    delay: Cell<f64>,
    own: RefCell<Vec<Own>>,
    tried: Cell<(u32, Option<Instant>)>,
    resets: Cell<(u32, u64)>,
}

fn lift(covered: u32, room: u32, area: (f32, f32, f32, f32)) -> f64 {
    let below = room as f64 - (area.1 + area.3) as f64;
    let share = (covered as f64 - below).max(0.) / area.3.max(1.) as f64;
    ((share * LIFT_STEPS).ceil() / LIFT_STEPS).min(HIGHEST_LIFT)
}

fn uncropped(canvas: (u32, u32), film: (u32, u32), area: Area, room: u32) -> Area {
    let sides = [canvas.0, canvas.1, film.0, film.1].map(|side| side as f32);
    if sides.contains(&0.) || (canvas.1 <= TALLEST_SD && canvas.0 != film.0) {
        return area;
    }
    let (across, down) = (sides[0] / sides[2], sides[1] / sides[3]);
    let (across, down) = (across / across.min(down), down / across.min(down));
    if across.max(down) < CROPPED {
        return area;
    }
    let (width, height) = (area.2 * across, area.3 * down);
    let (left, top) = (area.0 - (width - area.2) / 2., area.1 - (height - area.3) / 2.);
    (left, top.min(room as f32 - height), width, height)
}

fn handle(window: &Window) -> isize {
    match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
        Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr() as isize,
        Ok(RawWindowHandle::Xcb(handle)) => handle.window.get() as isize,
        Ok(RawWindowHandle::Xlib(handle)) => handle.window as isize,
        _ => 0,
    }
}

fn display(window: &Window) -> Option<RawDisplayHandle> {
    HasDisplayHandle::display_handle(window).ok().map(|handle| handle.as_raw())
}

fn motion_files() -> Files {
    use crate::system::server::parts_folders;

    let tuning = crate::state::folder("motion").unwrap_or_default();
    let files = |folder: PathBuf| Files::in_folder(&folder, tuning.clone());
    if let Some(given) = std::env::var_os("YORU_FLYHIGH").filter(|_| cfg!(debug_assertions)) {
        return files(given.into());
    }
    let own = std::env::current_exe().ok().and_then(|app| Some(app.parent()?.join("flyhigh")));
    let kept = if cfg!(windows) { "motion" } else { "flyhigh" };
    let got = parts_folders().into_iter().map(|folder| folder.join(kept));
    let places: Vec<Files> = own.into_iter().chain(got).map(files).collect();
    let whole = places.iter().find(|files| files.missing().is_none());
    whole.or(places.last()).cloned().unwrap_or_else(|| files(PathBuf::new()))
}

pub fn has_player() -> bool {
    library::ready().is_ok()
}

pub fn motion_missing() -> bool {
    motion_files().missing().is_some()
}

struct Frames(Film);

impl Drawer for Frames {
    type Shot = Shot;

    fn size(&self, shot: &Shot) -> Result<(u32, u32), String> {
        Ok((shot.look.shown_width.max(0) as u32, shot.look.shown_height.max(0) as u32))
    }

    fn is_hdr(&self, shot: &Shot) -> bool {
        is_hdr(&shot.look)
    }

    fn draw(&mut self, gpu: &Gpu, shot: &Shot, target: &Target, bright: Option<Bright>) -> Result<f64> {
        self.0.set_screen(gpu, bright);
        self.0.load(gpu, shot)?;
        self.0.write(gpu, target);
        Ok(self.0.shape())
    }
}

struct Room {
    chain: Chain,
    watch: Watch,
}

fn words_area(words: &Words, film: &Film, room: (u32, u32)) -> Area {
    let area = film.area(room);
    match words {
        Words::Pictures(pictures) => {
            pictures.first().map_or(area, |picture| uncropped(picture.canvas, film.size(), area, room.1))
        }
        Words::Shapes(_) => area,
    }
}

fn shoot(
    gpu: &Gpu,
    film: &Film,
    captions: &Captions,
    said: &Words,
    made: Option<&smooth::Picture>,
    room: (u32, u32),
) -> Result<snapshot::Pending> {
    let size = snapshot::full_size(film.size(), |room| film.area(room));
    let any_size = matches!(said, Words::Pictures(_));
    let room = if any_size { size } else { room };
    let draw = |target: &Target, area: Area| captions.draw(gpu, target, area);
    let titles = (!captions.is_empty()).then(|| snapshot::Titles {
        film: film.area(room),
        area: words_area(said, film, room),
        any_size,
        draw: &draw,
    });
    let picture = |target: &Target, size: (u32, u32)| match made {
        Some(made) => film.draw_other(gpu, target, size, (made.view(), made.size)),
        None => film.draw(gpu, target, size),
    };
    snapshot::start(gpu, size, picture, titles)
}

fn downloads() -> Result<PathBuf> {
    let folder = if on_phone() {
        crate::state::folder("screenshots")
    } else {
        dirs::download_dir().or_else(|| Some(dirs::home_dir()?.join("Downloads")))
    };
    let folder = folder.context("there is no Downloads folder")?;
    std::fs::create_dir_all(&folder).context("making the Downloads folder")?;
    Ok(folder)
}

fn keep(shot: Result<snapshot::Pending>, wanted: Vec<Screenshot>, at: f64) {
    std::thread::spawn(move || {
        let done = shot.and_then(snapshot::Pending::finish);
        let folder = downloads();
        for Screenshot { title, episode, answer } in wanted {
            answer(match (&done, &folder) {
                (Ok(picture), Ok(folder)) => snapshot::keep(picture, folder, &snapshot::name(&title, &episode, at)),
                (Err(why), _) | (_, Err(why)) => Err(anyhow!("{why:#}")),
            });
        }
    });
}

fn paint(
    gpu: &Gpu,
    Room { mut chain, mut watch }: Room,
    flow: &Flow,
    smooth: &Smooth<Shot>,
    shared: &Shared,
    stop: &AtomicBool,
) -> Result<()> {
    let mut film = Film::new(gpu)?;
    let mut captions = Captions::new(gpu)?;
    let mut said = Words::none();
    let mut wish = Wish::default();
    let mut shown = Shown::default();
    let mut sharper = Sharper::lasting();
    let mut brighter = Brighter::new();
    let mut brush = None;
    let (mut bad, mut ready, mut moved, mut owed, mut turned) = (0, false, false, false, false);
    let (mut deep, mut lit, mut refused) = (false, false, None);
    while !stop.load(Ordering::Acquire) {
        if !ready {
            chain.wait(gpu);
            ready = true;
        }
        let monitor = watch.check();
        *shared.hdr.lock().expect("hdr") = match monitor.filter(|_| deep) {
            Some(monitor) if refused == Some(monitor) => Some(Hdr::Refused),
            monitor => monitor.map(|monitor| monitor.hdr),
        };
        let relit = film.set_screen(gpu, monitor.and_then(|monitor| monitor.bright()));
        let motion = *shared.motion.lock().expect("smooth motion wish");
        let screen = monitor.map_or(0., |monitor| monitor.rate);
        shared.best_rate.store(monitor.map_or(0, |monitor| monitor.best.round() as u32), Ordering::Relaxed);
        let moving = shared.moving.load(Ordering::Relaxed);
        let landed = std::mem::replace(&mut moved, moving) && !moving;
        let resharpened = landed
            | sharper.set_wish(*shared.sharper.lock().expect("sharper wish"))
            | sharper.lower(smooth.status().sharper_down)
            | sharper.arrived();
        smooth.set_wish(smooth::Wish {
            screen,
            speed: flow.tune().speed,
            sharper: sharper.can_lower(),
            letters: flow.may_have_letters(),
            bright: film.screen(),
            ..motion
        });
        let size = *shared.size.lock().expect("video size");
        let resized =
            film.set_fill(shared.fill.load(Ordering::Relaxed)) | (size != chain.size() && size.0 > 0 && size.1 > 0);
        let mut wished = shared.wish.lock().expect("subtitle wish").clone();
        wished.covered = lift(shared.covered.load(Ordering::Relaxed), chain.size().1, film.area(chain.size()));
        if wished != wish {
            flow.set_wish(wished.clone());
            wish = wished;
        }
        let Tick { shot, words, moment } = flow.tick();
        let mut next = shown.next(smooth, moment, shot.map(|shot| (shot.look.at, shot)));
        if shown.made().is_some_and(|made| !made.fits(film.is_hdr(), film.screen())) {
            next = shown.give_up_made();
        }
        if let Next::Load(shot) = &next {
            deep = is_hdr(&shot.look);
            match film.load(gpu, shot) {
                Ok(()) => bad = 0,
                Err(error) if bad >= MOST_BAD || is_lost(gpu, &error) => return Err(error),
                Err(error) => {
                    bad += 1;
                    eprintln!("leaving out a picture: {error:#}");
                }
            }
        }
        if let Some(made) = shown.made() {
            film.become_made(made.size, made.shape);
            if let Err(error) = made.finish(gpu, &mut brush) {
                eprintln!("leaving the letters as they were made: {error:#}");
            }
        }
        let words = words.filter(|words| !Arc::ptr_eq(words, &said));
        if let Some(words) = &words {
            let drawn = match &**words {
                Words::Shapes(pieces) => captions.set_pieces(gpu, pieces),
                Words::Pictures(pictures) => captions.set_pictures(gpu, pictures),
            };
            if let Err(error) = drawn {
                eprintln!("leaving out a subtitle: {error:#}");
            }
            said = words.clone();
        }
        let wanted = std::mem::take(&mut *shared.wanted.lock().expect("screenshots"));
        if !wanted.is_empty() {
            let bright = film.is_bright() && film.set_screen(gpu, None);
            if bright
                && shown.made().is_some()
                && let Some(Err(error)) = shown.source().map(|shot| film.load(gpu, shot))
            {
                eprintln!("the screenshot shows an earlier picture: {error:#}");
            }
            let made = shown.made().filter(|_| !bright);
            let shot = shoot(gpu, &film, &captions, &said, made, chain.size());
            if bright {
                film.set_screen(gpu, monitor.and_then(|monitor| monitor.bright()));
            }
            keep(shot, wanted, moment.now);
        }
        let brightened = brighter.set(gpu, shared.brighter.load(Ordering::Relaxed), monitor, &film);
        *shared.bright.lock().expect("brighter picture") = brighter.status();
        let fresh = !matches!(next, Next::Same) || resized || relit || resharpened || brightened || owed;
        let empty = shown.made().is_none() && film.picture().is_none();
        if empty || !fresh && words.is_none() {
            gpu.check()?;
            let wait = [flow.next_due(), smooth.wait(moment)].into_iter().flatten().min();
            let rests = wait.is_none() && !moving && flow.rests();
            std::thread::sleep(if rests { RESTS } else { wait.unwrap_or(LOOK_AGAIN).clamp(SHORTEST, LOOK_AGAIN) });
            continue;
        }
        drop(next);
        turned |= size != chain.size();
        chain.resize(gpu, size)?;
        if owed && chain.target(gpu)?.is_none() {
            ready = false;
            smooth.unseen();
            std::thread::sleep(RESTS);
            continue;
        }
        let area = film.area(chain.size());
        let made = shown.made().map(|made| (made.view(), made.size));
        if fresh {
            let spread = film.spread(chain.size());
            match made.or_else(|| film.picture()).filter(|_| !film.is_bright() && !moving) {
                Some(picture) => sharper.run(gpu, picture, (spread.2 as u32, spread.3 as u32)),
                None => sharper.skip(film.is_bright()),
            }
            *shared.sharp.lock().expect("sharper picture") = sharper.status();
            let finished = sharper.made().map(|(view, size)| (view, *size)).or(made).or_else(|| film.picture());
            if let Some(finished) = finished {
                brighter.run(gpu, &film, finished, chain.size());
            }
        }
        let bright = film.is_bright() || brighter.is_on();
        turned |= std::mem::replace(&mut lit, bright) != bright;
        chain.set_bright(gpu, bright)?;
        let Some(target) = chain.target(gpu)? else {
            (ready, owed) = (false, true);
            std::thread::sleep(LOOK_AGAIN);
            continue;
        };
        owed = false;
        let paper = match brighter.draw(gpu, &film, chain.size()) {
            Some(paper) => paper,
            None => {
                let paper = film.paper(gpu, &target, chain.size())?;
                match sharper.made().map(|(view, size)| (view, *size)).or(made) {
                    Some(other) => film.draw_other(gpu, &paper, chain.size(), other),
                    None => film.draw(gpu, &paper, chain.size()),
                }
                paper
            }
        };
        if bright && !film.is_bright() && !brighter.is_on() {
            refused = monitor;
        }
        if !moving {
            flow.set_room((area.2 as u32, area.3 as u32), film.tones());
        }
        if !captions.is_empty() {
            captions.draw(gpu, &paper, words_area(&said, &film, chain.size()));
        }
        film.finish(gpu, &target);
        brighter.finish(gpu, &film, &target);
        chain.show(gpu)?;
        if std::mem::take(&mut turned) && LAYS_AGAIN {
            shared.turned.store(true, Ordering::Release);
        }
        ready = false;
        shared.shape.store(film.shape().to_bits(), Ordering::Relaxed);
        shared.shown.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

impl Engine {
    fn start(
        from: Source,
        shared: &Arc<Shared>,
        window: isize,
        display: Option<RawDisplayHandle>,
        layer: &dyn PlatformSurfaceAttachment,
    ) -> Result<(Self, Content)> {
        let (gpu, chain, content) = gpu::open(layer, display)?;
        let wish = *shared.motion.lock().expect("smooth motion wish");
        let smooth = Arc::new(Smooth::open(&gpu, motion_files(), wish, |gpu| Ok(Frames(Film::new(gpu)?)))?);
        let flow = Arc::new(Flow::open(from, gpu.shared(), Some(smooth.feeder()))?);
        flow.set_soften(shared.soften.load(Ordering::Relaxed));
        let stop = Arc::new(AtomicBool::new(false));
        let painter = std::thread::Builder::new().name("video paint".into()).spawn({
            let (shared, flow, smooth, stop) = (shared.clone(), flow.clone(), smooth.clone(), stop.clone());
            let room = Room { chain, watch: Watch::new(window, display) };
            move || {
                let painted = catch_unwind(AssertUnwindSafe(|| paint(&gpu, room, &flow, &smooth, &shared, &stop)));
                let Err(error) = painted.unwrap_or_else(|_| Err(anyhow!("drawing the video stopped"))) else { return };
                if is_lost(&gpu, &error) {
                    shared.lost.store(true, Ordering::Release);
                } else {
                    flow.set_playing(false);
                    shared.give_up(format!("{error:#}"));
                }
            }
        })?;
        Ok((Self { flow, smooth, stop, painter: Some(painter) }, content))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.flow.set_playing(false);
        let (mut painter, flow, smooth) = (self.painter.take(), self.flow.clone(), self.smooth.clone());
        let until = Instant::now() + PAINTER_ENDS;
        while cfg!(target_os = "linux")
            && painter.as_ref().is_some_and(|painter| !painter.is_finished())
            && Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(4));
        }
        let ends = |painter: &std::thread::JoinHandle<()>| !cfg!(target_os = "linux") || painter.is_finished();
        if cfg!(not(windows))
            && let Some(painter) = painter.take_if(|painter| ends(painter))
        {
            let _ = painter.join();
        }
        let closing = std::thread::Builder::new().name("video close".into()).spawn(move || {
            flow.close();
            if let Some(painter) = painter {
                let _ = painter.join();
            }
            drop(smooth);
        });
        if let Err(error) = closing {
            eprintln!("closing the video here: {error}");
        }
    }
}

impl Screen {
    pub fn new(window: &Window, from: Source) -> Result<Self> {
        let surface = window.enable_window_composition()?.create_native_surface()?;
        let layer = surface.platform_surface()?;
        let shared = Arc::new(Shared {
            size: Mutex::new((0, 0)),
            wish: Mutex::new(Wish::default()),
            motion: Mutex::new(smooth::Wish::default()),
            covered: AtomicU32::new(0),
            lost: AtomicBool::new(false),
            shown: AtomicU64::new(0),
            shape: AtomicU64::new(0),
            trouble: Mutex::new(None),
            wanted: Mutex::new(Vec::new()),
            sharper: Mutex::new(sharper::Wish::default()),
            sharp: Mutex::new(sharper::Status::default()),
            brighter: AtomicBool::new(false),
            bright: Mutex::new(Brightening::default()),
            hdr: Mutex::new(None),
            best_rate: AtomicU32::new(0),
            fill: AtomicBool::new(false),
            soften: AtomicBool::new(false),
            moving: AtomicBool::new(false),
            turned: AtomicBool::new(false),
        });
        let (window, display) = (handle(window), display(window));
        let (engine, content) = Engine::start(from.clone(), &shared, window, display, layer)?;
        let content = Rc::new(RefCell::new(content));
        if cfg!(windows) {
            layer.set_compositor_recreated_callback(Rc::new({
                let (content, shared) = (content.clone(), shared.clone());
                move |handle| {
                    if LAYS_AGAIN {
                        shared.lost.store(true, Ordering::Release);
                    }
                    attach(handle, &content.borrow())
                }
            }))?;
        }
        Ok(Self {
            surface,
            content,
            shared,
            window,
            display,
            engine: RefCell::new(engine),
            from: RefCell::new(from),
            delay: Cell::new(0.),
            own: RefCell::new(Vec::new()),
            tried: Cell::new((0, None)),
            resets: Cell::new((0, 0)),
        })
    }

    fn give_up(&self, why: String) {
        self.shared.lost.store(false, Ordering::Release);
        self.set_playing(false);
        self.shared.give_up(why);
    }

    fn revive(&self) {
        let (tries, last) = self.tried.get();
        if last.is_some_and(|last| last.elapsed() < CARD_AGAIN) {
            return;
        }
        let (resets, shown) = self.resets.get();
        let calm = last.is_none_or(|last| last.elapsed() > CARD_CALM) && self.shown() > shown;
        if !self.shared.lost.load(Ordering::Acquire) {
            if calm && resets > 0 {
                self.resets.set((0, self.shown()));
            }
            return;
        }
        let resets = if calm { 0 } else { resets };
        if resets >= CARD_RESETS {
            return self.give_up("The graphics card keeps stopping on this video.".into());
        }
        self.tried.set((tries + 1, Some(Instant::now())));
        match self.restart() {
            Ok(()) => {
                self.tried.set((0, Some(Instant::now())));
                self.resets.set((resets + 1, self.shown()));
            }
            Err(error) if tries + 1 >= CARD_TRIES => {
                self.give_up(format!("The graphics card stopped working: {error:#}"));
            }
            Err(error) => eprintln!("the graphics card isn't back yet: {error:#}"),
        }
    }

    fn restart(&self) -> Result<()> {
        let (before, aim) = {
            let engine = self.engine.borrow();
            (engine.flow.status(), engine.flow.aim())
        };
        let layer = self.surface.platform_surface()?;
        let from = self.from.borrow().clone();
        let (engine, content) = Engine::start(from, &self.shared, self.window, self.display, layer)?;
        self.content.replace(content);
        engine.flow.set_delay(self.delay.get());
        engine.flow.set_own(self.own.borrow().clone());
        engine.flow.set_tune(self.engine.borrow().flow.tune());
        if before.stage == Stage::Ready {
            if let Some(sound) = before.picked.1 {
                engine.flow.set_sound(sound);
            }
            engine.flow.set_titles(before.titles);
        }
        if aim > 0. {
            engine.flow.seek(aim);
        }
        engine.flow.set_playing(before.playing);
        self.shared.lost.store(false, Ordering::Release);
        self.engine.replace(engine);
        Ok(())
    }

    pub fn place(&self, bounds: Bounds<DevicePixels>, covered: u32, moving: bool) -> Result<()> {
        self.shared.moving.store(moving, Ordering::Relaxed);
        let size = (bounds.size.width.0.max(0) as u32, bounds.size.height.0.max(0) as u32);
        *self.shared.size.lock().expect("video size") = size;
        self.shared.covered.store(covered, Ordering::Relaxed);
        let layer = self.surface.platform_surface()?;
        if layer.bounds() != bounds {
            layer.set_bounds(bounds)?;
        }
        layer.set_visible(size.0 > 0 && size.1 > 0)
    }

    fn lay_again(&self) -> Result<()> {
        if self.shared.turned.swap(false, Ordering::AcqRel) {
            let layer = self.surface.platform_surface()?;
            let bounds = layer.bounds();
            let mut other = bounds;
            other.size.height.0 += 1;
            layer.set_bounds(other)?;
            layer.set_bounds(bounds)?;
        }
        Ok(())
    }

    pub fn notice(&self) -> Option<String> {
        self.engine.borrow().flow.notice()
    }

    pub fn facts(&self) -> Option<FileFacts> {
        self.engine.borrow().flow.facts()
    }

    pub fn status(&self) -> Status {
        if let Err(error) = self.lay_again() {
            eprintln!("laying the video out again: {error:#}");
        }
        self.engine.borrow().flow.status()
    }

    pub fn set_playing(&self, playing: bool) {
        self.engine.borrow().flow.set_playing(playing);
    }

    pub fn seek(&self, seconds: f64) {
        self.engine.borrow().flow.seek(seconds);
    }

    pub fn step_frame(&self, forward: bool) {
        self.engine.borrow().flow.step_frame(forward);
    }

    pub fn set_volume(&self, volume: f32) {
        self.from.borrow_mut().volume = volume;
        self.engine.borrow().flow.set_volume(volume);
    }

    pub fn set_wish(&self, wish: Wish) {
        *self.shared.wish.lock().expect("subtitle wish") = wish;
    }

    pub fn set_tune(&self, tune: voice::Settings) {
        self.engine.borrow().flow.set_tune(tune);
    }

    pub fn set_motion(&self, wish: smooth::Wish) {
        *self.shared.motion.lock().expect("smooth motion wish") = wish;
    }

    pub fn set_sharper(&self, wish: sharper::Wish) {
        *self.shared.sharper.lock().expect("sharper wish") = wish;
    }

    pub fn set_brighter(&self, on: bool) {
        self.shared.brighter.store(on, Ordering::Relaxed);
    }

    pub fn brighter(&self) -> Brightening {
        self.shared.bright.lock().expect("brighter picture").clone()
    }

    pub fn set_fill(&self, fill: bool) {
        self.shared.fill.store(fill, Ordering::Relaxed);
    }

    pub fn set_soften(&self, soften: bool) {
        self.shared.soften.store(soften, Ordering::Relaxed);
        self.engine.borrow().flow.set_soften(soften);
    }

    pub fn softening(&self) -> Softening {
        self.engine.borrow().flow.softening()
    }

    pub fn sharper(&self) -> sharper::Status {
        self.shared.sharp.lock().expect("sharper picture").clone()
    }

    pub fn best_rate(&self) -> f64 {
        f64::from(self.shared.best_rate.load(Ordering::Relaxed))
    }

    pub fn hdr(&self) -> Option<Hdr> {
        *self.shared.hdr.lock().expect("hdr")
    }

    #[cfg(target_os = "linux")]
    pub fn follow(&self, window: &Window, cx: &gpui::App) {
        monitor::follow(window.display(cx).map(|screen| {
            let Bounds { origin, size } = screen.bounds();
            [origin.x, origin.y, size.width, size.height].map(f32::from)
        }));
    }

    pub fn motion(&self) -> smooth::Status {
        self.engine.borrow().smooth.status()
    }

    pub fn set_delay(&self, delay: f64) {
        self.delay.set(delay);
        self.engine.borrow().flow.set_delay(delay);
    }

    pub fn set_own(&self, own: Vec<Own>) {
        self.engine.borrow().flow.set_own(own.clone());
        self.own.replace(own);
    }

    pub fn take_screenshot(
        &self,
        title: impl Into<String>,
        episode: impl Into<String>,
        answer: impl FnOnce(Result<Saved>) + Send + 'static,
    ) {
        let wanted = Screenshot { title: title.into(), episode: episode.into(), answer: Box::new(answer) };
        self.shared.ask(wanted);
    }

    pub fn set_titles(&self, track: Option<i32>) {
        self.engine.borrow().flow.set_titles(track);
    }

    pub fn fonts_came(&self) {
        self.engine.borrow().flow.fonts_came();
    }

    pub fn set_sound(&self, track: i32) {
        self.engine.borrow().flow.set_sound(track);
    }

    pub fn renew(&self, url: String) {
        self.from.borrow_mut().url.clone_from(&url);
        self.engine.borrow().flow.renew(url);
    }

    pub fn shape(&self) -> Option<f64> {
        let shape = f64::from_bits(self.shared.shape.load(Ordering::Relaxed));
        (0.2..5.).contains(&shape).then_some(shape)
    }

    pub fn shown(&self) -> u64 {
        self.shared.shown.load(Ordering::Relaxed)
    }

    pub fn trouble(&self) -> Option<String> {
        self.revive();
        if let Stage::Failed(why) = self.status().stage {
            return Some(why);
        }
        self.shared.trouble.lock().expect("video trouble").clone()
    }

    pub fn rest(self) -> LastPicture {
        let Self { engine, content, surface, .. } = self;
        drop((engine, content));
        LastPicture(surface)
    }

    pub fn remove(self, window: &Window) -> Result<()> {
        self.rest().remove(window)
    }
}

pub struct LastPicture(WindowCompositionSurface);

impl LastPicture {
    pub fn fits(&self, bounds: Bounds<DevicePixels>) -> bool {
        self.0.platform_surface().is_ok_and(|layer| layer.bounds() == bounds)
    }

    pub fn remove(self, window: &Window) -> Result<()> {
        window.enable_window_composition()?.remove_surface(self.0.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_subtitles_keep_their_shape_on_a_cropped_film() {
        let whole = (0., 0., 1920., 1080.);
        assert_eq!(uncropped((1920, 1080), (1920, 1080), whole, 1080), whole);
        assert_eq!(uncropped((1920, 1080), (1280, 720), whole, 1080), whole);
        assert_eq!(uncropped((1920, 1080), (1920, 800), (0., 140., 1920., 800.), 1080), whole);
        assert_eq!(uncropped((1920, 1080), (1440, 1080), (240., 0., 1440., 1080.), 1080), whole);
        assert_eq!(uncropped((1920, 1080), (1920, 800), (0., 0., 1920., 800.), 800), (0., -280., 1920., 1080.));
        assert_eq!(uncropped((720, 480), (1920, 1080), whole, 1080), whole);
        assert_eq!(uncropped((0, 0), (1920, 1080), whole, 1080), whole);
    }

    #[test]
    fn subtitles_rise_only_as_far_as_the_controls_reach_into_the_picture() {
        assert_eq!(lift(0, 1080, (0., 0., 1920., 1080.)), 0.);
        assert_eq!(lift(108, 1080, (0., 0., 1920., 1080.)), 0.1);
        assert_eq!(lift(80, 1600, (0., 80., 2560., 1440.)), 0.);
        assert_eq!(lift(152, 1600, (0., 80., 2560., 1440.)), 0.05);
        assert_eq!(lift(5000, 1080, (0., 0., 1920., 1080.)), HIGHEST_LIFT);
    }
}
