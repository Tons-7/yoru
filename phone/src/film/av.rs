use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::mem::offset_of;
use std::ptr::{NonNull, null, null_mut};
use std::sync::Arc;
use std::sync::atomic::AtomicI32;

use anyhow::{Result, anyhow, bail, ensure};

use super::rules::{FilmShape, Kind as Format, Light};

const OK: c_int = 0;
const WAIT: c_int = 1;
const END: c_int = 2;
const WORDS: usize = 256;
const ONE_FONT: usize = 64 << 20;
const ALL_FONTS: usize = 256 << 20;
const UNTIMED: f64 = 5.;
const FONT_TYPES: [&str; 6] = [
    "font/",
    "application/font-",
    "application/x-font",
    "application/x-truetype-font",
    "application/x-opentype-font",
    "application/vnd.ms-opentype",
];
const PLAIN_TYPES: [&str; 5] =
    ["", "application/octet-stream", "application/x-octet-stream", "application/binary", "binary/octet-stream"];
const FONT_ENDINGS: [&str; 4] = [".ttf", ".otf", ".ttc", ".otc"];

#[repr(C)]
struct RawStream {
    kind: i32,
    width: i32,
    height: i32,
    channels: i32,
    chosen: i32,
    forced: i32,
    rate: f64,
    codec: [c_char; 32],
    language: [c_char; 16],
    title: [c_char; 128],
}

#[repr(C)]
struct RawFile {
    name: *const c_char,
    kind: *const c_char,
    bytes: *const u8,
    size: i32,
}

#[repr(C)]
struct RawScript {
    header: *const u8,
    size: i32,
    own_order: i32,
    pictures: i32,
}

#[repr(C)]
struct RawShown {
    at: f64,
    lasts: f64,
    width: i32,
    height: i32,
    parts: i32,
}

