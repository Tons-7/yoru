use std::collections::HashSet;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ptr::{NonNull, null};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow, ensure};

use super::piece::Piece;
use super::tones::Tones;

const FAMILY: &CStr = c"Arial";
const JAPANESE_FAMILY: &CStr = if cfg!(target_os = "macos") { c"Hiragino Sans" } else { c"Yu Gothic" };
const GIVEN_FAMILY: &CStr = c"Noto Sans JP";
static JAPANESE_FONT: OnceLock<Vec<u8>> = OnceLock::new();
static WANTS_JAPANESE: AtomicBool = AtomicBool::new(false);

#[allow(dead_code)]
pub fn wants_japanese_font() -> bool {
    WANTS_JAPANESE.swap(false, Ordering::AcqRel)
}

#[allow(dead_code)]
pub fn give_japanese_font(font: Vec<u8>) -> bool {
    !font.is_empty() && JAPANESE_FONT.set(font).is_ok()
}

const MOST_OUTLINES: c_int = 10_000;
const CACHE_MEGABYTES: c_int = 256;
const LARGEST_HEADER: usize = 64 << 20;
const LARGEST_FORMAT: usize = 4 << 10;
const LARGEST_LINE: usize = 512 << 10;
const MOST_OPEN: usize = 1_000;
const LARGEST_FONT: usize = 64 << 20;
const ALL_FONTS: usize = 512 << 20;
const MOST_STYLES: usize = 5_000;
const MOST_LINES: usize = 400_000;
const ALL_TEXT: usize = 256 << 20;
const LARGEST_SIDE: u32 = 16_384;
const MOST_PIECES: usize = 20_000;
const LARGEST_FRAME: usize = 192 << 20;
const LONGEST: i64 = 1 << 40;
const OWN_ORDERS: i64 = 1 << 23;
const EMPTY: u64 = 0x9e37_79b9_7f4a_7c15;
const UNLIKE_ALL: u64 = 0;

#[repr(C)]
struct RawShape {
    cover: *const u8,
    stride: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    color: u32,
}

#[repr(C)]
struct RawStyle {
    name: *const c_char,
    size: f64,
    outline: f64,
    shadow: f64,
    color: u32,
    outline_color: u32,
    back_color: u32,
    border: i32,
    margin_v: i32,
    alignment: i32,
}

unsafe extern "C" {
    fn yt_new(outlines: c_int, megabytes: c_int) -> *mut c_void;
    fn yt_free(titles: *mut c_void);
    fn yt_add_font(titles: *mut c_void, name: *const c_char, data: *const u8, size: i32);
    fn yt_load_fonts(titles: *mut c_void, family: *const c_char);
    fn yt_start(titles: *mut c_void, header: *const u8, size: i32, fonts: c_int, plain: c_int) -> c_int;
    fn yt_lines(titles: *const c_void) -> i32;
    fn yt_colors(titles: *const c_void) -> i32;
    fn yt_line(titles: *mut c_void, text: *const u8, size: i32, start: i64, lasts: i64);
    fn yt_room(titles: *mut c_void, width: i32, height: i32, from_width: i32, from_height: i32);
    fn yt_styles(titles: *const c_void) -> i32;
    fn yt_style_at(titles: *const c_void, index: i32, out: *mut RawStyle) -> c_int;
    fn yt_restyle(titles: *mut c_void, index: i32, look: *const RawStyle);
    fn yt_settle(titles: *mut c_void);
    fn yt_draw(titles: *mut c_void, at: i64) -> c_int;
    fn yt_next(titles: *mut c_void, out: *mut RawShape) -> c_int;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub name: String,
    pub size: f64,
    pub color: u32,
    pub outline_color: u32,
    pub back_color: u32,
    pub border: i32,
    pub outline: f64,
    pub shadow: f64,
    pub margin_v: i32,
    pub alignment: i32,
}

pub struct Titles {
    raw: NonNull<c_void>,
    own_order: bool,
    next_order: i64,
    seen: HashSet<(i64, i64, u64)>,
    text_size: usize,
    fonts: HashSet<u64>,
    fonts_size: usize,
    fonts_changed: bool,
    japanese: bool,
    shown: u64,
    made_for: Option<Tones>,
    film: Option<Tones>,
}

