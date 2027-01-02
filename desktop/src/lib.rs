#![recursion_limit = "256"]

extern crate gpui_kit as gpui;

#[macro_use]
mod here;

mod actions;
mod alerts;
mod assets;
mod crash;
mod frame;
mod images;
mod look;
#[cfg(feature = "measure")]
mod measure;
mod nav;
mod pages;
mod parts;
#[cfg(target_os = "android")]
pub mod phone;
mod player;
mod rules;
mod server;
mod skin;
mod start;
mod state;
mod system;
mod video;

use std::path::PathBuf;

use gpui::{App, AppContext, TitlebarOptions, WindowOptions, px, size};
use gpui_kit::component::TitleBar;

use look::Taste;
use server::Client;
use server::live::Reach;
use state::places::Place;
use state::tabs::How;

fn hidden() -> bool {
    cfg!(feature = "driver") && std::env::var_os("YORU_HIDDEN").is_some()
}

fn turn_full_screen(window: &gpui::Window) {
    if !hidden() {
        window.toggle_fullscreen();
    }
}

fn asked_place() -> Option<Place> {
    let address = std::env::var("YORU_OPEN").ok().filter(|_| cfg!(feature = "driver"))?;
    Place::read(&address)
}

const TRIAL_SERVER: &str = "http://127.0.0.1:4380";

fn server_place() -> server::Place {
    match std::env::var("YORU_URL").ok().filter(|base| !base.is_empty()) {
        Some(base) => server::Place::at(&base),
        None if cfg!(any(debug_assertions, feature = "driver")) => server::Place::at(TRIAL_SERVER),
        None => server::Place::at(system::server::Home::find().base()),
    }
}

fn saved_folder() -> Option<PathBuf> {
    match std::env::var_os("YORU_SAVED").filter(|folder| !folder.is_empty()) {
        Some(folder) => Some(folder.into()),
        None if cfg!(feature = "driver") => None,
        None if state::pc::now().is_some() => state::folder("saved-pc"),
        None => state::folder("saved"),
    }
}

fn episodes_folder() -> Option<PathBuf> {
    if cfg!(target_os = "android") { state::folder("saved-pc") } else { saved_folder() }
}

fn install_pictures(place: &server::Place, cx: &mut App) {
    let place = images::Place { base: place.base.clone(), headers: place.headers() };
    images::Pictures::install(images::Setup { place, ..images::Setup::default() }, cx);
    let mut fine = true;
    cx.observe(&state::store::here(cx), move |store, cx| {
        let was = std::mem::replace(&mut fine, *store.read(cx).reach() == Reach::Fine);
        if fine && !was {
            images::Pictures::try_again(cx);
        }
    })
    .detach();
}

fn set_up(place: &server::Place, cx: &mut App) {
    if let Err(error) = assets::add_fonts(cx) {
        eprintln!("fonts: {error:#}");
    }
    gpui_kit::init(cx);
    if hidden() {
        gpui_kit::base::set_popups_beyond_window(false, cx);
    }
    look::apply(Taste::default(), cx);
    state::store::start(Client::new(place.clone()), saved_folder(), cx);
    state::saved::start(episodes_folder(), cx);
    state::store::follow_changes(cx);
    skin::wear(cx);
    install_pictures(place, cx);
    frame::bind_keys(cx);
    player::bind_keys(cx);
    pages::search::start(cx);
    pages::settings::start(cx);
    frame::menus::start(cx);
}

#[cfg(not(target_os = "android"))]
pub fn main() {
    let begun = start::begin().unwrap_or_else(|code| std::process::exit(code));
    let hidden = hidden();
    let app = gpui_kit::application().with_assets(assets::Assets);
    #[cfg(target_os = "macos")]
    let begun = {
        let mut begun = begun;
        begun.hear_links(&app);
        begun
    };
    app.run(move |cx| {
        start::identify(cx);
        set_up(&server_place(), cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let mut desk = begun.desk();
        let main = desk.main().id;
        if let Some(place) = asked_place() {
            desk.open(main, place, How::Here);
        }
        nav::install(desk, cx);
        let larger = pages::settings::size(cx).clamp(1., 1.25);
        let least = if parts::on_phone() { (320., 320.) } else { (760. * larger, 520. * larger) };
        let (bounds, display_id) = begun.bounds(cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            display_id,
            window_min_size: Some(size(px(least.0), px(least.1))),
            show: !hidden,
            focus: !hidden,
            app_id: Some(system::APP_ID.into()),
            titlebar: Some(TitlebarOptions {
                traffic_light_position: Some(parts::caption::lights_at(pages::settings::size(cx))),
                ..TitleBar::title_bar_options()
            }),
            ..TitleBar::window_options()
        };
        let build = move |window: &mut gpui::Window, cx: &mut App| {
            start::follow(begun, window, cx);
            cx.new(|cx| frame::Frame::new(main, window, cx))
        };
        let opening = gpui_kit::open_window(options, cx, build);
        cx.spawn(async move |_| {
            if let Err(error) = opening.await {
                eprintln!("the window could not open: {error:#}");
                std::process::exit(1);
            }
        })
        .detach();
    });
}
