use std::sync::{Mutex, MutexGuard, PoisonError};

use ndk::native_window::NativeWindow;

#[cfg(feature = "film")]
mod av;
#[cfg(feature = "film")]
#[allow(dead_code)]
#[path = "../../../desktop/src/video/choose.rs"]
mod choose;
#[cfg(feature = "film")]
#[path = "../../../desktop/src/video/clock.rs"]
mod clock;
#[cfg(feature = "film")]
mod engine;
#[cfg(feature = "film")]
mod hardware;
#[cfg(feature = "film")]
mod letters;
#[cfg(feature = "film")]
mod own;
#[cfg(feature = "film")]
mod paint;
#[cfg(not(feature = "film"))]
mod pattern;
#[cfg(feature = "film")]
mod phone;
#[cfg(feature = "film")]
#[allow(dead_code)]
#[path = "../../../desktop/src/video/piece.rs"]
mod piece;
#[cfg(not(feature = "film"))]
mod pretend;
#[cfg(feature = "film")]
mod rules;
#[cfg(feature = "film")]
#[allow(dead_code)]
#[path = "../../../desktop/src/video/sound.rs"]
mod sound;
#[cfg(feature = "film")]
#[allow(dead_code)]
#[path = "../../../desktop/src/video/titles.rs"]
mod titles;
#[cfg(feature = "film")]
#[path = "../../../desktop/src/video/tones.rs"]
mod tones;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub open: bool,
    pub playing: bool,
    pub waiting: bool,
    pub at_ms: i64,
    pub length_ms: i64,
    pub late: u64,
    pub dropped: u64,
    pub title: String,
    pub trouble: Option<String>,
}

#[cfg(feature = "film")]
type Playing = engine::Film<hardware::Android>;
#[cfg(not(feature = "film"))]
type Playing = pretend::Pretend;

struct Room {
    film: Option<NativeWindow>,
    titles: Option<NativeWindow>,
    playing: Option<Playing>,
}

static ROOM: Mutex<Room> = Mutex::new(Room { film: None, titles: None, playing: None });

fn room() -> MutexGuard<'static, Room> {
    ROOM.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(not(feature = "film"))]
fn paint(window: &NativeWindow, colour: impl Fn(usize, usize, usize, usize) -> [u8; 4]) -> std::io::Result<()> {
    use ndk::hardware_buffer_format::HardwareBufferFormat;

    window.set_buffers_geometry(0, 0, Some(HardwareBufferFormat::R8G8B8A8_UNORM))?;
    let mut glass = window.lock(None)?;
    let (width, height) = (glass.width(), glass.height());
    for (y, line) in glass.lines().into_iter().flatten().enumerate() {
        for (x, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *pixel = colour(x, y, width, height).map(std::mem::MaybeUninit::new);
        }
    }
    Ok(())
}

#[cfg(not(feature = "film"))]
fn show_film(room: &Room) {
    let Some(window) = &room.film else { return };
    let open = room.playing.is_some();
    let done =
        paint(window, |x, y, width, height| if open { pattern::film(x, y, width, height) } else { pattern::BLACK });
    match done {
        Ok(()) => log::info!("stand-in film painted, open {open}"),
        Err(error) => log::error!("the stand-in film can't be painted: {error}"),
    }
}

#[cfg(not(feature = "film"))]
fn show_titles(room: &Room) {
    let Some(window) = &room.titles else { return };
    let open = room.playing.is_some();
    let done =
        paint(window, |x, y, width, height| if open { pattern::titles(x, y, width, height) } else { pattern::CLEAR });
    match done {
        Ok(()) => log::info!("stand-in titles painted, open {open}"),
        Err(error) => log::error!("the stand-in titles can't be painted: {error}"),
    }
}

pub fn set_film(window: Option<NativeWindow>) {
    let mut room = room();
    room.film = window;
    #[cfg(feature = "film")]
    if let Some(playing) = &room.playing {
        playing.set_film(room.film.clone());
    }
    #[cfg(not(feature = "film"))]
    show_film(&room);
}

pub fn set_titles(window: Option<NativeWindow>) {
    let mut room = room();
    room.titles = window;
    #[cfg(feature = "film")]
    if let Some(playing) = &room.playing {
        playing.set_titles(room.titles.clone());
    }
    #[cfg(not(feature = "film"))]
    show_titles(&room);
}

#[cfg(feature = "film")]
pub fn close() {
    let playing = room().playing.take();
    drop(playing);
}

#[cfg(not(feature = "film"))]
pub fn close() {
    let mut room = room();
    if room.playing.take().is_some() {
        show_film(&room);
        show_titles(&room);
    }
}

#[cfg(feature = "film")]
pub fn open(address: String, pass: String, again: impl Fn() -> Option<(String, String)> + Send + 'static) {
    close();
    let mut room = room();
    let again = move || again().map(|(address, pass)| engine::Place { address, pass });
    let source = engine::Source { place: engine::Place { address, pass }, again: Box::new(again) };
    room.playing = Some(Playing::open(source, room.film.clone(), room.titles.clone()));
}

#[cfg(feature = "film")]
pub fn play(on: bool) {
    if let Some(playing) = &room().playing {
        playing.play(on);
    }
}

#[cfg(feature = "film")]
pub fn seek(ms: i64) {
    if let Some(playing) = &room().playing {
        playing.seek(ms);
    }
}

#[cfg(feature = "film")]
pub fn rest(on: bool) {
    if let Some(playing) = &room().playing {
        playing.rest(on);
    }
}

#[cfg(not(feature = "film"))]
pub fn rest(_: bool) {}

#[cfg(feature = "film")]
pub fn state() -> State {
    room().playing.as_ref().map_or_else(State::default, Playing::state)
}

#[cfg(not(feature = "film"))]
pub fn open(address: String, _: String, _: impl Fn() -> Option<(String, String)> + Send + 'static) {
    let mut room = room();
    room.playing = Some(Playing::open(&address, std::time::Instant::now()));
    show_film(&room);
    show_titles(&room);
    drop(room);
    crate::shape(pattern::SHAPE.0, pattern::SHAPE.1);
}

#[cfg(not(feature = "film"))]
pub fn play(on: bool) {
    if let Some(playing) = &mut room().playing {
        playing.play(on, std::time::Instant::now());
    }
}

#[cfg(not(feature = "film"))]
pub fn seek(ms: i64) {
    if let Some(playing) = &mut room().playing {
        playing.seek(ms, std::time::Instant::now());
    }
}

#[cfg(not(feature = "film"))]
pub fn state() -> State {
    room().playing.as_ref().map_or_else(State::default, |playing| playing.state(std::time::Instant::now()))
}