unsafe impl Send for Titles {}

fn print_of(parts: &[&[u8]]) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

fn begins(line: &[u8], word: &[u8]) -> bool {
    line.len() >= word.len() && line[..word.len()].eq_ignore_ascii_case(word)
}

fn bare(mut line: &[u8]) -> &[u8] {
    while let Some(rest) = line.strip_prefix(b"\xef\xbb\xbf") {
        line = rest;
    }
    line.trim_ascii_start()
}

fn check_header(header: &[u8]) -> Result<bool> {
    ensure!(header.len() <= LARGEST_HEADER, "the subtitle header is too large");
    let (mut styles, mut lines, mut fonts) = (0, 0, false);
    for line in header.split(|&byte| byte == b'\n' || byte == b'\r').map(bare) {
        ensure!(line.len() <= LARGEST_FORMAT || !begins(line, b"Format:"), "the subtitle format is too large");
        styles += begins(line, b"Style:") as usize;
        lines += begins(line, b"Dialogue:") as usize;
        fonts |= begins(line, b"[Fonts]");
    }
    ensure!(styles <= MOST_STYLES, "the subtitles have too many styles");
    ensure!(lines <= MOST_LINES, "the subtitles have too many lines");
    Ok(fonts)
}

fn left_open(text: &[u8]) -> usize {
    let text = text.split(|&byte| byte == 0).next().unwrap_or_default();
    text.iter().rev().take_while(|&&byte| byte != b'}').filter(|&&byte| byte == b'{').count()
}

fn split_order(text: &[u8]) -> Option<(Option<i64>, &[u8])> {
    let comma = text.iter().position(|&byte| byte == b',')?;
    let order = std::str::from_utf8(&text[..comma]).ok().and_then(|order| order.trim().parse().ok());
    Some((order, &text[comma..]))
}

fn mix(shown: u64, value: u64) -> u64 {
    (shown ^ value).wrapping_mul(0x2127_599b_f432_5c37).rotate_left(29)
}

fn mix_row(shown: u64, row: &[u8]) -> u64 {
    let word = |bytes: &[u8]| bytes.iter().rev().fold(0, |word, &byte| word << 8 | byte as u64);
    let mut lanes = [shown, shown ^ 1, shown ^ 2, shown ^ 3];
    let (blocks, rest) = row.as_chunks::<32>();
    for block in blocks {
        for (lane, bytes) in lanes.iter_mut().zip(block.as_chunks::<8>().0) {
            *lane = mix(*lane, u64::from_le_bytes(*bytes));
        }
    }
    let ends = rest.chunks(8).fold(shown, |ends, bytes| mix(ends, word(bytes)));
    lanes.into_iter().fold(ends, mix)
}

fn piece(raw: &RawShape, shown: &mut u64) -> Option<Piece> {
    let (width, height) = (usize::try_from(raw.width).ok()?, usize::try_from(raw.height).ok()?);
    let stride = usize::try_from(raw.stride).ok()?;
    if width == 0 || height == 0 || raw.cover.is_null() || stride < width {
        return None;
    }
    let size = width << 32 | height;
    let place = (raw.x as u32 as u64) << 32 | raw.y as u32 as u64;
    *shown = mix(mix(mix(*shown, size as u64), place), raw.color as u64);
    let mut cover = Vec::with_capacity(width * height);
    for y in 0..height {
        let row = unsafe { std::slice::from_raw_parts(raw.cover.add(y * stride), width) };
        cover.extend_from_slice(row);
        *shown = mix_row(*shown, row);
    }
    let [red, green, blue, clear] = raw.color.to_be_bytes();
    Some(Piece {
        x: raw.x,
        y: raw.y,
        width: width as u32,
        height: height as u32,
        color: [red, green, blue, 255 - clear],
        cover,
    })
}

