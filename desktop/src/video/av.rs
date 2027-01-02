use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{NonNull, null, null_mut};
use std::sync::Arc;
use std::sync::atomic::AtomicI32;

use anyhow::{Result, anyhow, bail};

use super::facts::{self, Chapter, FileFacts};
use super::gpu::{self, Device};
use super::piece::Picture;

const MOST_LOOKED_AT: c_int = 2000;
const OK: c_int = 0;
const WAIT: c_int = 1;
const END: c_int = 2;
const WORDS: usize = 256;
const ONE_FONT: usize = 64 << 20;
const ALL_FONTS: usize = 256 << 20;
const PICTURE_BYTES: usize = 64 << 20;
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
#[derive(Clone, Copy)]
pub struct Look {
    pub at: f64,
    pub lasts: f64,
    pub texture: *mut c_void,
    pub slice: i32,
    pub width: i32,
    pub height: i32,
    pub left: i32,
    pub top: i32,
    pub shown_width: i32,
    pub shown_height: i32,
    pub shape: f64,
    pub depth: i32,
    pub chroma_x: i32,
    pub chroma_y: i32,
    pub matrix: i32,
    pub primaries: i32,
    pub transfer: i32,
    pub full_range: i32,
    pub siting: i32,
    pub planes: [*const u8; 3],
    pub strides: [i32; 3],
    pub dolby_only: i32,
    pub interlaced: i32,
    pub brightest: i32,
    pub average: i32,
    pub master_peak: f64,
    pub master_black: f64,
}

#[repr(C)]
struct RawFacts {
    seconds: f64,
    shape: f64,
    transfer: [c_char; 32],
}

#[repr(C)]
struct RawChapter {
    start: f64,
    end: f64,
    title: [c_char; 256],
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
    fn yv_facts_of(media: *const c_void, index: c_int, out: *mut RawFacts) -> c_int;
    fn yv_chapters(media: *const c_void) -> c_int;
    fn yv_chapter_at(media: *const c_void, index: c_int, out: *mut RawChapter) -> c_int;
    fn yv_use(media: *mut c_void, index: c_int, wanted: c_int);
    fn yv_read(media: *mut c_void, out: *mut *mut c_void, stream: *mut c_int, why: *mut c_char, room: c_int) -> c_int;
    fn yv_seek(media: *mut c_void, seconds: f64, why: *mut c_char, room: c_int) -> c_int;
    fn yv_packet_at(media: *const c_void, packet: *const c_void) -> f64;
    fn yv_packet_lasts(media: *const c_void, packet: *const c_void) -> f64;
    fn yv_packet_size(packet: *const c_void) -> c_int;
    fn yv_packet_key(packet: *const c_void) -> c_int;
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
    fn yv_hurry(decoder: *mut c_void, hurries: c_int);
    fn yv_look(decoder: *mut c_void, frame: *mut *mut c_void, out: *mut Look) -> c_int;
    fn yv_frame_at(decoder: *const c_void, frame: *const c_void) -> f64;
    fn yv_frame_free(frame: *mut c_void);
    fn yv_frame_channels(frame: *const c_void) -> c_int;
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
    fn yv_titles_paint(titles: *const c_void, index: c_int, out: *mut u8, room: c_int) -> c_int;
    fn yv_titles_flush(titles: *mut c_void);
}

struct Words([c_char; WORDS]);

impl Words {
    fn new() -> Self {
        Self([0; WORDS])
    }

    fn text(&self) -> String {
        unsafe { CStr::from_ptr(self.0.as_ptr()) }.to_string_lossy().into_owned()
    }
}

