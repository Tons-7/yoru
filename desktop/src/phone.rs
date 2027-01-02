use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result};
use gpui::prelude::*;
use gpui::{AnyWindowHandle, App, Task, Window, WindowBackgroundAppearance, WindowOptions};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::AnyInputState;

use crate::parts::{self, layers};
use crate::start::{self, Begun};
use crate::state::tabs::{Desk, Keep};
use crate::state::{pc, saved, store};
use crate::system::server::{State, Why};
use crate::system::shell;
use crate::{alerts, frame, look, nav, player, server};

pub use crate::assets::Assets;
pub use crate::player::panels::copy_out::runs as copies;
pub use crate::server::owner::hold as hold_key;
pub use crate::state::saved::{Goes, goes as saves};
#[cfg(target_os = "android")]
pub use crate::system::motion::{Comfort, tell as comfort};
pub use crate::system::playing::Press;
pub use crate::system::shell::{Alert, Near, Playing, Scene, Shell, Turn, press, set as set_shell, set_mobile};

const LISTEN: Duration = Duration::from_millis(300);
const NARROWEST: f32 = 320.;
const SMALLEST_TEXT: f32 = 0.85;

pub type Television = (String, String);

static TELEVISION: Mutex<Option<Television>> = Mutex::new(None);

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
    lay_out(Begun::at_home().desk(), cx)
}

#[cfg(target_os = "android")]
pub fn comes_back(message: &str) -> bool {
    crate::state::folder("").is_some_and(|folder| crate::crash::comes_back(&folder, message))
}

pub fn restore(cx: &mut App) -> u64 {
    let desk = crate::state::folder("tabs.json").map(|file| Desk::load(&file, Keep::All).0);
    lay_out(desk.unwrap_or_default(), cx)
}

fn lay_out(desk: Desk, cx: &mut App) -> u64 {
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
    crate::images::Pictures::try_again(cx);
}

pub fn uses_pc() -> bool {
    pc::now().is_some()
}

pub fn reach_pc(cx: &mut App) {
    cx.spawn(async move |cx| {
        let refused = loop {
            match shell::near() {
                Near::Asking => cx.background_executor().timer(LISTEN).await,
                near => break near == Near::No,
            }
        };
        pc::set_refused(refused);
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
    layers::step_back(window, cx)
        || crate::actions::closed_info(window, cx)
        || player::phone::back(window, cx)
        || nav::back(window, cx)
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
    let television = if uses_pc() { None } else { player::phone::television(cx) };
    *TELEVISION.lock().unwrap_or_else(PoisonError::into_inner) = television;
    start::keep_now(cx);
    store::put_away(cx);
}

pub fn returned(cx: &mut App) {
    store::set_visible(true, cx);
    player::phone::returned(cx);
}

pub fn secret(window: &mut Window, cx: &mut App) -> bool {
    let input = window.focused_input(cx);
    input.as_ref().and_then(AnyInputState::as_input).is_some_and(|input| input.read(cx).presentation().is_masked())
}

pub fn television() -> Option<Television> {
    TELEVISION.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn fitting_text(asked: f32, width: f32) -> f32 {
    if asked > 1. { asked.min((width / NARROWEST).max(1.)) } else { asked.max(SMALLEST_TEXT) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_text_still_leaves_room_for_the_page() {
        assert_eq!(fitting_text(1., 360.), 1.);
        assert_eq!(fitting_text(2., 360.), 1.125);
        assert_eq!(fitting_text(1.15, 412.), 1.15);
        assert_eq!(fitting_text(1.5, 800.), 1.5);
        assert_eq!(fitting_text(1.3, 280.), 1.);
        assert_eq!(fitting_text(0.5, 360.), 0.85);
    }
}
