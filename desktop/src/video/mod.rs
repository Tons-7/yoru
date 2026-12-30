mod av;
mod caption;
mod choose;
mod clock;
mod facts;
pub mod files;
mod film;
mod flow;
mod gpu;
mod library;
mod monitor;
mod piece;
mod pointer;
pub mod preview;
mod sharp;
pub mod sharper;
pub mod smooth;
mod snapshot;
mod soften;
mod sound;
mod subtitle_look;
mod titles;
mod tones;
pub mod voice;
mod words;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Error, Result, anyhow};
use gpui::{Bounds, DevicePixels, Window, WindowCompositionSurface};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Graphics::Direct3D11::ID3D11RenderTargetView;
use windows::Win32::Graphics::DirectComposition::IDCompositionVisual;
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};
use windows::core::{IUnknown, Interface};

pub use av::Track as AnyTrack;
use caption::Captions;
pub use choose::{Voice, Wanted, WithDub, name as titles_name, titles as titles_for};
pub use facts::{Chapter, FileFacts};
use film::{Film, is_hdr};
use flow::{Flow, Shot, Tick};
pub use flow::{Source, Stage, Status};
use gpu::{Chain, Gpu};
pub use library::MISSING as NO_PLAYER;
use monitor::Watch;
pub use pointer::Pointer;
use sharper::Sharper;
use smooth::{Drawer, Files, Next, Shown, Smooth};
pub use snapshot::Saved;
pub use soften::Status as Softening;
pub use subtitle_look::{Look as SubtitleLook, Wish};
pub use words::Own;
use words::Words;

const LOOK_AGAIN: Duration = Duration::from_millis(8);
const SHORTEST: Duration = Duration::from_micros(500);
const CARD_AGAIN: Duration = Duration::from_secs(1);
const CARD_TRIES: u32 = 10;
const MOST_BAD: u32 = 48;

const HIGHEST_LIFT: f64 = 0.5;
const LIFT_STEPS: f64 = 200.;
const TALLEST_SD: u32 = 576;
const CROPPED: f32 = 1.02;

type Area = (f32, f32, f32, f32);

struct Shared {
    size: Mutex<(u32, u32)>,
    wish: Mutex<Wish>,
    motion: Mutex<smooth::Wish>,
    covered: AtomicU32,
    lost: AtomicBool,
    shown: AtomicU64,
    trouble: Mutex<Option<String>>,
    wanted: Mutex<Vec<Screenshot>>,
    sharper: Mutex<sharper::Wish>,
    sharp: Mutex<sharper::Status>,
    fill: AtomicBool,
    soften: AtomicBool,
    moving: AtomicBool,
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
    surface: WindowCompositionSurface,
    content: Rc<RefCell<IUnknown>>,
    shared: Arc<Shared>,
    window: isize,
    engine: RefCell<Engine>,
    from: RefCell<Source>,
    delay: Cell<f64>,
    own: RefCell<Vec<Own>>,
    tried: Cell<(u32, Option<Instant>)>,
}

fn is_lost(gpu: &Gpu, error: &Error) -> bool {
    let code = error.downcast_ref::<windows::core::Error>().map(windows::core::Error::code);
    code == Some(DXGI_ERROR_DEVICE_REMOVED)
        || code == Some(DXGI_ERROR_DEVICE_RESET)
        || unsafe { gpu.device.GetDeviceRemovedReason() }.is_err()
}

fn attach(handle: Box<dyn std::any::Any>, content: &IUnknown) -> Result<()> {
    let visual: IDCompositionVisual =
        handle.downcast::<IUnknown>().map_err(|_| anyhow!("the window gave no video layer"))?.cast()?;
    unsafe { visual.SetContent(content)? };
    Ok(())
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
        _ => 0,
    }
}

fn motion_files() -> Files {
    let beside = || {
        let app = std::env::current_exe().ok()?.parent()?.to_path_buf();
        let (own, got) = (app.join("flyhigh"), app.join("bin").join("motion"));
        Some(if own.is_dir() { own } else { got })
    };
    let given = std::env::var_os("YORU_FLYHIGH").filter(|_| cfg!(debug_assertions)).map(PathBuf::from);
    let tuning = crate::state::folder("motion").unwrap_or_default();
    Files::in_folder(&given.or_else(beside).unwrap_or_default(), tuning)
}

pub fn motion_missing() -> bool {
    motion_files().missing().is_some()
}

