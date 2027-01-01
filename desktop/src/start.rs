use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui::prelude::*;
use gpui::{App, Bounds, Context, Entity, Global, Pixels, Subscription, Task, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

use crate::alerts;
use crate::crash::{self, Crash};
use crate::nav;
use crate::pages::settings::own;
use crate::state::fetching::PrefsOf;
use crate::state::pc;
use crate::state::store::{self, Watch, watch};
use crate::state::tabs::{self, Desk, Keep};
use crate::system::server::{Home, Server, State, Why};
use crate::system::single::{self, Door, Entry};
use crate::system::{News, identity, shell};

const DONE: i32 = 0;
const NOT_OPEN: i32 = 3;
const NO_ALERTS: i32 = 4;
const STILL_OPEN: i32 = 5;
const CLOSES_WITHIN: Duration = Duration::from_secs(6);
const LOOK_AGAIN: Duration = Duration::from_millis(150);
const SAVE_AFTER: Duration = Duration::from_millis(1200);
const LEAST: (f32, f32) = (760., 520.);
const USUAL: (f32, f32) = (1360., 860.);
const SEEN: f32 = 80.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    Open(Option<String>),
    Alerts(Vec<i64>),
    Quit { for_update: bool },
    Version,
}

impl Call {
    pub fn read(args: &[String]) -> Self {
        let has = |word: &str| args.iter().any(|arg| arg == word);
        if has("--version") {
            return Self::Version;
        }
        if has("--quit") || has("--quit-for-update") {
            return Self::Quit { for_update: has("--quit-for-update") };
        }
        if let Some(at) = args.iter().position(|arg| arg == "--notify") {
            let ids = args.get(at + 1).map(String::as_str).unwrap_or_default();
            return Self::Alerts(ids.split(',').filter_map(|id| id.trim().parse().ok()).collect());
        }
        Self::Open(args.iter().find(|arg| !arg.starts_with("--")).cloned())
    }
}

pub struct Begun {
    call: Call,
    door: Option<(Door, News<Vec<String>>)>,
    server: Option<(Server, News<State>)>,
    folder: Option<PathBuf>,
    crash: Option<Crash>,
    links: Option<News<Vec<String>>>,
}

#[cfg(target_os = "macos")]
impl Begun {
    pub fn hear_links(&mut self, app: &gpui::Application) {
        let (post, links) = crate::system::post();
        app.on_open_urls(move |urls| {
            post.send(urls);
        });
        self.links = Some(links);
    }
}

pub fn real() -> bool {
    !cfg!(any(debug_assertions, feature = "driver")) && std::env::var_os("YORU_URL").is_none()
}

fn left(name: &str, args: &[String], since: Instant) -> i32 {
    while since.elapsed() < CLOSES_WITHIN {
        if matches!(single::enter(name, args), Ok(Entry::First(..))) {
            return DONE;
        }
        std::thread::sleep(LOOK_AGAIN);
    }
    STILL_OPEN
}

#[cfg(any(test, target_os = "linux"))]
fn frames_only_x11(desktops: &str) -> bool {
    desktops.split(':').any(|desktop| desktop.eq_ignore_ascii_case("gnome"))
}

#[cfg(target_os = "linux")]
fn let_the_desktop_draw_the_frame() {
    let x11 = std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty());
    if x11 && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktops| frames_only_x11(&desktops)) {
        unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    }
}

