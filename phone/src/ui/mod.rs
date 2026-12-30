mod controls;
mod dispatcher;
mod fonts;
mod gpu;
mod look;
mod platform;
mod rules;
mod window;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use gpui::prelude::*;
use gpui::{
    Application, ApplicationHandle, ForegroundExecutor, Instant, PlatformTextSystem, TouchEvent, TouchId, TouchPhase,
    WindowBackgroundAppearance, WindowHandle, WindowOptions, point, px,
};
use gpui_renderer_wgpu::CosmicTextSystem;
use ndk::native_window::NativeWindow;

use controls::Controls;
use dispatcher::Dispatcher;
use gpu::Glass;
use platform::Phone;
use rules::{Fingers, Step};
use window::Pane;

struct Ui {
    app: ApplicationHandle,
    pane: Rc<Pane>,
    fingers: RefCell<Fingers>,
    window: Rc<Cell<Option<WindowHandle<Controls>>>>,
    opening: Rc<Cell<bool>>,
}

thread_local! {
    static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) };
}

fn ui() -> Option<Rc<Ui>> {
    UI.with_borrow(Clone::clone)
}

impl Ui {
    fn new(fonts: &std::path::Path) -> Result<Self> {
        let text: Arc<dyn PlatformTextSystem> = Arc::new(CosmicTextSystem::new_without_system_fonts(look::SYSTEM));
        fonts::load(fonts, &*text)?;
        let pane = Rc::new(Pane::default());
        let executor = ForegroundExecutor::new(Arc::new(Dispatcher::new()?));
        let phone = Rc::new(Phone { pane: pane.clone(), executor, text });
        let app = Application::with_platform(phone).with_assets(look::Icons).run_embedded(|_| {});
        Ok(Self { app, pane, fingers: RefCell::default(), window: Rc::default(), opening: Rc::default() })
    }

    fn open(&self) {
        if self.window.get().is_some() || self.opening.replace(true) {
            return;
        }
        let options = WindowOptions {
            titlebar: None,
            window_background: WindowBackgroundAppearance::Transparent,
            ..WindowOptions::default()
        };
        let (window, opening, pane) = (self.window.clone(), self.opening.clone(), self.pane.clone());
        self.app.update(|cx| {
            let opened = cx.open_window(options, {
                let pane = pane.clone();
                move |window, cx| cx.new(|cx| Controls::new(pane.words(), pane.solid(), window, cx))
            });
            cx.spawn(async move |_| {
                match opened.await {
                    Ok(handle) => window.set(Some(handle)),
                    Err(error) => {
                        log::error!("controls: the window did not open: {error:#}");
                        crate::say("The controls can't be shown on this phone.");
                    }
                }
                opening.set(false);
                pane.ask();
            })
            .detach();
        });
    }

    fn controls<R: Default>(&self, work: impl FnOnce(&mut Controls, &mut gpui::Context<Controls>) -> R) -> R {
        let Some(window) = self.window.get() else { return R::default() };
        self.app.update(|cx| window.update(cx, |controls, _, cx| work(controls, cx))).unwrap_or_default()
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

pub fn begin(fonts: PathBuf) {
    if ui().is_some() {
        return;
    }
    match Ui::new(&fonts) {
        Ok(made) => UI.set(Some(Rc::new(made))),
        Err(error) => log::error!("controls: did not start: {error:#}"),
    }
}

pub fn attach(window: NativeWindow, width: u32, height: u32, density: f32) {
    let Some(ui) = ui() else { return };
    let scale = if density > 0. { density } else { 1. };
    ui.pane.attach(Glass(window), (width.max(1), height.max(1)), scale);
    ui.open();
    ui.controls(|controls, cx| controls.look(cx));
}

pub fn detach() {
    let Some(ui) = ui() else { return };
    ui.controls(|controls, cx| {
        controls.give_up(cx);
        controls.rest();
    });
    ui.pane.detach();
}

pub fn touch(action: i32, pointer: i32, x: f32, y: f32, time_ms: i64) {
    let Some(ui) = ui() else { return };
    let scale = ui.pane.scale();
    let (position, timestamp) = (point(px(x / scale), px(y / scale)), sampled(time_ms));
    let steps = ui.fingers.borrow_mut().turn(action, pointer);
    for (id, step) in steps {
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
    }
}

pub fn insets(left: f32, top: f32, right: f32, bottom: f32) {
    if let Some(ui) = ui() {
        ui.pane.set_edges([left, top, right, bottom]);
    }
}

pub fn frame(_nanos: i64) {
    let Some(ui) = ui() else { return };
    if !ui.pane.frame() && ui.pane.ready() {
        ui.controls(|controls, cx| controls.look(cx));
    }
}

pub fn press(key: i32) {
    if let Some(ui) = ui() {
        ui.controls(|controls, cx| controls.press(key, cx));
    }
}

pub fn back() -> bool {
    ui().is_some_and(|ui| ui.controls(|controls, cx| controls.give_up(cx)))
}