#[repr(C)]
struct RawPart {
    text: *const c_char,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[repr(C)]
struct RawShape {
    kind: i32,
    width: i32,
    height: i32,
    shown_width: i32,
    shown_height: i32,
    depth: i32,
    subsampled: i32,
    dolby_only: i32,
    bt2020: i32,
    transfer: i32,
    full_range: i32,
    tag: u32,
    rate: f64,
}

#[repr(C)]
struct RawPiece {
    bytes: *const u8,
    size: i32,
    key: i16,
    stamped: i16,
    at: f64,
}

const _: () = {
    assert!(size_of::<RawStream>() == 208);
    assert!(offset_of!(RawStream, kind) == 0);
    assert!(offset_of!(RawStream, width) == 4);
    assert!(offset_of!(RawStream, height) == 8);
    assert!(offset_of!(RawStream, channels) == 12);
    assert!(offset_of!(RawStream, chosen) == 16);
    assert!(offset_of!(RawStream, forced) == 20);
    assert!(offset_of!(RawStream, rate) == 24);
    assert!(offset_of!(RawStream, codec) == 32);
    assert!(offset_of!(RawStream, language) == 64);
    assert!(offset_of!(RawStream, title) == 80);

    assert!(size_of::<RawFile>() == 32);
    assert!(offset_of!(RawFile, name) == 0);
    assert!(offset_of!(RawFile, kind) == 8);
    assert!(offset_of!(RawFile, bytes) == 16);
    assert!(offset_of!(RawFile, size) == 24);

    assert!(size_of::<RawScript>() == 24);
    assert!(offset_of!(RawScript, header) == 0);
    assert!(offset_of!(RawScript, size) == 8);
    assert!(offset_of!(RawScript, own_order) == 12);
    assert!(offset_of!(RawScript, pictures) == 16);

    assert!(size_of::<RawShown>() == 32);
    assert!(offset_of!(RawShown, at) == 0);
    assert!(offset_of!(RawShown, lasts) == 8);
    assert!(offset_of!(RawShown, width) == 16);
    assert!(offset_of!(RawShown, height) == 20);
    assert!(offset_of!(RawShown, parts) == 24);

    assert!(size_of::<RawPart>() == 24);
    assert!(offset_of!(RawPart, text) == 0);
    assert!(offset_of!(RawPart, x) == 8);
    assert!(offset_of!(RawPart, y) == 12);
    assert!(offset_of!(RawPart, width) == 16);
    assert!(offset_of!(RawPart, height) == 20);

    assert!(size_of::<RawShape>() == 56);
    assert!(offset_of!(RawShape, kind) == 0);
    assert!(offset_of!(RawShape, width) == 4);
    assert!(offset_of!(RawShape, height) == 8);
    assert!(offset_of!(RawShape, shown_width) == 12);
    assert!(offset_of!(RawShape, shown_height) == 16);
    assert!(offset_of!(RawShape, depth) == 20);
    assert!(offset_of!(RawShape, subsampled) == 24);
    assert!(offset_of!(RawShape, dolby_only) == 28);
    assert!(offset_of!(RawShape, bt2020) == 32);
    assert!(offset_of!(RawShape, transfer) == 36);
    assert!(offset_of!(RawShape, full_range) == 40);
    assert!(offset_of!(RawShape, tag) == 44);
    assert!(offset_of!(RawShape, rate) == 48);

    assert!(size_of::<RawPiece>() == 24);
    assert!(offset_of!(RawPiece, bytes) == 0);
    assert!(offset_of!(RawPiece, size) == 8);
    assert!(offset_of!(RawPiece, key) == 12);
    assert!(offset_of!(RawPiece, stamped) == 14);
    assert!(offset_of!(RawPiece, at) == 16);
};

unsafe extern "C" {
    fn yv_versions(codec: *mut i32, format: *mut i32, util: *mut i32) -> c_int;
    fn yv_open(
        out: *mut *mut c_void,
        url: *const c_char,
        headers: *const c_char,
        stop: *const AtomicI32,
        why: *mut c_char,
        room: c_int,
    ) -> c_int;
    fn yv_close(media: *mut c_void);
    fn yv_length(media: *const c_void) -> f64;
    fn yv_streams(media: *const c_void) -> c_int;
    fn yv_describe(media: *const c_void, index: c_int, out: *mut RawStream) -> c_int;
    fn yv_use(media: *mut c_void, index: c_int, wanted: c_int);
    fn yv_read(media: *mut c_void, out: *mut *mut c_void, stream: *mut c_int, why: *mut c_char, room: c_int) -> c_int;
    fn yv_seek(media: *mut c_void, seconds: f64, why: *mut c_char, room: c_int) -> c_int;
    fn yv_packet_free(packet: *mut c_void);
    fn yv_decoder_new(
        out: *mut *mut c_void,
        media: *mut c_void,
        stream: c_int,
        device: *mut c_void,
        why: *mut c_char,
        room: c_int,
    ) -> c_int;
    fn yv_decoder_free(decoder: *mut c_void);
    fn yv_send(decoder: *mut c_void, packet: *const c_void) -> c_int;
    fn yv_receive(decoder: *mut c_void, out: *mut *mut c_void) -> c_int;
    fn yv_flush(decoder: *mut c_void);
    fn yv_frame_at(decoder: *const c_void, frame: *const c_void) -> f64;
    fn yv_frame_free(frame: *mut c_void);
    fn yv_sound_new(rate: c_int) -> *mut c_void;
    fn yv_sound_free(sound: *mut c_void);
    fn yv_sound_clear(sound: *mut c_void);
    fn yv_sound_room(sound: *mut c_void, frame: *const c_void) -> c_int;
    fn yv_sound_wide(sound: *const c_void) -> c_int;
    fn yv_sound_convert(sound: *mut c_void, frame: *const c_void, out: *mut f32, room: c_int) -> c_int;
    fn yv_attached(media: *const c_void, index: c_int, out: *mut RawFile) -> c_int;
    fn yv_titles_new(
        out: *mut *mut c_void,
        media: *const c_void,
        stream: c_int,
        why: *mut c_char,
        room: c_int,
    ) -> c_int;
    fn yv_titles_free(titles: *mut c_void);
    fn yv_titles_script(titles: *const c_void, out: *mut RawScript);
    fn yv_titles_read(titles: *mut c_void, packet: *const c_void, out: *mut RawShown) -> c_int;
    fn yv_titles_part(titles: *const c_void, index: c_int, out: *mut RawPart) -> c_int;
    fn yv_titles_flush(titles: *mut c_void);
    fn yp_shape_of(media: *mut c_void, index: c_int, out: *mut RawShape) -> c_int;
    fn yp_name(media: *const c_void, out: *mut c_char, room: c_int) -> c_int;
    fn yp_feed_new(out: *mut *mut c_void, media: *const c_void, index: c_int, why: *mut c_char, room: c_int) -> c_int;
    fn yp_feed_free(feed: *mut c_void);
    fn yp_feed_flush(feed: *mut c_void);
    fn yp_feed_setup(feed: *const c_void, bytes: *mut *const u8, size: *mut i32);
    fn yp_feed_send(feed: *mut c_void, packet: *mut c_void) -> c_int;
    fn yp_feed_next(feed: *mut c_void, out: *mut RawPiece) -> c_int;
}

struct Words([c_char; WORDS]);

impl Words {
    fn new() -> Self {
        Self([0; WORDS])
    }

