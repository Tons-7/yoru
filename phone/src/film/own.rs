use std::collections::{HashMap, VecDeque};
use std::ffi::{c_int, c_void};
use std::ptr::{NonNull, null, null_mut};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{Builder, JoinHandle, available_parallelism};
use std::time::{Duration, Instant};

use super::av::Fed;
use super::phone::Taken;
use super::rules::{FilmShape, Kind};

const OK: c_int = 0;
const WAIT: c_int = 1;
const END: c_int = 2;
const FEWEST_THREADS: usize = 2;
const MOST_THREADS: usize = 8;
const MOST_READY: usize = 8;
const MOST_READY_LARGE: usize = 3;
const LARGE: u64 = 1920 * 1200;
const PIXEL: usize = 4;

#[repr(C)]
struct RawPaper {
    pixels: *mut u8,
    stride: i32,
    width: i32,
    height: i32,
}

#[repr(C)]
struct RawSight {
    kind: i32,
    tag: u32,
    width: i32,
    height: i32,
    setup: *const u8,
    size: i32,
    threads: i32,
}

unsafe extern "C" {
    fn yp_eyes_new(sight: *const RawSight) -> *mut c_void;
    fn yp_eyes_free(eyes: *mut c_void);
    fn yp_eyes_flush(eyes: *mut c_void);
    fn yp_eyes_send(eyes: *mut c_void, bytes: *const u8, size: i32, at_us: i64, stamped: i32) -> c_int;
    fn yp_eyes_take(eyes: *mut c_void, out: *mut *mut c_void, at_us: *mut i64) -> c_int;
    fn yp_draw(frame: *const c_void, paper: *const RawPaper) -> c_int;
    fn yv_frame_free(frame: *mut c_void);
}

pub struct Shot(NonNull<c_void>);

unsafe impl Send for Shot {}

impl Shot {
    pub fn draw(&self, pixels: &mut [u8], stride: usize, size: (u32, u32)) -> bool {
        let fits = size.0 as usize <= stride && pixels.len() >= stride * size.1 as usize * PIXEL;
        let paper = RawPaper {
            pixels: pixels.as_mut_ptr(),
            stride: (stride * PIXEL) as i32,
            width: size.0 as i32,
            height: size.1 as i32,
        };
        fits && unsafe { yp_draw(self.0.as_ptr(), &paper) } == OK
    }
}

impl Drop for Shot {
    fn drop(&mut self) {
        unsafe { yv_frame_free(self.0.as_ptr()) }
    }
}

pub trait Wall: Send + 'static {
    fn hang(&mut self, shot: &Shot, at: Instant);
}

struct Eyes(NonNull<c_void>);

unsafe impl Send for Eyes {}

impl Drop for Eyes {
    fn drop(&mut self) {
        unsafe { yp_eyes_free(self.0.as_ptr()) }
    }
}

pub struct Own {
    eyes: Eyes,
    ready: VecDeque<(Shot, f64)>,
    out: HashMap<usize, Shot>,
    next: usize,
    most: usize,
    over: bool,
    wall: Option<Sender<(Shot, Instant)>>,
    hands: Option<JoinHandle<()>>,
}

fn number(kind: Kind) -> i32 {
    match kind {
        Kind::Other => 0,
        Kind::H264 => 1,
        Kind::Hevc => 2,
        Kind::Av1 => 3,
        Kind::Vp9 => 4,
        Kind::Older(number) => number,
    }
}

fn hang_all(mut wall: impl Wall, shots: Receiver<(Shot, Instant)>) {
    for (shot, at) in shots {
        wall.hang(&shot, at);
    }
}

impl Own {
    pub fn open(film: &FilmShape, wall: impl Wall) -> Result<Self, String> {
        let missing = || format!("Yoru has no decoder for {} video.", film.name());
        let threads = available_parallelism().map_or(FEWEST_THREADS, |all| all.get());
        let threads = threads.clamp(FEWEST_THREADS, MOST_THREADS) as i32;
        let sight = RawSight {
            kind: number(film.kind),
            tag: film.tag,
            width: film.size.0 as i32,
            height: film.size.1 as i32,
            setup: if film.setup.is_empty() { null() } else { film.setup.as_ptr() },
            size: film.setup.len() as i32,
            threads,
        };
        let raw = unsafe { yp_eyes_new(&sight) };
        let eyes = Eyes(NonNull::new(raw).ok_or_else(missing)?);
        let (sender, shots) = channel();
        let hands = Builder::new().name("film-hands".into()).spawn(move || hang_all(wall, shots));
        let large = film.size.0 as u64 * film.size.1 as u64 > LARGE;
        Ok(Self {
            eyes,
            ready: VecDeque::new(),
            out: HashMap::new(),
            next: 0,
            most: if large { MOST_READY_LARGE } else { MOST_READY },
            over: false,
            wall: Some(sender),
            hands: Some(hands.map_err(|error| format!("The player didn't start: {error}"))?),
        })
    }

    fn collect(&mut self) {
        while self.ready.len() < self.most && !self.over {
            let (mut raw, mut at) = (null_mut(), 0);
            match unsafe { yp_eyes_take(self.eyes.0.as_ptr(), &mut raw, &mut at) } {
                OK => self.ready.extend(NonNull::new(raw).map(|raw| (Shot(raw), at as f64 / 1e6))),
                END => self.over = true,
                _ => return,
            }
        }
    }

    pub fn feed(&mut self, fed: &Fed) -> Result<bool, String> {
        self.collect();
        if self.ready.len() >= self.most {
            return Ok(false);
        }
        let at = (fed.at * 1e6).round() as i64;
        let (bytes, size, stamped) = (fed.bytes.as_ptr(), fed.bytes.len() as i32, i32::from(fed.stamped));
        let sent = unsafe { yp_eyes_send(self.eyes.0.as_ptr(), bytes, size, at, stamped) };
        self.collect();
        match sent {
            OK => Ok(true),
            WAIT => Ok(false),
            _ => Err("the decoder is out of memory".into()),
        }
    }

    pub fn finish(&mut self) -> Result<bool, String> {
        self.collect();
        Ok(unsafe { yp_eyes_send(self.eyes.0.as_ptr(), null(), 0, 0, 1) } != WAIT)
    }

    pub fn take(&mut self) -> Result<Taken, String> {
        self.collect();
        let Some((shot, at)) = self.ready.pop_front() else {
            return Ok(if self.over { Taken::End } else { Taken::Nothing });
        };
        self.next += 1;
        self.out.insert(self.next, shot);
        Ok(Taken::Picture { id: self.next, at })
    }

    pub fn show(&mut self, picture: usize, after: f64) -> Result<(), String> {
        let Some(shot) = self.out.remove(&picture) else { return Ok(()) };
        let at = Instant::now() + Duration::from_secs_f64(after.max(0.));
        let sent = self.wall.as_ref().is_some_and(|wall| wall.send((shot, at)).is_ok());
        if sent { Ok(()) } else { Err("the pictures can't be shown".into()) }
    }

    pub fn skip(&mut self, picture: usize) -> Result<(), String> {
        self.out.remove(&picture);
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), String> {
        self.ready.clear();
        self.out.clear();
        self.over = false;
        unsafe { yp_eyes_flush(self.eyes.0.as_ptr()) }
        Ok(())
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        self.wall = None;
        if let Some(hands) = self.hands.take() {
            let _ = hands.join();
        }
    }
}
