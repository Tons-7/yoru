use std::ffi::CString;
use std::ptr::{NonNull, null_mut};
use std::time::{Duration, Instant};

use log::{info, warn};
use ndk::hardware_buffer_format::HardwareBufferFormat;
use ndk::media::media_format::MediaFormat;
use ndk::native_window::{ChangeFrameRateStrategy, FrameRateCompatibility, NativeWindow};
use ndk_sys as sys;

use super::av::Fed;
use super::own::{Own, Shot, Wall};
use super::paint::Canvas;
use super::phone::{Codec, Phone, Taken};
use super::rules::{self, Area, FilmShape, Light};

const AHEAD_US: i64 = 10_000_000;
const REALTIME: i32 = 0;
const STANDARD_709: i32 = 1;
const STANDARD_2020: i32 = 6;
const TRANSFER_SDR: i32 = 3;
const TRANSFER_PQ: i32 = 6;
const TRANSFER_HLG: i32 = 7;
const RANGE_FULL: i32 = 1;
const RANGE_LIMITED: i32 = 2;
const PIXEL: usize = 4;
const EARLY: Duration = Duration::from_millis(8);

pub struct Android;

pub struct Hardware {
    codec: NonNull<sys::AMediaCodec>,
    over: bool,
}

fn done(what: &str, status: sys::media_status_t) -> Result<(), String> {
    if status == sys::media_status_t::AMEDIA_OK { Ok(()) } else { Err(format!("{what} gave {}", status.0)) }
}

fn now_ns() -> i64 {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec * 1_000_000_000 + now.tv_nsec
}

fn format(film: &FilmShape) -> MediaFormat {
    let mut format = MediaFormat::new();
    format.set_str("mime", film.kind.mime());
    format.set_i32("width", film.size.0 as i32);
    format.set_i32("height", film.size.1 as i32);
    format.set_i32("max-input-size", film.largest_packet());
    format.set_i32("priority", REALTIME);
    format.set_i32("color-standard", if film.bt2020 { STANDARD_2020 } else { STANDARD_709 });
    format.set_i32("color-range", if film.full_range { RANGE_FULL } else { RANGE_LIMITED });
    let transfer = match film.light {
        Light::Plain => TRANSFER_SDR,
        Light::Pq => TRANSFER_PQ,
        Light::Hlg => TRANSFER_HLG,
    };
    format.set_i32("color-transfer", transfer);
    if film.rate > 0. {
        format.set_f32("frame-rate", film.rate as f32);
    }
    for (index, part) in rules::setup_parts(film.kind, &film.setup).iter().enumerate() {
        format.set_buffer(&format!("csd-{index}"), part);
    }
    format
}

pub enum Maker {
    Phone(Hardware),
    Own(Own),
}

struct Glass {
    window: NativeWindow,
    broken: bool,
}

impl Wall for Glass {
    fn hang(&mut self, shot: &Shot, at: Instant) {
        let drawn = on_glass(&self.window, None, |pixels, stride, size, _| {
            let drawn = shot.draw(pixels, stride, size);
            std::thread::sleep(at.saturating_duration_since(Instant::now()).saturating_sub(EARLY));
            drawn
        });
        if drawn != Some(true) && !self.broken {
            self.broken = true;
            warn!("a picture could not be shown");
        }
    }
}

fn own(film: &FilmShape, window: &NativeWindow) -> Result<Maker, String> {
    let (width, height) = (film.size.0 as i32, film.size.1 as i32);
    window
        .set_buffers_geometry(width, height, Some(HardwareBufferFormat::R8G8B8X8_UNORM))
        .map_err(|error| format!("The picture has no room: {error}"))?;
    match_rate(film, window);
    let made = Own::open(film, Glass { window: window.clone(), broken: false })?;
    info!("our own decoder runs for {} {width}x{height}", film.name());
    Ok(Maker::Own(made))
}

impl Codec for Maker {
    type Window = NativeWindow;

    fn open(film: &FilmShape, window: &NativeWindow, asked: bool) -> Result<Self, String> {
        if asked {
            return own(film, window);
        }
        match Hardware::open(film, window) {
            Ok(hardware) => Ok(Self::Phone(hardware)),
            Err(why) if film.can_be_own() => {
                warn!("{why} Trying our own decoder.");
                own(film, window)
            }
            Err(why) => Err(why),
        }
    }

    fn feed(&mut self, fed: &Fed) -> Result<bool, String> {
        match self {
            Self::Phone(hardware) => hardware.feed(fed),
            Self::Own(own) => own.feed(fed),
        }
    }

