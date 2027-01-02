use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::Post;
use super::playing::Press;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Free,
    Upright,
    Sideways,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Page,
    Upright,
    Sideways,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Near {
    Asking,
    Yes,
    No,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playing {
    pub open: bool,
    pub playing: bool,
    pub elsewhere: bool,
    pub at: f64,
    pub length: f64,
    pub speed: f64,
    pub title: String,
    pub show: String,
    pub next: bool,
    pub previous: bool,
    pub cover: Option<Arc<[u8]>>,
}

pub struct Shell {
    pub turn: fn(Turn),
    pub turns: fn() -> bool,
    pub scene: fn(Scene),
    pub shape: fn(u32, u32),
    pub float: fn(),
    pub awake: fn(bool),
    pub playing: fn(&Playing),
    pub brighter: fn(f32) -> f32,
    pub louder: fn(f32) -> f32,
    pub near: fn() -> Near,
    pub again: fn(),
    pub alerts: fn() -> bool,
    pub alerts_blocked: fn() -> bool,
    pub alert_settings: fn(),
    pub app_settings: fn(),
    pub alert: fn(&Alert),
    pub unalert: fn(&str),
    pub push: fn(&str),
    pub hand_over: fn(bool, &str, &str),
    pub save: fn(&Path),
    pub serve: fn(),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Alert {
    pub tag: String,
    pub title: String,
    pub body: String,
    pub link: String,
    pub picture: String,
}

static SHELL: OnceLock<Shell> = OnceLock::new();
static SCENE: Mutex<Scene> = Mutex::new(Scene::Page);
static SHAPE: Mutex<(u32, u32)> = Mutex::new((0, 0));
static SMALL: AtomicBool = AtomicBool::new(false);
static PRESSES: Mutex<Option<Post<Press>>> = Mutex::new(None);
static MOBILE: Mutex<Option<bool>> = Mutex::new(None);

pub fn set_mobile(mobile: bool) {
    changed(&MOBILE, Some(mobile));
}

pub fn on_mobile() -> Option<bool> {
    *MOBILE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set(shell: Shell) {
    let _ = SHELL.set(shell);
}

pub fn get() -> Option<&'static Shell> {
    SHELL.get()
}

fn changed<T: PartialEq>(kept: &Mutex<T>, now: T) -> bool {
    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
    let changed = *kept != now;
    *kept = now;
    changed
}

pub fn turn(turn: Turn) {
    if let Some(shell) = get() {
        (shell.turn)(turn);
    }
}

pub fn turns() -> bool {
    get().is_some_and(|shell| (shell.turns)())
}

pub fn scene(scene: Scene) {
    if let Some(shell) = get().filter(|_| changed(&SCENE, scene)) {
        (shell.scene)(scene);
    }
}

pub fn shape(wide: u32, tall: u32) {
    if let Some(shell) = get().filter(|_| wide > 0 && tall > 0 && changed(&SHAPE, (wide, tall))) {
        (shell.shape)(wide, tall);
    }
}

pub fn set_small(small: bool) {
    SMALL.store(small, Ordering::Relaxed);
}

pub fn is_small() -> bool {
    SMALL.load(Ordering::Relaxed)
}

pub fn float() -> bool {
    get().inspect(|shell| (shell.float)()).is_some()
}

pub fn brighter(by: f32) -> Option<f32> {
    get().map(|shell| (shell.brighter)(by))
}

pub fn louder(by: f32) -> Option<f32> {
    get().map(|shell| (shell.louder)(by))
}

pub fn near() -> Near {
    get().map_or(Near::Yes, |shell| (shell.near)())
}

pub fn again() {
    if let Some(shell) = get() {
        (shell.again)();
    }
}

pub fn play_elsewhere(link: &str, title: &str) {
    if let Some(shell) = get() {
        (shell.hand_over)(true, link, title);
    }
}

pub fn save(path: &Path) -> bool {
    get().inspect(|shell| (shell.save)(path)).is_some()
}

pub fn share(link: &str, title: &str) {
    if let Some(shell) = get() {
        (shell.hand_over)(false, link, title);
    }
}

pub fn hear(presses: Option<Post<Press>>) {
    *PRESSES.lock().unwrap_or_else(PoisonError::into_inner) = presses;
}

pub fn press(press: Press) -> bool {
    PRESSES.lock().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(|post| post.send(press))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_news_reach_the_shell() {
        let kept = Mutex::new((0, 0));
        assert!(changed(&kept, (16, 9)));
        assert!(!changed(&kept, (16, 9)));
        assert!(changed(&kept, (4, 3)));
    }

    #[test]
    fn a_press_without_a_player_is_lost_quietly() {
        assert!(!press(Press::Play));
        let (post, mut news) = super::super::post();
        hear(Some(post));
        assert!(press(Press::Seek(4.)));
        assert_eq!(news.try_recv().ok(), Some(Press::Seek(4.)));
        hear(None);
        assert!(!press(Press::Play));
    }
}
