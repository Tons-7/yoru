use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result};
use gpui::prelude::*;
use gpui::{AnyWindowHandle, App, Task, Window, WindowBackgroundAppearance, WindowOptions};

use crate::parts::{self, layers};
use crate::start::{self, Begun};
use crate::state::{pc, saved, store};
use crate::system::server::{State, Why};
use crate::system::shell;
use crate::{alerts, frame, look, nav, player, server};

pub use crate::assets::Assets;
pub use crate::server::owner::hold as hold_key;
pub use crate::system::playing::Press;
pub use crate::system::shell::{Alert, Near, Playing, Scene, Shell, Turn, press, set as set_shell, set_mobile};

const LISTEN: Duration = Duration::from_millis(300);

pub fn start(base: &str, home: PathBuf, cx: &mut App) -> u64 {
    crate::state::live_in(home);
    let (place, state) = match pc::begin() {
        Some(pc) => (pc.place(), State::Looking),
        None => {
            server::owner::expect(base);
            (server::Place::at(base), State::Starting)
        }
    };
    crate::set_up(&place, cx);
    start::serve(state, cx);
    let desk = Begun::at_home().desk();
    let main = desk.main().id;
    nav::install(desk, cx);
    main
}

pub fn open(main: u64, cx: &mut App) -> Task<Result<AnyWindowHandle>> {
    let options = WindowOptions {
        titlebar: None,
        window_background: WindowBackgroundAppearance::Transparent,
        ..WindowOptions::default()
    };
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        start::follow(Begun::at_home(), window, cx);
        cx.new(|cx| frame::Frame::new(main, window, cx))
    });
    cx.spawn(async move |_| Ok(opening.await?.0))
}

pub fn served(started: Result<(), String>, cx: &mut App) {
    let state = match started {
        Ok(()) => State::Here { version: env!("YORU_APP_VERSION").into(), run: 0 },
        Err(why) => State::Missing(Why::NotStarted(why)),
    };
    start::serve(state, cx);
}

pub fn stopped(cx: &mut App) {
    start::serve(State::Missing(Why::Stopped(0)), cx);
    store::try_again(cx);
}

pub fn network_changed(cx: &mut App) {
    saved::network_changed(cx);
}

pub fn uses_pc() -> bool {
    pc::now().is_some()
}

pub fn reach_pc(cx: &mut App) {
    cx.spawn(async move |cx| {
        while shell::near() == Near::Asking {
            cx.background_executor().timer(LISTEN).await;
        }
        cx.update(|cx| store::try_again(cx));
        cx.background_spawn(async { follow_push() }).await;
    })
    .detach();
}

fn follow_push() {
    let (Some(pc), Some(shell)) = (pc::now(), shell::get()) else { return };
    match server::Client::new(pc.place()).push_key() {
        Ok(key) => (shell.push)(&key),
        Err(fault) => eprintln!("no push from the PC: {fault}"),
    }
}

pub fn pushed(endpoint: &str, point: &str, auth: &str) -> Result<()> {
    let pc = pc::now().context("this phone has no PC")?;
    let told = server::Client::new(pc.place()).push_to(endpoint, point, auth);
    told.map_err(|fault| anyhow::anyhow!("{fault}"))
}

pub fn keyboard(open: bool, cx: &mut App) {
    if parts::keyboard(open) {
        cx.refresh_windows();
    }
}

pub fn follow_colour(tell: impl Fn(u32, bool) + 'static, cx: &mut App) {
    let tell = move |cx: &mut App| {
        let page = look::of(cx).page;
        tell(u32::from(gpui::Rgba::from(page)) >> 8 | 0xff00_0000, page.l > 0.5);
    };
    tell(cx);
    cx.observe_global::<look::Look>(tell).detach();
}

pub fn back(window: &mut Window, cx: &mut App) -> bool {
    layers::close(window, cx) || player::phone::back(window, cx) || nav::back(window, cx)
}

pub fn small(small: bool, window: &mut Window, cx: &mut App) {
    player::phone::small(small, window, cx);
}

pub fn check_alerts(base: &str, show: bool) -> bool {
    let place = pc::begin().map_or_else(|| server::Place::at(base), |pc| pc.place());
    alerts::check(&place, show)
}

pub fn link(link: &str, window: &mut Window, cx: &mut App) {
    alerts::open(link, window, cx);
}

pub fn left(cx: &mut App) {
    player::phone::left(cx);
}

pub fn returned(cx: &mut App) {
    player::phone::returned(cx);
}