    fn finish(&mut self) -> Result<bool, String> {
        match self {
            Self::Phone(hardware) => hardware.finish(),
            Self::Own(own) => own.finish(),
        }
    }

    fn take(&mut self, most: Duration) -> Result<Taken, String> {
        match self {
            Self::Phone(hardware) => hardware.take(most),
            Self::Own(own) => own.take(),
        }
    }

    fn show(&mut self, picture: usize, after: f64) -> Result<(), String> {
        match self {
            Self::Phone(hardware) => hardware.show(picture, after),
            Self::Own(own) => own.show(picture, after),
        }
    }

    fn skip(&mut self, picture: usize) -> Result<(), String> {
        match self {
            Self::Phone(hardware) => hardware.skip(picture),
            Self::Own(own) => own.skip(picture),
        }
    }

    fn flush(&mut self) -> Result<(), String> {
        match self {
            Self::Phone(hardware) => hardware.flush(),
            Self::Own(own) => own.flush(),
        }
    }
}

fn match_rate(film: &FilmShape, window: &NativeWindow) {
    if film.rate <= 0. {
        return;
    }
    let matched = window.set_frame_rate_with_change_strategy(
        film.rate as f32,
        FrameRateCompatibility::FixedSource,
        ChangeFrameRateStrategy::OnlyIfSeamless,
    );
    if let Err(error) = matched {
        warn!("the screen keeps its own rate: {error}");
    }
}

impl Hardware {
    fn open(film: &FilmShape, window: &NativeWindow) -> Result<Self, String> {
        let missing = || format!("This phone has no decoder for {} video.", film.name());
        let mime = CString::new(film.kind.mime()).map_err(|_| missing())?;
        let codec = NonNull::new(unsafe { sys::AMediaCodec_createDecoderByType(mime.as_ptr()) }).ok_or_else(missing)?;
        let hardware = Self { codec, over: false };
        let format = format(film);
        let set = unsafe {
            sys::AMediaCodec_configure(codec.as_ptr(), format.as_ptr(), window.ptr().as_ptr(), null_mut(), 0)
        };
        let started =
            done("configure", set).and_then(|()| done("start", unsafe { sys::AMediaCodec_start(codec.as_ptr()) }));
        if let Err(why) = started {
            warn!("{why}, {format}");
            return Err(format!("This phone can't play this {} video.", film.name()));
        }
        match_rate(film, window);
        info!("the decoder runs, {format}");
        Ok(hardware)
    }

    fn feed(&mut self, fed: &Fed) -> Result<bool, String> {
        let Some(index) = self.empty_buffer()? else { return Ok(false) };
        let mut room = 0;
        let buffer = unsafe { sys::AMediaCodec_getInputBuffer(self.codec.as_ptr(), index, &mut room) };
        let fits = !buffer.is_null() && fed.bytes.len() <= room;
        if fits {
            unsafe { std::ptr::copy_nonoverlapping(fed.bytes.as_ptr(), buffer, fed.bytes.len()) };
        } else {
            warn!("a packet of {} bytes doesn't fit in {room}", fed.bytes.len());
        }
        let at = ((fed.at * 1e6).round() as i64 + AHEAD_US).max(0) as u64;
        self.fill(index, if fits { fed.bytes.len() } else { 0 }, at, 0)?;
        Ok(true)
    }

    fn finish(&mut self) -> Result<bool, String> {
        let Some(index) = self.empty_buffer()? else { return Ok(false) };
        self.fill(index, 0, 0, sys::AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM)?;
        Ok(true)
    }

    fn take(&mut self, most: Duration) -> Result<Taken, String> {
        if self.over {
            return Ok(Taken::End);
        }
        let mut about = sys::AMediaCodecBufferInfo { offset: 0, size: 0, presentationTimeUs: 0, flags: 0 };
        let wait = most.as_micros().min(1_000_000) as i64;
        let index = unsafe { sys::AMediaCodec_dequeueOutputBuffer(self.codec.as_ptr(), &mut about, wait) };
        if index < 0 {
            let calm = [
                sys::AMEDIACODEC_INFO_TRY_AGAIN_LATER,
                sys::AMEDIACODEC_INFO_OUTPUT_FORMAT_CHANGED,
                sys::AMEDIACODEC_INFO_OUTPUT_BUFFERS_CHANGED,
            ];
            let calm = calm.iter().any(|code| *code as isize == index);
            return if calm { Ok(Taken::Nothing) } else { Err(format!("output gave {index}")) };
        }
        let id = index as usize;
        self.over = about.flags & sys::AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM != 0;
        if self.over && about.size == 0 {
            self.skip(id)?;
            return Ok(Taken::End);
        }
        Ok(Taken::Picture { id, at: (about.presentationTimeUs - AHEAD_US) as f64 / 1e6 })
    }