impl Titles {
    pub fn new() -> Result<Self> {
        let raw = unsafe { yt_new(MOST_OUTLINES, CACHE_MEGABYTES) };
        Ok(Self {
            raw: NonNull::new(raw).ok_or_else(|| anyhow!("the subtitle renderer did not start"))?,
            own_order: true,
            next_order: 0,
            seen: HashSet::new(),
            text_size: 0,
            fonts: HashSet::new(),
            fonts_size: 0,
            fonts_changed: true,
            japanese: false,
            shown: EMPTY,
            made_for: None,
            film: None,
        })
    }

    pub fn add_font(&mut self, name: &str, data: &[u8]) {
        if data.is_empty() || data.len() > LARGEST_FONT || self.fonts_size + data.len() > ALL_FONTS {
            return;
        }
        let Ok(title) = CString::new(name.replace('\0', "")) else { return };
        if !self.fonts.insert(print_of(&[name.as_bytes(), data])) {
            return;
        }
        self.fonts_size += data.len();
        self.fonts_changed = true;
        unsafe { yt_add_font(self.raw.as_ptr(), title.as_ptr(), data.as_ptr(), data.len() as i32) }
    }

    pub fn set_japanese(&mut self, japanese: bool) {
        self.fonts_changed |= self.japanese != japanese;
        self.japanese = japanese;
        if !japanese {
            return;
        }
        match JAPANESE_FONT.get() {
            Some(font) => self.add_font("NotoSansJP-Regular.otf", font),
            None => WANTS_JAPANESE.store(cfg!(target_os = "linux"), Ordering::Release),
        }
    }

    pub fn start(&mut self, header: &[u8], own_order: bool) -> Result<()> {
        let has_fonts = check_header(header)? && self.fonts_size + header.len() <= ALL_FONTS;
        let new_fonts = has_fonts && self.fonts.insert(print_of(&[header]));
        if new_fonts {
            self.fonts_size += header.len();
            self.fonts_changed = true;
        }
        let started = unsafe {
            yt_start(self.raw.as_ptr(), header.as_ptr(), header.len() as i32, new_fonts as c_int, !own_order as c_int)
        };
        ensure!(started != 0, "the subtitles did not start");
        if self.shown != EMPTY {
            self.shown = UNLIKE_ALL;
        }
        self.made_for = Tones::of_script(unsafe { yt_colors(self.raw.as_ptr()) }).filter(|_| own_order);
        self.own_order = own_order;
        self.next_order = if own_order { OWN_ORDERS } else { 0 };
        self.seen.clear();
        self.text_size = 0;
        self.load_fonts();
        Ok(())
    }

    pub fn line(&mut self, start_ms: i64, lasts_ms: i64, text: &[u8]) {
        let full = self.text_size + text.len() > ALL_TEXT || self.lines().max(self.seen.len()) >= MOST_LINES;
        if full || text.len() > LARGEST_LINE || left_open(text) > MOST_OPEN {
            return;
        }
        let Some((order, rest)) = split_order(text) else { return };
        let (start, lasts) = (start_ms.clamp(-LONGEST, LONGEST), lasts_ms.clamp(0, LONGEST));
        let before = self.lines();
        if self.own_order && order.is_some_and(|order| (0..OWN_ORDERS).contains(&order)) {
            self.put(start, lasts, text);
        } else if self.seen.insert((start, lasts, print_of(&[rest]))) {
            let text = [self.next_order.to_string().as_bytes(), rest].concat();
            self.next_order += 1;
            self.put(start, lasts, &text);
        }
        if self.lines() > before {
            self.text_size += text.len();
        }
    }

    pub fn room(&mut self, frame: (u32, u32), storage: (u32, u32)) {
        let [width, height, from_width, from_height] =
            [frame.0, frame.1, storage.0, storage.1].map(|side| side.min(LARGEST_SIDE) as i32);
        unsafe { yt_room(self.raw.as_ptr(), width, height, from_width, from_height) }
    }

    pub fn set_film(&mut self, film: Option<Tones>) {
        if std::mem::replace(&mut self.film, film) != film {
            unsafe { yt_settle(self.raw.as_ptr()) }
        }
    }

