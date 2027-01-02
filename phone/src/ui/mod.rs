mod dispatcher;
mod fonts;
mod gpu;
mod letters;
mod platform;
mod under;
mod window;
mod yoru;

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use gpui::{
    App, Application, ApplicationHandle, ForegroundExecutor, Instant, Keystroke, Modifiers, PinchEvent,
    PlatformTextSystem, TouchEvent, TouchId, TouchPhase, point, px,
};
use ndk::native_window::NativeWindow;

use dispatcher::Dispatcher;
use gpu::Glass;
use letters::Letters;
use platform::Phone;
use window::Pane;
use yoru::Inside;

use crate::fingers::{Fingers, Pinch, Pinched, Step};

const SYSTEM_FONT: &str = "Roboto";
const HOLD: Duration = Duration::from_millis(420);
const REPEATED: i32 = 8;
const RELEASED: i32 = 16;

struct Ui {
    app: ApplicationHandle,
    pane: Rc<Pane>,
    fingers: RefCell<Fingers>,
    pinch: RefCell<Pinch>,
    inside: Rc<Inside>,
    open: Rc<Cell<bool>>,
    stands: Rc<Cell<bool>>,
}

thread_local! {
    static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) };
}

fn ui() -> Option<Rc<Ui>> {
    UI.with_borrow(Clone::clone)
}

pub fn is_here() -> bool {
    ui().is_some()
}

impl Ui {
    fn new() -> Result<Self> {
        let text: Arc<dyn PlatformTextSystem> = Arc::new(Letters::new(SYSTEM_FONT));
        fonts::load(&*text)?;
        let pane = Rc::new(Pane::default());
        let executor = ForegroundExecutor::new(Arc::new(Dispatcher::new()?));
        let phone = Rc::new(Phone { pane: pane.clone(), executor, text });
        let inside = Rc::new(Inside::default());
        let app = Application::with_platform(phone).with_assets(yoru_desktop::phone::Assets).run_embedded({
            let inside = inside.clone();
            move |cx| inside.begin(cx)
        });
        let (open, stands) = (Rc::default(), Rc::default());
        Ok(Self { app, pane, fingers: RefCell::default(), pinch: RefCell::default(), inside, open, stands })
    }

    fn open(&self) {
        if self.open.replace(true) {
            return;
        }
        let (open, stands, pane) = (self.open.clone(), self.stands.clone(), self.pane.clone());
        self.with(|inside, cx| {
            let opened = inside.open(cx);
            cx.spawn(async move |_| {
                match opened.await {
                    Ok(_) => stands.set(true),
                    Err(error) => {
                        open.set(false);
                        log::error!("the window did not open: {error:#}");
                        crate::trouble(&format!("The window did not open: {error:#}"));
                    }
                }
                pane.ask();
            })
            .detach();
        });
    }

    fn with<R>(&self, work: impl FnOnce(&Inside, &mut App) -> R) -> R {
        self.app.update(|cx| work(&self.inside, cx))
    }
}

fn sampled(time_ms: i64) -> Option<Instant> {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } != 0 {
        return None;
    }
    let age = now.tv_sec * 1000 + now.tv_nsec / 1_000_000 - time_ms;
    Instant::now().checked_sub(Duration::from_millis(age.clamp(0, 1000) as u64))
}

pub fn begin() -> Result<()> {
    if ui().is_none() {
        UI.set(Some(Rc::new(Ui::new()?)));
    }
    Ok(())
}

pub fn attach(window: NativeWindow, width: u32, height: u32, density: f32) {
    let Some(ui) = ui() else { return };
    let scale = if density > 0. { density } else { 1. };
    ui.pane.attach(Glass(window), (width.max(1), height.max(1)), scale);
    ui.open();
}

pub fn detach() {
    let Some(ui) = ui() else { return };
    ui.pane.detach();
}