pub fn begin() -> Result<Begun, i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(target_os = "linux")]
    if let Some(code) = crate::system::notify::errand(&args) {
        return Err(code);
    }
    #[cfg(target_os = "linux")]
    let_the_desktop_draw_the_frame();
    let call = Call::read(&args);
    if call == Call::Version {
        println!("{}", env!("YORU_APP_VERSION"));
        return Err(DONE);
    }
    if !real() {
        let folder = std::env::var_os("YORU_SAVED").filter(|folder| !folder.is_empty()).map(PathBuf::from);
        return Ok(Begun { call, door: None, server: None, folder, crash: None, links: None });
    }
    let name = single::name();
    let quits = matches!(call, Call::Quit { .. });
    if matches!(call, Call::Alerts(_)) {
        if !own::alerts_kept() {
            return Err(DONE);
        }
        if !alerts::allowed() {
            return Err(NO_ALERTS);
        }
    }
    let since = Instant::now();
    let door = match single::enter(&name, &args) {
        Ok(Entry::HandedOver) if quits => return Err(left(&name, &args, since)),
        Ok(Entry::HandedOver) => return Err(DONE),
        Ok(Entry::First(..)) if quits => return Err(NOT_OPEN),
        Ok(Entry::First(door, news)) => {
            if let Call::Alerts(ids) = &call {
                drop((door, news));
                let place = crate::server::Place::at(Home::find().base());
                return Err(if alerts::show_without_window(&place, ids) { DONE } else { NO_ALERTS });
            }
            Some((door, news))
        }
        Err(_) if quits => return Err(STILL_OPEN),
        Err(_) if matches!(call, Call::Alerts(_)) => return Err(NO_ALERTS),
        Err(error) => {
            eprintln!("only one Yoru at a time: {error}");
            None
        }
    };
    let server = Server::watch(Home::find()).inspect_err(|error| eprintln!("server watch: {error}")).ok();
    let folder = crate::state::folder("");
    let crash = folder.as_deref().and_then(crash::last);
    if let Some(folder) = &folder {
        crash::watch(folder.clone());
    }
    Ok(Begun { call, door, server, folder, crash, links: None })
}