    fn colored(&self, mut piece: Piece) -> Piece {
        if let (Some(made_for), Some(film)) = (&self.made_for, &self.film) {
            let [red, green, blue, cover] = piece.color;
            let [red, green, blue] = made_for.seen_as(film, [red, green, blue]);
            piece.color = [red, green, blue, cover];
        }
        piece
    }

    pub fn styles(&self) -> Vec<Style> {
        let count = unsafe { yt_styles(self.raw.as_ptr()) };
        (0..count).filter_map(|index| self.style(index)).collect()
    }

    pub fn set_styles(&mut self, styles: &[Style]) {
        let now = self.styles();
        for (at, style) in styles.iter().enumerate() {
            let same = |other: &Style| other.name == style.name;
            let found = if now.get(at).is_some_and(same) { Some(at) } else { now.iter().rposition(same) };
            let Some(index) = found.filter(|&index| now[index] != *style) else { continue };
            let raw = RawStyle {
                name: null(),
                size: style.size,
                outline: style.outline,
                shadow: style.shadow,
                color: style.color,
                outline_color: style.outline_color,
                back_color: style.back_color,
                border: style.border,
                margin_v: style.margin_v,
                alignment: style.alignment,
            };
            unsafe { yt_restyle(self.raw.as_ptr(), index as i32, &raw) }
        }
        if self.styles() != now {
            unsafe { yt_settle(self.raw.as_ptr()) }
        }
    }

    pub fn draw(&mut self, at_ms: i64) -> Option<Vec<Piece>> {
        self.load_fonts();
        if unsafe { yt_draw(self.raw.as_ptr(), at_ms.clamp(-LONGEST, LONGEST)) } == 0 {
            return None;
        }
        let (mut pieces, mut shown, mut size) = (Vec::new(), EMPTY, 0);
        while let Some(shape) = self.next_shape() {
            size += shape.width.max(0) as usize * shape.height.max(0) as usize;
            if size > LARGEST_FRAME || pieces.len() == MOST_PIECES {
                break;
            }
            pieces.extend(piece(&shape, &mut shown).map(|piece| self.colored(piece)));
        }
        shown = pieces.iter().fold(shown, |shown, piece| mix(shown, u32::from_be_bytes(piece.color) as u64));
        (std::mem::replace(&mut self.shown, shown) != shown).then_some(pieces)
    }

    fn load_fonts(&mut self) {
        if std::mem::take(&mut self.fonts_changed) {
            let family = match JAPANESE_FONT.get() {
                Some(_) if self.japanese => GIVEN_FAMILY,
                None if self.japanese => JAPANESE_FAMILY,
                _ => FAMILY,
            };
            unsafe { yt_load_fonts(self.raw.as_ptr(), family.as_ptr()) }
        }
    }

    fn lines(&self) -> usize {
        unsafe { yt_lines(self.raw.as_ptr()) }.max(0) as usize
    }

    fn put(&mut self, start: i64, lasts: i64, text: &[u8]) {
        unsafe { yt_line(self.raw.as_ptr(), text.as_ptr(), text.len() as i32, start, lasts) }
    }

    fn style(&self, index: i32) -> Option<Style> {
        let mut raw: RawStyle = unsafe { std::mem::zeroed() };
        if unsafe { yt_style_at(self.raw.as_ptr(), index, &mut raw) } == 0 || raw.name.is_null() {
            return None;
        }
        Some(Style {
            name: unsafe { CStr::from_ptr(raw.name) }.to_string_lossy().into_owned(),
            size: raw.size,
            color: raw.color,
            outline_color: raw.outline_color,
            back_color: raw.back_color,
            border: raw.border,
            outline: raw.outline,
            shadow: raw.shadow,
            margin_v: raw.margin_v,
            alignment: raw.alignment,
        })
    }

    fn next_shape(&mut self) -> Option<RawShape> {
        let mut raw: RawShape = unsafe { std::mem::zeroed() };
        (unsafe { yt_next(self.raw.as_ptr(), &mut raw) } != 0).then_some(raw)
    }
}