pub fn touch(action: i32, pointer: i32, x: f32, y: f32, time_ms: i64) {
    let Some(ui) = ui() else { return };
    let scale = ui.pane.scale();
    let (position, timestamp) = (point(px(x / scale), px(y / scale)), sampled(time_ms));
    let steps = ui.fingers.borrow_mut().turn(action, pointer);
    for (id, step) in steps {
        let pinched = ui.pinch.borrow_mut().turn(id, step, (x / scale, y / scale));
        let phase = match step {
            Step::Down => TouchPhase::Started,
            Step::Move => TouchPhase::Moved,
            Step::Up => TouchPhase::Ended,
            Step::Lost => TouchPhase::Cancelled,
        };
        ui.pane.touch(TouchEvent {
            id: TouchId(id),
            phase,
            position,
            predicted_position: None,
            force: None,
            timestamp,
        });
        if let Some(Pinched { stage, by, at }) = pinched {
            let phase = match stage {
                Step::Down => TouchPhase::Started,
                Step::Move => TouchPhase::Moved,
                Step::Up => TouchPhase::Ended,
                Step::Lost => TouchPhase::Cancelled,
            };
            ui.pane.pinch(PinchEvent {
                position: point(px(at.0), px(at.1)),
                delta: by,
                modifiers: Modifiers::default(),
                phase,
            });
        }
        if matches!(step, Step::Down) && !ui.pinch.borrow().on() {
            let (pane, press) = (ui.pane.clone(), ui.pane.press_number());
            ui.with(|_, cx| {
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(HOLD).await;
                    pane.rests(press, TouchId(id));
                })
                .detach();
            });
        }
    }
}

pub fn scroll(x: f32, y: f32, across: f32, down: f32) {
    let Some(ui) = ui() else { return };
    let scale = ui.pane.scale();
    ui.pane.scroll(point(px(x / scale), px(y / scale)), point(px(across / scale), px(down / scale)));
}

pub fn right_press(x: f32, y: f32) {
    let Some(ui) = ui() else { return };
    let scale = ui.pane.scale();
    ui.pane.right_press(point(px(x / scale), px(y / scale)));
}

pub fn keyboard(open: bool) {
    if let Some(ui) = ui() {
        ui.with(|inside, cx| inside.keyboard(open, cx));
        ui.pane.ask();
    }
}

pub fn frame() {
    let Some(ui) = ui() else { return };
    ui.pane.frame();
    if ui.pane.ready() && ui.pane.is_writing() {
        let secret = ui.with(Inside::secret);
        ui.pane.follow_the_field(secret);
    }
}

pub fn press(key: i32) {
    if let Some(ui) = ui() {
        ui.inside.press(key);
    }
}

pub fn small(small: bool) {
    if let Some(ui) = ui() {
        ui.with(|inside, cx| inside.small(small, cx));
        ui.pane.ask();
    }
}

pub fn left() {
    if let Some(ui) = ui() {
        ui.with(Inside::left);
    }
}

pub fn returned() {
    if let Some(ui) = ui() {
        ui.with(Inside::returned);
    }
}

pub fn run(on: bool) {
    if let Some(ui) = ui() {
        ui.inside.run(on);
    }
}

pub fn seek(to: i64) {
    if let Some(ui) = ui() {
        ui.inside.seek(to);
    }
}

pub fn write(place: Range<usize>, text: &str, whole: (String, usize, usize)) {
    if let Some(ui) = ui() {
        ui.pane.write(place, text, whole);
    }
}

pub fn key(name: String, letter: String, held: i32) {
    let Some(ui) = ui() else { return };
    let modifiers =
        Modifiers { shift: held & 1 != 0, control: held & 2 != 0, alt: held & 4 != 0, ..Modifiers::default() };
    let stroke = Keystroke { modifiers, key: name, key_char: Some(letter).filter(|letter| !letter.is_empty()) };
    if held & RELEASED != 0 {
        ui.pane.key_up(stroke);
    } else {
        ui.pane.key(stroke, held & REPEATED != 0);
    }
}

pub fn back() -> bool {
    ui().is_some_and(|ui| ui.with(Inside::back))
}

pub fn restored() {
    if let Some(ui) = ui().filter(|ui| !ui.open.get()) {
        ui.with(Inside::restored);
    }
}

pub fn select(place: Range<usize>) {
    if let Some(ui) = ui() {
        ui.pane.select(place);
    }
}

pub fn link(link: String) {
    if let Some(ui) = ui() {
        ui.with(|inside, cx| inside.link(link, cx));
    }
}

pub fn elsewhere() -> bool {
    ui().is_some_and(|ui| ui.with(Inside::elsewhere))
}

pub fn served(started: Result<(), String>) {
    if let Some(ui) = ui() {
        ui.with(|inside, cx| inside.served(started, cx));
    }
}

pub fn stopped() {
    if let Some(ui) = ui() {
        ui.with(Inside::stopped);
    }
}

pub fn network_changed() {
    if let Some(ui) = ui() {
        ui.with(Inside::network_changed);
    }
}

pub fn stands() -> bool {
    ui().is_some_and(|ui| ui.stands.get())
}