pub fn identify(cx: &mut App) {
    if !real() {
        return;
    }
    cx.set_app_identity(identity::APP, identity::NAME);
    cx.background_spawn(async {
        let settled = std::env::current_exe().and_then(|app| identity::settle(&app, None));
        if let Err(error) = settled {
            eprintln!("app identity: {error}");
        }
    })
    .detach();
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Placed {
    updating: bool,
    maximized: bool,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Placed {
    fn of(bounds: Bounds<Pixels>, maximized: bool) -> Self {
        Self {
            updating: false,
            maximized,
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
        }
    }

    fn bounds(self) -> Bounds<Pixels> {
        let whole = size(px(self.width.max(LEAST.0)), px(self.height.max(LEAST.1)));
        Bounds::new(point(px(self.x), px(self.y)), whole)
    }

    fn tabs_back(self) -> Keep {
        if self.updating { Keep::All } else { Keep::Pinned }
    }

    fn is_seen(self, screens: &[Bounds<Pixels>]) -> bool {
        let known = [self.x, self.y, self.width, self.height].iter().all(|side| side.is_finite()) && self.width > 0.;
        let bar = Bounds::new(self.bounds().origin, size(self.bounds().size.width, px(SEEN / 2.)));
        known
            && screens.iter().any(|screen| {
                let shared = screen.intersect(&bar);
                f32::from(shared.size.width) >= SEEN && f32::from(shared.size.height) > 0.
            })
    }
}

fn read_place(folder: &Path) -> Placed {
    let text = std::fs::read(folder.join("window.json")).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

#[cfg(target_os = "android")]
impl Begun {
    pub fn at_home() -> Self {
        let folder = crate::state::folder("");
        Self { call: Call::Open(None), door: None, server: None, folder, crash: None, links: None }
    }
}

impl Begun {
    pub fn desk(&self) -> Desk {
        match &self.folder {
            Some(folder) => {
                let back = self.crash.as_ref().map_or_else(|| read_place(folder).tabs_back(), Crash::tabs_back);
                Desk::load(&folder.join("tabs.json"), back).0
            }
            None => Desk::read("", Keep::Pinned).0,
        }
    }

    pub fn bounds(&self, cx: &App) -> WindowBounds {
        let usual = Bounds::centered(None, size(px(USUAL.0), px(USUAL.1)), cx);
        let Some(folder) = self.folder.as_ref().filter(|_| real()) else { return WindowBounds::Windowed(usual) };
        let placed = read_place(folder);
        let screens: Vec<_> = cx.displays().iter().map(|screen| screen.bounds()).collect();
        let bounds = if placed.is_seen(&screens) { placed.bounds() } else { usual };
        if placed.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Fullscreen(bounds) }
    }
}

pub struct Keeper {
    folder: Option<PathBuf>,
    placed: Placed,
    prefs: Watch<PrefsOf>,
    saving: Option<Task<()>>,
    server: Option<Server>,
    for_update: bool,
    _door: Option<Door>,
    _ears: Vec<Subscription>,
    _news: Vec<Task<()>>,
}

struct Held(Entity<Keeper>);

impl Global for Held {}

fn bounds_now(window: &Window) -> Bounds<Pixels> {
    match window.window_bounds() {
        WindowBounds::Windowed(bounds) | WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds) => bounds,
    }
}

fn answer(call: Call, window: &mut Window, cx: &mut App) {
    match call {
        Call::Open(link) => {
            window.activate_window();
            if let Some(link) = link {
                alerts::open(&link, window, cx);
            }
        }
        Call::Quit { for_update } => {
            if let Some(held) = cx.try_global::<Held>() {
                held.0.clone().update(cx, |keeper, _| keeper.for_update |= for_update);
            }
            cx.quit();
        }
        Call::Alerts(ids) => alerts::show(ids, cx),
        Call::Version => {}
    }
}

pub fn follow(begun: Begun, window: &mut Window, cx: &mut App) {
    let Begun { call, door, server, folder, crash, links } = begun;
    if let Some(crash) = crash {
        crash.tell(cx);
    }
    let (door, calls) = door.unzip();
    let (server, states) = server.unzip();
    let keeper = cx.new(|cx| {
        let placed = Placed { updating: false, ..folder.as_deref().map(read_place).unwrap_or_default() };
        let mut ears = vec![
            cx.observe_window_bounds(window, |keeper: &mut Keeper, window, cx| {
                keeper.placed = Placed::of(bounds_now(window), keeper.placed.maximized);
                keeper.save_soon(cx);
            }),
            cx.observe(&nav::yoru(cx), |keeper, _, cx| keeper.save_soon(cx)),
            cx.on_app_quit(|keeper, cx| {
                keeper.leave(cx);
                std::future::ready(())
            }),
        ];
        let prefs = watch(PrefsOf(0), cx);
        ears.push(cx.observe(prefs.slot(), |keeper: &mut Keeper, _, cx| {
            let Some(prefs) = keeper.prefs.data(cx) else { return };
            let maximized = prefs.word("window.mode") == "maximized";
            if keeper.placed.maximized != maximized {
                keeper.placed.maximized = maximized;
                keeper.save_soon(cx);
            }
        }));
        let mut news = Vec::new();
        for mut calls in [calls, links].into_iter().flatten() {
            news.push(cx.spawn_in(window, async move |_, cx| {
                while let Some(args) = calls.next().await {
                    if cx.update(|window, cx| answer(Call::read(&args), window, cx)).is_err() {
                        break;
                    }
                }
            }));
        }
        if let Some(mut states) = states {
            news.push(cx.spawn(async move |_, cx| {
                while let Some(state) = states.next().await {
                    cx.update(|cx| serve(state, cx));
                }
            }));
        }
        let saving = None;
        Keeper { folder, placed, prefs, saving, server, for_update: false, _door: door, _ears: ears, _news: news }
    });
    cx.set_global(Held(keeper));
    if real() {
        alerts::start(window, cx);
    }
    if let Call::Open(Some(link)) = call {
        window.defer(cx, move |window, cx| alerts::open(&link, window, cx));
    }
}

pub struct Serving(State);

impl Global for Serving {}

pub fn serve(state: State, cx: &mut App) {
    let here = matches!(state, State::Here { .. });
    cx.set_global(Serving(state));
    if here {
        store::try_again(cx);
    }
}

fn why_away(state: &State) -> Option<&'static str> {
    Some(match state {
        State::Starting => "Yoru is starting.",
        State::Missing(Why::NoProgram) if cfg!(windows) => {
            "yoru.exe is missing. Extract Yoru again, into the same folder."
        }
        State::Missing(Why::NoProgram) => "A part of Yoru is missing. Install Yoru again.",
        State::Missing(Why::NotStarted(_)) => "Yoru couldn't start here.",
        State::Missing(Why::Stopped(_)) => "Yoru stopped by itself.",
        State::Missing(Why::NotBack) => "Yoru didn't come back after it closed.",
        State::Looking | State::Here { .. } | State::Away => return None,
    })
}

pub fn why_not_connected(cx: &App) -> Option<&'static str> {
    cx.try_global::<Serving>().and_then(|serving| why_away(&serving.0))
}

pub fn start_server(cx: &mut App) {
    let held = cx.try_global::<Held>();
    if let Some(server) = held.and_then(|held| held.0.read(cx).server.as_ref()) {
        return server.start();
    }
    serve_on_phone(cx);
}