impl Drop for Titles {
    fn drop(&mut self) {
        unsafe { yt_free(self.raw.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: (u32, u32) = (1280, 720);

    fn header(font: &str) -> String {
        format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\nLanguage: en\n\n[V4+ Styles]\n\
             Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, \
             Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, \
             MarginL, MarginR, MarginV, Encoding\n\
             Style: Main,{font},60,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,3,2,2,20,20,40,1\n\
             \n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        )
    }

    fn started(own_order: bool) -> Titles {
        let mut titles = Titles::new().unwrap();
        titles.room(FRAME, FRAME);
        titles.start(header("Arial").as_bytes(), own_order).unwrap();
        titles
    }

    fn words(order: i32, text: &str) -> Vec<u8> {
        format!("{order},0,Main,,0,0,0,,{text}").into_bytes()
    }

    fn drawn(font: &str, attached: Option<(&str, &[u8])>) -> Vec<Piece> {
        let mut titles = Titles::new().unwrap();
        titles.room(FRAME, FRAME);
        if let Some((name, data)) = attached {
            titles.add_font(name, data);
        }
        titles.start(header(font).as_bytes(), true).unwrap();
        titles.line(0, 1000, &words(0, "Wavy quick fox"));
        titles.draw(500).unwrap()
    }

    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    const OUTFIT: &[u8] = include_bytes!("../../assets/fonts/outfit-latin.ttf");

    fn in_outfit() -> Vec<Piece> {
        drawn("Outfit Thin", Some(("outfit.ttf", OUTFIT)))
    }

    fn renamed_outfit(name: &str) -> Vec<u8> {
        let mut font = OUTFIT.to_vec();
        let (from, to) = (wide("Outfit"), wide(name));
        assert_eq!(from.len(), to.len());
        let places: Vec<_> = (0..font.len() - from.len()).filter(|&at| font[at..].starts_with(&from)).collect();
        assert!(!places.is_empty());
        for at in places {
            font[at..at + to.len()].copy_from_slice(&to);
        }
        font
    }

    fn height(pieces: &[Piece]) -> i32 {
        let top = pieces.iter().map(|piece| piece.y).min().unwrap();
        pieces.iter().map(|piece| piece.y + piece.height as i32).max().unwrap() - top
    }

    #[test]
    fn a_line_comes_and_goes() {
        let mut titles = started(true);
        assert_eq!(titles.draw(0), None);
        titles.line(1000, 2000, &words(0, "Hello"));
        assert_eq!(titles.draw(500), None);
        let pieces = titles.draw(1500).unwrap();
        assert!(pieces.iter().any(|piece| piece.color == [255, 255, 255, 255]));
        assert!(pieces.iter().any(|piece| piece.color == [0, 0, 0, 127]));
        for piece in &pieces {
            assert_eq!(piece.cover.len(), (piece.width * piece.height) as usize);
            assert!(piece.x >= 0 && piece.x as u32 + piece.width <= FRAME.0);
            assert!(piece.y >= 0 && piece.y as u32 + piece.height <= FRAME.1);
        }
        assert_eq!(titles.draw(1500), None);
        assert_eq!(titles.draw(2500), None);
        assert_eq!(titles.draw(3000), Some(vec![]));
        assert_eq!(titles.draw(3500), None);
        assert_eq!(titles.draw(1500), Some(pieces));
    }

    #[test]
    fn a_still_cut_out_sign_is_not_sent_again() {
        let mut titles = started(true);
        titles.line(0, 9000, &words(0, "{\\pos(400,300)\\clip(m 100 100 l 900 120 700 700)}SIGN"));
        assert!(!titles.draw(100).unwrap().is_empty());
        assert_eq!(titles.draw(200), None);
        assert_eq!(titles.draw(300), None);
    }

    #[test]
    fn a_new_track_clears_the_old_words() {
        let mut titles = started(true);
        titles.line(0, 1000, &words(0, "Hello"));
        let pieces = titles.draw(100).unwrap();
        titles.start(header("Arial").as_bytes(), true).unwrap();
        assert_eq!(titles.draw(100), Some(vec![]));
        titles.line(0, 1000, &words(0, "Hello"));
        assert_eq!(titles.draw(100), Some(pieces));
    }

    #[test]
    fn a_line_left_in_the_header_does_not_hide_the_first_one() {
        let mut titles = started(true);
        titles.line(0, 1000, &words(0, "Hello"));
        let pieces = titles.draw(100).unwrap();
        let left = header("Arial") + "Dialogue: 0,0:00:00.00,0:00:01.00,Main,,0,0,0,,Left here\n";
        titles.start(left.as_bytes(), true).unwrap();
        assert_eq!(titles.lines(), 0);
        titles.line(0, 1000, &words(0, "Hello"));
        assert_eq!(titles.draw(100), Some(pieces));
    }

    #[test]
    fn a_repeated_line_shows_once() {
        for own_order in [true, false] {
            let mut titles = started(own_order);
            titles.line(0, 1000, &words(0, "Hello"));
            let once = titles.draw(100).unwrap();
            titles.line(0, 1000, &words(if own_order { 0 } else { 7 }, "Hello"));
            assert_eq!(titles.draw(100), None);
            assert_eq!(titles.lines(), 1);
            titles.line(0, 1000, &words(if own_order { 1 } else { 0 }, "Other"));
            assert_eq!(titles.lines(), 2);
            assert!(titles.draw(100).unwrap().len() > once.len());
        }
    }

    #[test]
    fn impossible_order_numbers_still_show_once() {
        let mut titles = started(true);
        for order in ["-4", "99999999999999999999", "2000000000", "x", ""] {
            for _ in 0..2 {
                titles.line(0, 1000, format!("{order},0,Main,,0,0,0,,Line {order}").as_bytes());
            }
        }
        assert_eq!(titles.lines(), 5);
        titles.line(0, 1000, &words(3, "Good"));
        titles.line(0, 1000, &words(3, "Good"));
        assert_eq!(titles.lines(), 6);
        assert!(titles.draw(100).is_some());
    }

    #[test]
    fn an_attached_font_is_used() {
        let font = renamed_outfit("Yorutt");
        let outfit = in_outfit();
        let missing = drawn("Yorutt Thin", None);
        assert_eq!(missing, drawn("Arial", None));
        assert_ne!(missing, outfit);
        assert_eq!(drawn("Yorutt Thin", Some(("yorutt.ttf", &font))), outfit);
    }

    #[test]
    fn a_late_font_is_used() {
        let mut titles = Titles::new().unwrap();
        titles.room(FRAME, FRAME);
        titles.start(header("Yorutt Thin").as_bytes(), true).unwrap();
        titles.line(0, 1000, &words(0, "Wavy quick fox"));
        assert_eq!(titles.draw(500).unwrap(), drawn("Arial", None));
        titles.add_font("yorutt.ttf", &renamed_outfit("Yorutt"));
        assert_eq!(titles.draw(500).unwrap(), in_outfit());
    }

    #[test]
    fn japanese_words_get_japanese_shapes() {
        let shown = |font: &str, japanese: bool| {
            let mut titles = Titles::new().unwrap();
            titles.room(FRAME, FRAME);
            titles.set_japanese(japanese);
            titles.start(header(font).as_bytes(), true).unwrap();
            titles.line(0, 1000, &words(0, "直角の骨"));
            titles.draw(500).unwrap()
        };
        assert_eq!(shown("Arial", true), shown("Yu Gothic", false));
        let mut titles = started(true);
        titles.line(0, 1000, &words(0, "Hello"));
        assert!(titles.draw(500).is_some());
        titles.set_japanese(true);
        assert_eq!(titles.draw(500), None);
    }

    #[test]
    fn a_new_look_shows_at_once() {
        let mut titles = started(false);
        titles.line(0, 1000, &words(0, "Hello"));
        let before = titles.draw(100).unwrap();
        let mut styles = titles.styles();
        let main = styles.iter_mut().find(|style| style.name == "Main").unwrap();
        assert_eq!((main.size, main.alignment, main.margin_v, main.border), (60., 2, 40, 1));
        assert_eq!((main.color, main.back_color), (0xffff_ff00, 0x0000_0080));
        main.margin_v = 200;
        titles.set_styles(&styles);
        let moved = titles.draw(100).unwrap();
        assert_eq!(moved[0].y, before[0].y - 160);
        assert_eq!(moved[0].cover, before[0].cover);
        for alignment in 1..=9 {
            let main = styles.iter_mut().find(|style| style.name == "Main").unwrap();
            main.alignment = alignment;
            main.size = 90.;
            main.color = 0xff00_0000;
            titles.set_styles(&styles);
            assert_eq!(titles.styles(), styles);
            let pieces = titles.draw(100).unwrap();
            assert!(height(&pieces) > height(&before));
            assert!(pieces.iter().any(|piece| piece.color == [255, 0, 0, 255]));
        }
        titles.set_styles(&styles);
        assert_eq!(titles.draw(100), None);
        titles.line(2000, 1000, &words(1, "Later"));
        assert!(!titles.draw(2500).unwrap().is_empty());
    }

    #[test]
    fn a_line_with_its_own_margin_rises_with_its_style() {
        let own = |order: i32, text: &str| format!("{order},0,Main,,0,0,90,,{text}").into_bytes();
        let mut titles = started(false);
        titles.line(0, 1000, &own(0, "Hello"));
        let before = titles.draw(100).unwrap()[0].y;
        let mut styles = titles.styles();
        let mut raise = |titles: &mut Titles, to: i32| {
            styles.iter_mut().find(|style| style.name == "Main").unwrap().margin_v = to;
            titles.set_styles(&styles);
        };
        raise(&mut titles, 200);
        assert_eq!(titles.draw(100).unwrap()[0].y, before - 160);
        titles.line(2000, 1000, &own(1, "Hallo"));
        assert_eq!(titles.draw(2500).unwrap()[0].y, before - 160);
        raise(&mut titles, 40);
        assert_eq!(titles.draw(100).unwrap()[0].y, before);
        assert_eq!(titles.draw(2500).unwrap()[0].y, before);
    }

    #[test]
    fn colors_follow_the_matrix_the_script_was_made_for() {
        let red = |head: &str, own_order: bool, film: Option<Tones>| {
            let mut titles = Titles::new().unwrap();
            titles.room(FRAME, FRAME);
            let header = header("Arial").replace("Language: en", head);
            titles.start(header.as_bytes(), own_order).unwrap();
            titles.line(0, 1000, &words(0, "{\\1c&H0000C8&}Hello"));
            let before = titles.draw(100).unwrap();
            titles.set_film(film);
            let after = titles.draw(100).unwrap_or(before);
            after.into_iter().find(|piece| piece.color[0] > 100).unwrap().color
        };
        let (hd, plain, moved) = (Some(Tones::hd()), [200, 0, 0, 255], [217, 19, 0, 255]);
        assert_eq!(red("Language: en", true, hd), moved);
        assert_eq!(red("YCbCr Matrix: TV.601", true, hd), moved);
        assert_eq!(red("YCbCr Matrix: TV.709", true, hd), plain);
        assert_eq!(red("YCbCr Matrix: None", true, hd), plain);
        assert_eq!(red("Language: en", false, hd), plain);
        assert_eq!(red("Language: en", true, None), plain);
    }

    #[test]
    fn a_wide_shape_stretches_the_words() {
        let width = |storage| {
            let mut titles = started(true);
            titles.room(FRAME, storage);
            titles.line(0, 1000, &words(0, "Hello"));
            titles.draw(100).unwrap()[0].width as f64
        };
        let ratio = width((720, 480)) / width((1920, 1080));
        assert!((1.1..1.3).contains(&ratio), "{ratio}");
    }

    #[test]
    fn rubbish_does_no_harm() {
        let mut state = 0x1234_5678_9abc_def0_u64;
        let mut noise = |size: usize| -> Vec<u8> {
            let step = |_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 32) as u8
            };
            (0..size).map(step).collect()
        };
        for own_order in [true, false] {
            let mut titles = Titles::new().unwrap();
            assert_eq!(titles.draw(0), None);
            titles.line(0, 1000, b"0,0,Main,,0,0,0,,before the start");
            titles.set_styles(&[]);
            titles.add_font("", &noise(5000));
            titles.add_font("a\0b", b"OTTO");
            let mut broken = renamed_outfit("Yorutt");
            for at in (0..broken.len()).step_by(97) {
                broken[at] ^= 0x5a;
            }
            titles.add_font("broken.ttf", &broken);
            titles.add_font("half.ttf", &renamed_outfit("Yorutt")[..60_000]);
            let odd = b"[V4+ Styles]\nStyle:\nStyle: ,,,,,\nFormat:\n[Fonts]\nfontname: x\n!!".to_vec();
            for header in [vec![], noise(9000), odd] {
                titles.start(&header, own_order).unwrap();
                titles.room((0, 0), (0, 0));
                titles.line(0, 1000, &words(0, "no room"));
                titles.draw(10);
                titles.room((u32::MAX, 3), (1, u32::MAX));
                titles.draw(10);
                titles.room(FRAME, FRAME);
                for text in [&b""[..], b",", b",,,,,,,,", b"1", b"1,2,3", b"5,0,Main,,0,0,0,,\0\0"] {
                    titles.line(i64::MIN, i64::MAX, text);
                    titles.line(i64::MAX, i64::MIN, text);
                    titles.line(0, 1000, text);
                }
                for size in 1..200 {
                    titles.line(0, 1000, &noise(size));
                }
                titles.line(0, 1000, &words(9, "{\\fscx999999\\fs99999\\blur999\\p1}m 0 0 l 99999999 0 5 5{\\t(\\t("));
                titles.draw(i64::MIN);
                titles.draw(500);
                titles.draw(i64::MAX);
            }
        }
        let many = "Style: a\n".repeat(MOST_STYLES + 1);
        assert!(Titles::new().unwrap().start(many.as_bytes(), true).is_err());
    }