    fn text(&self) -> String {
        text(&self.0)
    }
}

fn text(from: &[c_char]) -> String {
    let bytes: Vec<u8> = from.iter().map(|letter| letter.to_ne_bytes()[0]).take_while(|letter| *letter != 0).collect();
    let cut = std::str::from_utf8(&bytes).err().filter(|error| error.error_len().is_none());
    String::from_utf8_lossy(&bytes[..cut.map_or(bytes.len(), |error| error.valid_up_to())]).into_owned()
}

unsafe fn words(from: *const c_char) -> String {
    if from.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(from) }.to_string_lossy().into_owned()
}

fn is_font(kind: &str, name: &str) -> bool {
    let (kind, name) = (kind.trim().to_ascii_lowercase(), name.trim().to_ascii_lowercase());
    FONT_TYPES.iter().any(|start| kind.starts_with(start))
        || (PLAIN_TYPES.contains(&kind.as_str()) && FONT_ENDINGS.iter().any(|end| name.ends_with(end)))
}

fn fits() -> bool {
    let (mut codec, mut format, mut util) = (0, 0, 0);
    unsafe { yv_versions(&mut codec, &mut format, &mut util) != 0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Other,
    Video,
    Sound,
    Subtitles,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct Track {
    pub index: i32,
    pub kind: Kind,
    pub size: (i32, i32),
    pub channels: i32,
    pub default: bool,
    pub forced: bool,
    pub rate: f64,
    pub codec: String,
    pub language: String,
    pub title: String,
}

pub enum Read {
    Packet(Packet, i32),
    Interrupted,
    End,
}

pub struct Media {
    raw: NonNull<c_void>,
    _stop: Arc<AtomicI32>,
}

unsafe impl Send for Media {}

impl Media {
    pub fn open(url: &str, pass: &str, stop: Arc<AtomicI32>) -> Result<Self> {
        ensure!(fits(), "FFmpeg is the wrong version");
        let (url, pass) = (CString::new(url)?, CString::new(pass)?);
        let mut why = Words::new();
        let mut raw = null_mut();
        let (stopper, reason) = (Arc::as_ptr(&stop), why.0.as_mut_ptr());
        let code = unsafe { yv_open(&mut raw, url.as_ptr(), pass.as_ptr(), stopper, reason, WORDS as c_int) };
        match NonNull::new(raw) {
            Some(raw) if code == OK => Ok(Self { raw, _stop: stop }),
            _ => bail!(why.text()),
        }
    }

    pub fn length(&self) -> f64 {
        unsafe { yv_length(self.raw.as_ptr()) }
    }

    pub fn name(&self) -> Option<String> {
        let mut name = Words::new();
        let found = unsafe { yp_name(self.raw.as_ptr(), name.0.as_mut_ptr(), WORDS as c_int) } == OK;
        found.then(|| name.text()).filter(|name| !name.trim().is_empty())
    }

    pub fn tracks(&self) -> Vec<Track> {
        let count = unsafe { yv_streams(self.raw.as_ptr()) };
        let track = |index| {
            let mut raw: RawStream = unsafe { std::mem::zeroed() };
            if unsafe { yv_describe(self.raw.as_ptr(), index, &mut raw) } != OK {
                return None;
            }
            let kind = match raw.kind {
                1 => Kind::Video,
                2 => Kind::Sound,
                3 => Kind::Subtitles,
                _ => Kind::Other,
            };
            Some(Track {
                index,
                kind,
                size: (raw.width, raw.height),
                channels: raw.channels,
                default: raw.chosen != 0,
                forced: raw.forced != 0,
                rate: raw.rate,
                codec: text(&raw.codec),
                language: text(&raw.language),
                title: text(&raw.title),
            })
        };
        (0..count).filter_map(track).collect()
    }

    pub fn shape(&mut self, track: i32) -> Result<FilmShape> {
        let mut raw: RawShape = unsafe { std::mem::zeroed() };
        ensure!(unsafe { yp_shape_of(self.raw.as_ptr(), track, &mut raw) } == OK, "no such track");
        let side = |side: i32| side.max(0) as u32;
        Ok(FilmShape {
            kind: match raw.kind {
                1 => Format::H264,
                2 => Format::Hevc,
                3 => Format::Av1,
                4 => Format::Vp9,
                older @ 16.. => Format::Older(older),
                _ => Format::Other,
            },
            tag: raw.tag,
            size: (side(raw.width), side(raw.height)),
            shown: (side(raw.shown_width), side(raw.shown_height)),
            depth: raw.depth,
            subsampled: raw.subsampled != 0,
            dolby_only: raw.dolby_only != 0,
            bt2020: raw.bt2020 != 0,
            light: match raw.transfer {
                1 => Light::Pq,
                2 => Light::Hlg,
                _ => Light::Plain,
            },
            full_range: raw.full_range != 0,
            rate: raw.rate,
            setup: Vec::new(),
        })
    }

    pub fn want(&mut self, track: i32) {
        unsafe { yv_use(self.raw.as_ptr(), track, 1) }
    }

    pub fn read(&mut self) -> Result<Read> {
        let mut why = Words::new();
        let (mut packet, mut track) = (null_mut(), 0);
        let code = unsafe { yv_read(self.raw.as_ptr(), &mut packet, &mut track, why.0.as_mut_ptr(), WORDS as c_int) };
        match (code, NonNull::new(packet)) {
            (OK, Some(packet)) => Ok(Read::Packet(Packet(packet), track)),
            (WAIT, _) => Ok(Read::Interrupted),
            (END, _) => Ok(Read::End),
            _ => bail!(why.text()),
        }
    }

    pub fn seek(&mut self, seconds: f64) -> Result<()> {
        let mut why = Words::new();
        match unsafe { yv_seek(self.raw.as_ptr(), seconds, why.0.as_mut_ptr(), WORDS as c_int) } {
            OK | WAIT => Ok(()),
            _ => bail!(why.text()),
        }
    }

    pub fn feed(&self, track: i32) -> Result<Feed> {
        let mut why = Words::new();
        let mut raw = null_mut();
        let code = unsafe { yp_feed_new(&mut raw, self.raw.as_ptr(), track, why.0.as_mut_ptr(), WORDS as c_int) };
        match NonNull::new(raw) {
            Some(raw) if code == OK => Ok(Feed(raw)),
            _ => bail!(why.text()),
        }
    }

    pub fn decoder(&mut self, track: i32) -> Result<Decoder> {
        let mut why = Words::new();
        let mut raw = null_mut();
        let code = unsafe {
            yv_decoder_new(&mut raw, self.raw.as_ptr(), track, null_mut(), why.0.as_mut_ptr(), WORDS as c_int)
        };
        match NonNull::new(raw) {
            Some(raw) if code == OK => Ok(Decoder(raw)),
            _ => bail!(why.text()),
        }
    }

    pub fn fonts(&self) -> Vec<(String, Vec<u8>)> {
        let count = unsafe { yv_streams(self.raw.as_ptr()) };
        let (mut fonts, mut whole) = (Vec::new(), 0);
        for index in 0..count {
            let mut raw: RawFile = unsafe { std::mem::zeroed() };
            if unsafe { yv_attached(self.raw.as_ptr(), index, &mut raw) } != OK || raw.size <= 0 {
                continue;
            }
            let (name, kind) = unsafe { (words(raw.name), words(raw.kind)) };
            let size = raw.size as usize;
            if size > ONE_FONT || whole + size > ALL_FONTS || !is_font(&kind, &name) {
                continue;
            }
            whole += size;
            fonts.push((name, unsafe { std::slice::from_raw_parts(raw.bytes, size) }.to_vec()));
        }
        fonts
    }

    pub fn titles(&mut self, track: i32) -> Result<TitleDecoder> {
        let mut why = Words::new();
        let mut raw = null_mut();
        let code = unsafe { yv_titles_new(&mut raw, self.raw.as_ptr(), track, why.0.as_mut_ptr(), WORDS as c_int) };
        match NonNull::new(raw) {
            Some(raw) if code == OK => Ok(TitleDecoder(raw)),
            _ => bail!(why.text()),
        }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        unsafe { yv_close(self.raw.as_ptr()) }
    }
}

pub struct Packet(NonNull<c_void>);

unsafe impl Send for Packet {}

impl Drop for Packet {
    fn drop(&mut self) {
        unsafe { yv_packet_free(self.0.as_ptr()) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fed {
    pub at: f64,
    pub key: bool,
    pub stamped: bool,
    pub bytes: Vec<u8>,
}

pub struct Feed(NonNull<c_void>);

unsafe impl Send for Feed {}

impl Feed {
    pub fn setup(&self) -> Vec<u8> {
        let (mut bytes, mut size) = (null(), 0);
        unsafe { yp_feed_setup(self.0.as_ptr(), &mut bytes, &mut size) };
        if bytes.is_null() || size <= 0 {
            return Vec::new();
        }
        unsafe { std::slice::from_raw_parts(bytes, size as usize) }.to_vec()
    }

    pub fn send(&mut self, packet: Option<&Packet>) -> bool {
        let packet = packet.map_or(null_mut(), |packet| packet.0.as_ptr());
        unsafe { yp_feed_send(self.0.as_ptr(), packet) != WAIT }
    }

    pub fn next(&mut self) -> Option<Fed> {
        loop {
            let mut raw: RawPiece = unsafe { std::mem::zeroed() };
            if unsafe { yp_feed_next(self.0.as_ptr(), &mut raw) } != OK {
                return None;
            }
            if !raw.bytes.is_null() && raw.size > 0 {
                let bytes = unsafe { std::slice::from_raw_parts(raw.bytes, raw.size as usize) }.to_vec();
                return Some(Fed { at: raw.at, key: raw.key != 0, stamped: raw.stamped != 0, bytes });
            }
        }
    }

    pub fn flush(&mut self) {
        unsafe { yp_feed_flush(self.0.as_ptr()) }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        unsafe { yp_feed_free(self.0.as_ptr()) }
    }
}

pub struct Decoder(NonNull<c_void>);

unsafe impl Send for Decoder {}

impl Decoder {
    pub fn send(&mut self, packet: Option<&Packet>) -> bool {
        unsafe { yv_send(self.0.as_ptr(), packet.map_or(null(), |packet| packet.0.as_ptr().cast_const())) != WAIT }
    }

    pub fn receive(&mut self) -> Option<Frame> {
        let mut raw = null_mut();
        let code = unsafe { yv_receive(self.0.as_ptr(), &mut raw) };
        NonNull::new(raw).filter(|_| code == OK).map(Frame)
    }

    pub fn flush(&mut self) {
        unsafe { yv_flush(self.0.as_ptr()) }
    }

    pub fn time_of(&self, frame: &Frame) -> Option<f64> {
        let at = unsafe { yv_frame_at(self.0.as_ptr(), frame.0.as_ptr()) };
        (at >= 0.).then_some(at)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { yv_decoder_free(self.0.as_ptr()) }
    }
}

pub struct Frame(NonNull<c_void>);

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe { yv_frame_free(self.0.as_ptr()) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub at: f64,
    pub lasts: f64,
    pub text: Vec<u8>,
}

pub struct TitleDecoder(NonNull<c_void>);

unsafe impl Send for TitleDecoder {}

impl TitleDecoder {
    fn script(&self) -> RawScript {
        let mut script: RawScript = unsafe { std::mem::zeroed() };
        unsafe { yv_titles_script(self.0.as_ptr(), &mut script) };
        script
    }

    pub fn header(&self) -> Vec<u8> {
        let script = self.script();
        if script.header.is_null() || script.size <= 0 {
            return Vec::new();
        }
        unsafe { std::slice::from_raw_parts(script.header, script.size as usize) }.to_vec()
    }

    pub fn own_order(&self) -> bool {
        self.script().own_order != 0
    }

    pub fn pictures(&self) -> bool {
        self.script().pictures != 0
    }

    pub fn decode(&mut self, packet: &Packet) -> Vec<Line> {
        let mut shown: RawShown = unsafe { std::mem::zeroed() };
        if unsafe { yv_titles_read(self.0.as_ptr(), packet.0.as_ptr(), &mut shown) } != OK {
            return Vec::new();
        }
        let untimed = if self.own_order() { 0. } else { UNTIMED };
        let lasts = if shown.lasts >= 0. { shown.lasts } else { untimed };
        let line = |index| {
            let mut part: RawPart = unsafe { std::mem::zeroed() };
            let read = unsafe { yv_titles_part(self.0.as_ptr(), index, &mut part) } == OK;
            (read && !part.text.is_null()).then(|| {
                let text = unsafe { CStr::from_ptr(part.text) }.to_bytes().to_vec();
                Line { at: shown.at, lasts, text }
            })
        };
        (0..shown.parts).filter_map(line).collect()
    }

    pub fn flush(&mut self) {
        unsafe { yv_titles_flush(self.0.as_ptr()) }
    }
}

impl Drop for TitleDecoder {
    fn drop(&mut self) {
        unsafe { yv_titles_free(self.0.as_ptr()) }
    }
}

pub struct Mixer {
    raw: NonNull<c_void>,
    room: Vec<f32>,
}

unsafe impl Send for Mixer {}

impl Mixer {
    pub fn new(rate: u32) -> Result<Self> {
        let raw = NonNull::new(unsafe { yv_sound_new(rate as c_int) }).ok_or_else(|| anyhow!("out of memory"))?;
        Ok(Self { raw, room: Vec::new() })
    }

    pub fn clear(&mut self) {
        unsafe { yv_sound_clear(self.raw.as_ptr()) }
    }

    pub fn mix(&mut self, frame: &Frame) -> Option<Vec<f32>> {
        let frame = frame.0.as_ptr();
        let room = unsafe { yv_sound_room(self.raw.as_ptr(), frame) };
        if room <= 0 {
            return (room == 0).then(Vec::new);
        }
        let across = if unsafe { yv_sound_wide(self.raw.as_ptr()) } != 0 { 3 } else { 2 };
        self.room.resize(room as usize * across, 0.);
        let made = unsafe { yv_sound_convert(self.raw.as_ptr(), frame, self.room.as_mut_ptr(), room) };
        let made = self.room.get(..usize::try_from(made).ok()? * across)?;
        Some(made.chunks_exact(across).flat_map(|one| [one[0], one[1]]).collect())
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        unsafe { yv_sound_free(self.raw.as_ptr()) }
    }
}