    fn show(&mut self, picture: usize, after: f64) -> Result<(), String> {
        let at = now_ns() + (after * 1e9) as i64;
        done("show", unsafe { sys::AMediaCodec_releaseOutputBufferAtTime(self.codec.as_ptr(), picture, at) })
    }

    fn skip(&mut self, picture: usize) -> Result<(), String> {
        done("skip", unsafe { sys::AMediaCodec_releaseOutputBuffer(self.codec.as_ptr(), picture, false) })
    }

    fn flush(&mut self) -> Result<(), String> {
        self.over = false;
        done("flush", unsafe { sys::AMediaCodec_flush(self.codec.as_ptr()) })
    }

    fn empty_buffer(&mut self) -> Result<Option<usize>, String> {
        let index = unsafe { sys::AMediaCodec_dequeueInputBuffer(self.codec.as_ptr(), 0) };
        if index >= 0 {
            Ok(Some(index as usize))
        } else if index == sys::AMEDIACODEC_INFO_TRY_AGAIN_LATER as isize {
            Ok(None)
        } else {
            Err(format!("input gave {index}"))
        }
    }

    fn fill(&mut self, index: usize, size: usize, at: u64, flags: u32) -> Result<(), String> {
        done("fill", unsafe { sys::AMediaCodec_queueInputBuffer(self.codec.as_ptr(), index, 0, size, at, flags) })
    }
}

impl Drop for Hardware {
    fn drop(&mut self) {
        unsafe {
            sys::AMediaCodec_stop(self.codec.as_ptr());
            sys::AMediaCodec_delete(self.codec.as_ptr());
        }
    }
}

impl Phone for Android {
    type Window = NativeWindow;
    type Codec = Maker;

    fn shape(width: u32, height: u32) {
        crate::shape(width, height);
    }

    fn changed() {
        crate::ask_frame();
    }

    fn canvas(window: &NativeWindow) -> (u32, u32) {
        let side = |side: i32| side.max(0) as u32;
        let own = (side(window.width()), side(window.height()));
        let size = rules::canvas(own);
        let (width, height) = if size == own { (0, 0) } else { (size.0 as i32, size.1 as i32) };
        match window.set_buffers_geometry(width, height, Some(HardwareBufferFormat::R8G8B8A8_UNORM)) {
            Ok(()) => size,
            Err(error) => {
                warn!("no room for subtitles: {error}");
                (0, 0)
            }
        }
    }

    fn paint(window: &NativeWindow, dirty: Area, draw: &mut dyn FnMut(&mut Canvas, Area)) -> bool {
        on_glass(window, Some(dirty), |pixels, stride, (width, height), area| {
            draw(&mut Canvas { pixels, stride, width, height }, area)
        })
        .is_some()
    }
}

fn on_glass<T: Default>(
    window: &NativeWindow,
    dirty: Option<Area>,
    draw: impl FnOnce(&mut [u8], usize, (u32, u32), Area) -> T,
) -> Option<T> {
    let window = window.ptr().as_ptr();
    let mut area =
        dirty.map(|dirty| sys::ARect { left: dirty.left, top: dirty.top, right: dirty.right, bottom: dirty.bottom });
    let wanted = area.as_mut().map_or(null_mut(), |area| area as *mut sys::ARect);
    let mut buffer: sys::ANativeWindow_Buffer = unsafe { std::mem::zeroed() };
    if unsafe { sys::ANativeWindow_lock(window, &mut buffer, wanted) } != 0 {
        return None;
    }
    let side = |side: i32| side.max(0) as usize;
    let (stride, height) = (side(buffer.stride), side(buffer.height));
    let size = (side(buffer.width) as u32, height as u32);
    let mut drawn = T::default();
    if !buffer.bits.is_null() && stride > 0 && height > 0 {
        let pixels = unsafe { std::slice::from_raw_parts_mut(buffer.bits.cast(), stride * height * PIXEL) };
        let area = area.map_or(Area::new(0, 0, size.0, size.1), |area| Area {
            left: area.left,
            top: area.top,
            right: area.right,
            bottom: area.bottom,
        });
        drawn = draw(pixels, stride, size, area);
    }
    (unsafe { sys::ANativeWindow_unlockAndPost(window) } == 0).then_some(drawn)
}