    #[test]
    fn slow_tricks_are_refused() {
        let mut titles = started(true);
        let hidden = "\u{feff}Style: a\n".repeat(MOST_STYLES + 1);
        assert!(titles.start(hidden.as_bytes(), true).is_err());
        let long = format!("[Events]\nFormat: {}Text\n", "a,".repeat(LARGEST_FORMAT));
        assert!(titles.start(long.as_bytes(), true).is_err());
        titles.line(0, 1000, &words(0, &"{".repeat(MOST_OPEN + 1)));
        titles.line(0, 1000, &words(1, &("{".repeat(MOST_OPEN + 1) + "\0}")));
        titles.line(0, 1000, &words(2, &"a".repeat(LARGEST_LINE)));
        assert_eq!(titles.lines(), 0);
    }

    #[test]
    fn endless_font_names_leave_the_others_working() {
        let mut titles = started(true);
        titles.line(0, 1000, &words(0, "Hello"));
        titles.line(2000, 1000, &words(1, "Hello"));
        let hello = titles.draw(100).unwrap();
        let names: String = (0..1500).map(|at| format!("{{\\fnZ{at}}}a")).collect();
        titles.line(1000, 1000, &words(2, &names));
        titles.draw(1500);
        assert_eq!(titles.draw(2500), Some(hello));
    }

    #[test]
    fn giant_shapes_do_not_eat_the_memory() {
        let mut titles = started(true);
        for order in 0..40 {
            let text = format!("{{\\blur{}\\bord90\\p1}}m 0 0 l 9000 0 9000 {} 0 9000", 20 + order, 9000 + order);
            titles.line(0, 1000, &words(order, &text));
        }
        for at in 0..3 {
            titles.draw(at * 100);
        }
        titles.start(header("Arial").as_bytes(), true).unwrap();
        titles.line(0, 1000, &words(0, "Hello"));
        titles.draw(100);
        titles.draw(2000);
        assert!(!titles.draw(100).unwrap().is_empty());
    }

    #[test]
    fn it_moves_between_threads() {
        let mut titles = started(true);
        titles.line(0, 1000, &words(0, "\u{65e5}\u{672c} Hello"));
        let here = titles.draw(100).unwrap();
        let mut titles = started(true);
        titles.line(0, 1000, &words(0, "\u{65e5}\u{672c} Hello"));
        assert_eq!(std::thread::spawn(move || titles.draw(100).unwrap()).join().unwrap(), here);
    }
}