fn serve_on_phone(cx: &mut App) {
    if let Some(shell) = shell::get().filter(|_| pc::now().is_none()) {
        serve(State::Starting, cx);
        (shell.serve)();
    }
}

pub fn wake_phone(cx: &mut App) {
    if cx.try_global::<Serving>().is_some_and(|serving| matches!(serving.0, State::Missing(_))) {
        serve_on_phone(cx);
    }
}

fn write(folder: &Path, tabs: &str, placed: Placed) -> std::io::Result<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock();
    std::fs::create_dir_all(folder)?;
    tabs::keep(&folder.join("tabs.json"), tabs)?;
    tabs::keep(&folder.join("window.json"), &serde_json::to_string(&placed)?)
}

impl Keeper {
    fn save_soon(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.clone() else { return };
        self.saving = Some(cx.spawn(async move |keeper, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let now = keeper.update(cx, |keeper, cx| (nav::yoru(cx).read(cx).desk.save(), keeper.placed));
            let Ok((tabs, placed)) = now else { return };
            let written = cx.background_spawn(async move { write(&folder, &tabs, placed) }).await;
            if let Err(error) = written {
                eprintln!("window and tabs not saved: {error}");
            }
        }));
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.saving = None;
        single::leaving();
        if let Some(folder) = &self.folder {
            let placed = Placed { updating: self.for_update, ..self.placed };
            let _ = write(folder, &nav::yoru(cx).read(cx).desk.save(), placed);
        }
        if self.server.take().is_some() && !self.for_update {
            let yoru = store::here(cx).read(cx).yoru().clone();
            let starting = cx.try_global::<Serving>().is_some_and(|serving| serving.0 == State::Starting);
            let tries = if starting { 8 } else { 1 };
            for left in (0..tries).rev() {
                if yoru.app_closed().is_ok() || left == 0 {
                    break;
                }
                std::thread::sleep(LOOK_AGAIN);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(args: &[&str]) -> Call {
        Call::read(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn gnome_draws_the_frame_only_through_x11() {
        assert!(frames_only_x11("GNOME") && frames_only_x11("ubuntu:GNOME"));
        assert!(!frames_only_x11("KDE") && !frames_only_x11("Hyprland") && !frames_only_x11(""));
    }

    #[test]
    fn what_the_server_asks_is_understood() {
        assert_eq!(call(&[]), Call::Open(None));
        assert_eq!(call(&["--play", "yoru://watch/21/3"]), Call::Open(Some("yoru://watch/21/3".into())));
        assert_eq!(call(&["https://anilist.co/anime/21"]), Call::Open(Some("https://anilist.co/anime/21".into())));
        assert_eq!(call(&["--quit"]), Call::Quit { for_update: false });
        assert_eq!(call(&["--quit-for-update"]), Call::Quit { for_update: true });
        assert_eq!(call(&["--notify", "3,4"]), Call::Alerts(vec![3, 4]));
        assert_eq!(call(&["--notify"]), Call::Alerts(vec![]));
        assert_eq!(call(&["--version"]), Call::Version);
    }

    #[test]
    fn a_window_left_on_a_missing_screen_comes_back() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let at = |x: f32, y: f32| Placed { x, y, width: 1000., height: 700., ..Placed::default() };
        assert!(at(100., 50.).is_seen(&[screen]));
        assert!(at(1800., 50.).is_seen(&[screen]));
        assert!(!at(1900., 50.).is_seen(&[screen]));
        assert!(!at(100., -300.).is_seen(&[screen]));
        assert!(!at(2500., 50.).is_seen(&[screen]));
        assert!(!Placed::default().is_seen(&[screen]));
    }

    #[test]
    fn a_broken_file_is_a_first_start() {
        let folder = std::env::temp_dir().join(format!("yoru-start-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("window.json"), "{\"x\":").unwrap();
        assert_eq!(read_place(&folder), Placed::default());
        assert_eq!(read_place(&folder).tabs_back(), Keep::Pinned);
        let placed = Placed { updating: true, maximized: true, x: 4., y: 5., width: 900., height: 600. };
        assert_eq!(placed.tabs_back(), Keep::All);
        write(&folder, &Desk::default().save(), placed).unwrap();
        assert_eq!(read_place(&folder), placed);
        assert_eq!(Desk::load(&folder.join("tabs.json"), Keep::All).1, tabs::Health::Fine);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