fn text(from: &[c_char]) -> String {
    let bytes: Vec<u8> = from.iter().map(|letter| *letter as u8).take_while(|letter| *letter != 0).collect();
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

pub fn fits() -> bool {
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
    pub fn open(url: &str, headers: &str, stop: Arc<AtomicI32>) -> Result<Self> {
        super::library::ready().map_err(|why| anyhow!(why))?;
        let (url, headers) = (CString::new(url)?, CString::new(headers)?);
        let mut why = Words::new();
        let mut raw = null_mut();
        let code = unsafe {
            yv_open(&mut raw, url.as_ptr(), headers.as_ptr(), Arc::as_ptr(&stop), why.0.as_mut_ptr(), WORDS as c_int)
        };
        match NonNull::new(raw) {
            Some(raw) if code == OK => Ok(Self { raw, _stop: stop }),
            _ => bail!(why.text()),
        }
    }

    pub fn length(&self) -> f64 {
        unsafe { yv_length(self.raw.as_ptr()) }
    }

    pub fn facts(&self, tracks: &[Track]) -> FileFacts {
        let about = |track: &Track| {
            let mut raw: RawFacts = unsafe { std::mem::zeroed() };
            unsafe { yv_facts_of(self.raw.as_ptr(), track.index, &mut raw) };
            raw
        };
        let heard_or_seen = tracks.iter().filter(|track| matches!(track.kind, Kind::Video | Kind::Sound));
        let lengths: Vec<f64> = heard_or_seen.map(|track| about(track).seconds).collect();
        let length = facts::length(self.length(), &lengths);
        let count = unsafe { yv_chapters(self.raw.as_ptr()) }.min(MOST_LOOKED_AT);
        let found = (0..count).filter_map(|index| {
            let mut raw: RawChapter = unsafe { std::mem::zeroed() };
            let read = unsafe { yv_chapter_at(self.raw.as_ptr(), index, &mut raw) } == OK;
            read.then(|| Chapter { title: text(&raw.title), start: raw.start, end: raw.end })
        });
        let chapters = facts::chapters(found.collect(), length);
        let Some(film) = tracks.iter().find(|track| track.kind == Kind::Video) else {
            return FileFacts { length, chapters, ..FileFacts::default() };
        };
        let raw = about(film);
        FileFacts {
            length,
            width: film.size.0.max(0) as u32,
            height: film.size.1.max(0) as u32,
            pixel_shape: raw.shape,
            transfer: text(&raw.transfer),
            chapters,
        }
    }

    pub fn tracks(&self) -> Vec<Track> {
        let count = unsafe { yv_streams(self.raw.as_ptr()) };
        (0..count)
            .filter_map(|index| {
                let mut raw: RawStream = unsafe { std::mem::zeroed() };
                if unsafe { yv_describe(self.raw.as_ptr(), index, &mut raw) } != OK {
                    return None;
                }
                Some(Track {
                    index,
                    kind: match raw.kind {
                        1 => Kind::Video,
                        2 => Kind::Sound,
                        3 => Kind::Subtitles,
                        _ => Kind::Other,
                    },
                    size: (raw.width, raw.height),
                    channels: raw.channels,
                    default: raw.chosen != 0,
                    forced: raw.forced != 0,
                    rate: raw.rate,
                    codec: text(&raw.codec),
                    language: text(&raw.language),
                    title: text(&raw.title),
                })
            })
            .collect()
    }

    pub fn want(&mut self, track: i32, wanted: bool) {
        unsafe { yv_use(self.raw.as_ptr(), track, wanted as c_int) }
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

    pub fn time_of(&self, packet: &Packet) -> f64 {
        unsafe { yv_packet_at(self.raw.as_ptr(), packet.0.as_ptr()) }
    }

    pub fn end_of(&self, packet: &Packet) -> f64 {
        self.time_of(packet) + unsafe { yv_packet_lasts(self.raw.as_ptr(), packet.0.as_ptr()) }
    }

    pub fn seek(&mut self, seconds: f64) -> Result<()> {
        let mut why = Words::new();
        match unsafe { yv_seek(self.raw.as_ptr(), seconds, why.0.as_mut_ptr(), WORDS as c_int) } {
            OK | WAIT => Ok(()),
            _ => bail!(why.text()),
        }
    }

    pub fn decoder(&mut self, track: i32, device: Option<&Device>) -> Result<Decoder> {
        let mut why = Words::new();
        let mut raw = null_mut();
        let device = device.map_or(null_mut(), gpu::decoding);
        let code =
            unsafe { yv_decoder_new(&mut raw, self.raw.as_ptr(), track, device, why.0.as_mut_ptr(), WORDS as c_int) };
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

impl Packet {
    pub fn size(&self) -> usize {
        unsafe { yv_packet_size(self.0.as_ptr()) }.max(0) as usize
    }

    pub fn is_key(&self) -> bool {
        unsafe { yv_packet_key(self.0.as_ptr()) != 0 }
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        unsafe { yv_packet_free(self.0.as_ptr()) }
    }
}

pub struct Decoder(NonNull<c_void>);

unsafe impl Send for Decoder {}

impl Decoder {
    pub fn send(&mut self, packet: Option<&Packet>) -> bool {
        unsafe { yv_send(self.0.as_ptr(), packet.map_or(null(), |packet| packet.0.as_ptr())) != WAIT }
    }

    pub fn receive(&mut self) -> Option<Frame> {
        let mut raw = null_mut();
        let code = unsafe { yv_receive(self.0.as_ptr(), &mut raw) };
        NonNull::new(raw).filter(|_| code == OK).map(Frame)
    }

    pub fn flush(&mut self) {
        unsafe { yv_flush(self.0.as_ptr()) }
    }

    pub fn hurry(&mut self, hurries: bool) {
        unsafe { yv_hurry(self.0.as_ptr(), hurries.into()) }
    }

    pub fn time_of(&self, frame: &Frame) -> Option<f64> {
        let at = unsafe { yv_frame_at(self.0.as_ptr(), frame.0.as_ptr()) };
        (at >= 0.).then_some(at)
    }

    pub fn look(&mut self, frame: Frame) -> Option<(Frame, Look)> {
        let mut raw = frame.0.as_ptr();
        std::mem::forget(frame);
        let mut look: Look = unsafe { std::mem::zeroed() };
        let code = unsafe { yv_look(self.0.as_ptr(), &mut raw, &mut look) };
        let frame = NonNull::new(raw).map(Frame)?;
        (code == OK).then_some((frame, look))
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { yv_decoder_free(self.0.as_ptr()) }
    }
}

pub struct Frame(NonNull<c_void>);

unsafe impl Send for Frame {}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe { yv_frame_free(self.0.as_ptr()) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Titled {
    Line { at: f64, lasts: f64, text: Vec<u8> },
    Pictures { at: f64, lasts: Option<f64>, pictures: Vec<Picture> },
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

    pub fn decode(&mut self, packet: &Packet) -> Vec<Titled> {
        let mut shown: RawShown = unsafe { std::mem::zeroed() };
        if unsafe { yv_titles_read(self.0.as_ptr(), packet.0.as_ptr(), &mut shown) } != OK {
            return Vec::new();
        }
        let lasts = (shown.lasts >= 0.).then_some(shown.lasts);
        if self.pictures() {
            let pictures = self.paint(&shown);
            let lasts = lasts.filter(|_| !pictures.is_empty());
            return vec![Titled::Pictures { at: shown.at, lasts, pictures }];
        }
        let lasts = lasts.unwrap_or(if self.own_order() { 0. } else { UNTIMED });
        self.parts(&shown)
            .filter(|(_, part)| !part.text.is_null())
            .map(|(_, part)| unsafe { CStr::from_ptr(part.text) }.to_bytes().to_vec())
            .map(|text| Titled::Line { at: shown.at, lasts, text })
            .collect()
    }

    fn parts(&self, shown: &RawShown) -> impl Iterator<Item = (i32, RawPart)> {
        (0..shown.parts).filter_map(|index| {
            let mut part: RawPart = unsafe { std::mem::zeroed() };
            (unsafe { yv_titles_part(self.0.as_ptr(), index, &mut part) } == OK).then_some((index, part))
        })
    }

    fn paint(&self, shown: &RawShown) -> Vec<Picture> {
        let mut left = PICTURE_BYTES;
        let mut pictures = Vec::new();
        for (index, part) in self.parts(shown).filter(|(_, part)| part.text.is_null()) {
            let (width, height) = (part.width as u32, part.height as u32);
            let size = width as usize * height as usize * 4;
            if size > left {
                break;
            }
            let mut pixels = vec![0; size];
            if unsafe { yv_titles_paint(self.0.as_ptr(), index, pixels.as_mut_ptr(), size as c_int) } != OK {
                continue;
            }
            left -= size;
            let canvas = (shown.width as u32, shown.height as u32);
            pictures.push(Picture { x: part.x, y: part.y, width, height, canvas, pixels });
        }
        pictures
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

#[derive(Default)]
pub struct Mixed {
    pub stereo: Vec<f32>,
    pub centre: Vec<f32>,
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

    pub fn mix(&mut self, frame: &Frame) -> Option<Mixed> {
        let frame = frame.0.as_ptr();
        let room = unsafe { yv_sound_room(self.raw.as_ptr(), frame) };
        if room <= 0 {
            return (room == 0).then(Mixed::default);
        }
        let wide = unsafe { yv_sound_wide(self.raw.as_ptr()) } != 0;
        let across = if wide { 3 } else { 2 };
        self.room.resize(room as usize * across, 0.);
        let made = unsafe { yv_sound_convert(self.raw.as_ptr(), frame, self.room.as_mut_ptr(), room) };
        let made = self.room.get(..usize::try_from(made).ok()? * across)?;
        if !wide {
            return Some(Mixed { stereo: made.to_vec(), centre: Vec::new() });
        }
        let three = made.as_chunks::<3>().0;
        Some(Mixed {
            stereo: three.iter().flat_map(|one| [one[0], one[1]]).collect(),
            centre: three.iter().map(|one| one[2]).collect(),
        })
    }

    pub fn channels(frame: &Frame) -> u32 {
        unsafe { yv_frame_channels(frame.0.as_ptr()) }.max(0) as u32
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        unsafe { yv_sound_free(self.raw.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cut_inside_a_letter_loses_only_that_letter() {
        let raw = |bytes: &[u8]| bytes.iter().map(|byte| *byte as c_char).chain([0, 65]).collect::<Vec<_>>();
        let name = "日本語".as_bytes();
        assert_eq!(text(&raw(name)), "日本語");
        assert_eq!(text(&raw(&name[..8])), "日本");
        assert_eq!(text(&raw(&name[..7])), "日本");
        assert_eq!(text(&raw(b"a\xffb")), "a\u{fffd}b");
        assert_eq!(text(&raw(b"")), "");
    }

    #[test]
    fn a_font_is_known_by_its_type_or_its_name() {
        for kind in ["application/x-truetype-font", "Application/vnd.ms-opentype", "font/ttf", "application/x-font"] {
            assert!(is_font(kind, "whatever"), "{kind}");
        }
        assert!(is_font("", "Arial Bold.TTF"));
        assert!(is_font("application/octet-stream", "gothic.ttc"));
        assert!(!is_font("application/octet-stream", "readme.txt"));
        assert!(!is_font("image/jpeg", "cover.ttf"));
        assert!(!is_font("", ""));
    }
}