struct Frames(Film);

impl Drawer for Frames {
    type Shot = Shot;

    fn size(&self, shot: &Shot) -> Result<(u32, u32), String> {
        if is_hdr(&shot.look) {
            return Err("this film is HDR".into());
        }
        Ok((shot.look.shown_width.max(0) as u32, shot.look.shown_height.max(0) as u32))
    }

    fn draw(&mut self, gpu: &Gpu, shot: &Shot, target: &ID3D11RenderTargetView, _: (u32, u32)) -> Result<f64> {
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
    let draw = |target: &ID3D11RenderTargetView, area: Area| captions.draw(gpu, target, area);
    let titles = (!captions.is_empty()).then(|| snapshot::Titles {
        film: film.area(room),
        area: words_area(said, film, room),
        any_size,
        draw: &draw,
    });
    let picture = |target: &ID3D11RenderTargetView, size: (u32, u32)| match made {
        Some(made) => film.draw_other(gpu, target, size, (made.view(), made.size)),
        None => film.draw(gpu, target, size),
    };
    snapshot::start(gpu, size, picture, titles)
}

fn keep(shot: Result<snapshot::Pending>, wanted: Vec<Screenshot>, at: f64) {
    std::thread::spawn(move || {
        let done = shot.and_then(snapshot::Pending::finish);
        let folder = dirs::download_dir().ok_or_else(|| anyhow!("there is no Downloads folder"));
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
    let mut sharper = Sharper::new();
    let (mut bad, mut ready, mut moved) = (0, false, false);
    while !stop.load(Ordering::Acquire) {
        if !ready {
            chain.wait();
            ready = true;
        }
        let monitor = watch.check();
        let relit = film.set_screen(gpu, monitor.and_then(|monitor| monitor.bright()));
        let motion = *shared.motion.lock().expect("smooth motion wish");
        let screen = monitor.map_or(0., |monitor| monitor.rate);
        let moving = shared.moving.load(Ordering::Relaxed);
        let landed = std::mem::replace(&mut moved, moving) && !moving;
        let resharpened = landed
            | sharper.set_wish(*shared.sharper.lock().expect("sharper wish"))
            | sharper.lower(smooth.status().sharper_down)
            | sharper.arrived();
        smooth.set_wish(smooth::Wish { screen, speed: flow.tune().speed, sharper: sharper.can_lower(), ..motion });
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
        let next = shown.next(smooth, moment, shot.map(|shot| (shot.look.at, shot)));
        if let Next::Load(shot) = &next {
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
            let bright = film.set_screen(gpu, None);
            let shot = shoot(gpu, &film, &captions, &said, shown.made(), chain.size());
            if bright {
                film.set_screen(gpu, monitor.and_then(|monitor| monitor.bright()));
            }
            keep(shot, wanted, moment.now);
        }
        let fresh = !matches!(next, Next::Same) || resized || relit || resharpened;
        let empty = shown.made().is_none() && film.picture().is_none();
        if empty || !fresh && words.is_none() {
            unsafe { gpu.device.GetDeviceRemovedReason()? };
            let wait = [flow.next_due(), smooth.wait(moment)].into_iter().flatten().min();
            std::thread::sleep(wait.unwrap_or(LOOK_AGAIN).clamp(SHORTEST, LOOK_AGAIN));
            continue;
        }
        drop(next);
        chain.resize(gpu, size)?;
        chain.set_bright(gpu, film.is_bright())?;
        let area = film.area(chain.size());
        let made = shown.made().map(|made| (made.view(), made.size));
        if fresh {
            let spread = film.spread(chain.size());
            match made.or_else(|| film.picture()).filter(|_| !film.is_bright() && !moving) {
                Some(picture) => sharper.run(gpu, picture, (spread.2 as u32, spread.3 as u32)),
                None => sharper.skip(),
            }
            *shared.sharp.lock().expect("sharper picture") = sharper.status();
        }
        let target = chain.target(gpu)?;
        let paper = film.paper(gpu, &target, chain.size())?;
        match sharper.made().map(|(view, size)| (view, *size)).or(made) {
            Some(other) => film.draw_other(gpu, &paper, chain.size(), other),
            None => film.draw(gpu, &paper, chain.size()),
        }
        if !moving {
            flow.set_room((area.2 as u32, area.3 as u32), film.tones());
        }
        if !captions.is_empty() {
            captions.draw(gpu, &paper, words_area(&said, &film, chain.size()));
        }
        film.finish(gpu, &target);
        chain.show()?;
        ready = false;
        shared.shown.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

impl Engine {
    fn start(
        from: Source,
        shared: &Arc<Shared>,
        window: isize,
        layer: &impl Fn(IUnknown) -> Result<()>,
    ) -> Result<Self> {
        let gpu = Gpu::open()?;
        let chain = Chain::new(&gpu, (16, 9))?;
        layer(chain.content().cast()?)?;
        let wish = *shared.motion.lock().expect("smooth motion wish");
        let smooth = Arc::new(Smooth::open(&gpu, motion_files(), wish, |gpu| Ok(Frames(Film::new(gpu)?)))?);
        let flow = Arc::new(Flow::open(from, gpu.device.clone(), Some(smooth.feeder()))?);
        flow.set_soften(shared.soften.load(Ordering::Relaxed));
        let stop = Arc::new(AtomicBool::new(false));
        let painter = std::thread::Builder::new().name("video paint".into()).spawn({
            let (shared, flow, smooth, stop) = (shared.clone(), flow.clone(), smooth.clone(), stop.clone());
            let room = Room { chain, watch: Watch::new(window) };
            move || {
                let Err(error) = paint(&gpu, room, &flow, &smooth, &shared, &stop) else { return };
                if is_lost(&gpu, &error) {
                    shared.lost.store(true, Ordering::Release);
                } else {
                    flow.set_playing(false);
                    shared.give_up(format!("{error:#}"));
                }
            }
        })?;
        Ok(Self { flow, smooth, stop, painter: Some(painter) })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.flow.set_playing(false);
        let (painter, flow, smooth) = (self.painter.take(), self.flow.clone(), self.smooth.clone());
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
            trouble: Mutex::new(None),
            wanted: Mutex::new(Vec::new()),
            sharper: Mutex::new(sharper::Wish::default()),
            sharp: Mutex::new(sharper::Status::default()),
            fill: AtomicBool::new(false),
            soften: AtomicBool::new(false),
            moving: AtomicBool::new(false),
        });
        let content = RefCell::new(None);
        let window = handle(window);
        let engine = Engine::start(from.clone(), &shared, window, &|new| {
            attach(layer.platform_handle()?, &new)?;
            content.replace(Some(new));
            Ok(())
        })?;
        let content = content.into_inner().ok_or_else(|| anyhow!("the video layer has no content"))?;
        let content = Rc::new(RefCell::new(content));
        layer.set_compositor_recreated_callback(Rc::new({
            let content = content.clone();
            move |handle| attach(handle, &content.borrow())
        }))?;
        Ok(Self {
            surface,
            content,
            shared,
            window,
            engine: RefCell::new(engine),
            from: RefCell::new(from),
            delay: Cell::new(0.),
            own: RefCell::new(Vec::new()),
            tried: Cell::new((0, None)),
        })
    }

    fn revive(&self) {
        let (tries, last) = self.tried.get();
        if !self.shared.lost.load(Ordering::Acquire) || last.is_some_and(|last| last.elapsed() < CARD_AGAIN) {
            return;
        }
        self.tried.set((tries + 1, Some(Instant::now())));
        match self.restart() {
            Ok(()) => self.tried.set((0, Some(Instant::now()))),
            Err(error) if tries + 1 >= CARD_TRIES => {
                self.shared.lost.store(false, Ordering::Release);
                self.set_playing(false);
                self.shared.give_up(format!("The graphics card stopped working: {error:#}"));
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
        let engine = Engine::start(self.from.borrow().clone(), &self.shared, self.window, &|new| {
            attach(layer.platform_handle()?, &new)?;
            self.content.replace(new);
            Ok(())
        })?;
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

    pub fn notice(&self) -> Option<String> {
        self.engine.borrow().flow.notice()
    }

    pub fn facts(&self) -> Option<FileFacts> {
        self.engine.borrow().flow.facts()
    }

    pub fn status(&self) -> Status {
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

    pub fn set_sound(&self, track: i32) {
        self.engine.borrow().flow.set_sound(track);
    }

    pub fn renew(&self, url: String) {
        self.from.borrow_mut().url.clone_from(&url);
        self.engine.borrow().flow.renew(url);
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
        LastPicture(self.surface)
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
