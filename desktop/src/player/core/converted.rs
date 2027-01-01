use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, Focusable, Subscription, WeakEntity, Window, div};

use super::{Core, ON_MOBILE};
use crate::look::{self, Words as _, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::controls::switch;
use crate::parts::layers;
use crate::player::device;
use crate::player::panels::Track as Named;
use crate::player::wires::{language, track_name};
use crate::rules::options::{AwayWords, Sitting, kept_answer};
use crate::server::stream::{Plan, Stream, Subtitle};
use crate::server::{Client, Reply};
use crate::video::files::{self, Script};
use crate::video::{AnyTrack, WithDub};

pub const SERVED: i32 = 800_000;
const STALL: i64 = 2_000;
const LONG: i64 = 20_000;
const WITHIN: i64 = 90_000;
const AFTER_SEEK: i64 = 3_000;
const LONGEST_TICK: i64 = 1_000;
const EARLIEST: f64 = 10.;
const STEADY: i64 = 60_000;
const READ_EVERY: i64 = 1_000;
const READS_KEPT: i64 = 30_000;
const LEAST_PACED: i64 = 5_000;
const BEHIND: f64 = 6.;
const MEASURED: usize = 3;
const LEAST_MEASURED: usize = 100_000;
const FONT_TURNS: usize = 40;
const MOST_FONTS: usize = 40 << 20;
const FONT_LINE: usize = 80;
const REMEMBER: &str = "Remember on this device";
const EVENTS: &[u8] = b"[Events]";
const PICTURES: [&str; 4] = ["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"];
const SIGNS: [&str; 5] = ["sign", "signs", "song", "songs", "forced"];
const WHOLE: [&str; 4] = ["full", "dialog", "dialogue", "complete"];

#[derive(Default)]
pub struct Line {
    last: i64,
    since: Option<i64>,
    counted: bool,
    sought: Option<i64>,
    stalls: Vec<i64>,
    steady: i64,
    reads: Vec<(i64, f64)>,
}

impl Line {
    pub fn sought(&mut self, now: i64) {
        self.sought = Some(now);
        self.since = None;
        self.reads.clear();
    }

    pub fn read(&mut self, to: f64, now: i64) {
        if self.sought.is_some_and(|at| now - at < READ_EVERY) {
            return;
        }
        if self.reads.last().is_some_and(|last| to < last.1) {
            self.reads.clear();
        }
        if to > 0. && self.reads.last().is_none_or(|last| now - last.0 >= READ_EVERY) {
            self.reads.retain(|read| now - read.0 <= READS_KEPT);
            self.reads.push((now, to));
        }
    }

    pub fn pace(&self) -> Option<f64> {
        let (first, last) = (self.reads.first()?, self.reads.last()?);
        let passed = last.0 - first.0;
        (passed >= LEAST_PACED).then(|| (last.1 - first.1) * 1000. / passed as f64)
    }

    pub fn is_slow(&mut self, waiting: bool, playing: bool, seconds: f64, now: i64) -> bool {
        let passed = (now - std::mem::replace(&mut self.last, now)).clamp(0, LONGEST_TICK);
        if !waiting {
            self.since = None;
            self.steady += if playing { passed } else { 0 };
            return false;
        }
        self.steady = 0;
        let since = self.since.unwrap_or_else(|| {
            self.counted = seconds <= EARLIEST || self.sought.is_some_and(|at| now - at < AFTER_SEEK);
            now
        });
        self.since = Some(since);
        if now - since >= LONG {
            return true;
        }
        if self.counted || now - since < STALL {
            return false;
        }
        self.counted = true;
        self.stalls.retain(|at| now - at < WITHIN);
        self.stalls.push(now);
        self.stalls.len() > 1
    }

    pub fn is_steady(&self, lowerings: u32) -> bool {
        self.steady >= steady_for(lowerings)
    }

    pub fn measured(&mut self, lowerings: u32) {
        self.steady = self.steady.min(steady_for(lowerings) - STEADY);
    }
}

fn steady_for(lowerings: u32) -> i64 {
    STEADY << lowerings.saturating_sub(1).min(10)
}

fn segments(playlist: &str, at: f64) -> Vec<&str> {
    let (mut end, mut lasts) = (0., 0.);
    let mut all = Vec::new();
    for line in playlist.lines().map(str::trim) {
        if let Some(told) = line.strip_prefix("#EXTINF:") {
            lasts = told.split(',').next().and_then(|number| number.trim().parse().ok()).unwrap_or_default();
        } else if !line.is_empty() && !line.starts_with('#') {
            end += lasts;
            if end <= at - BEHIND {
                all.push(line);
            }
        }
    }
    all.split_off(all.len().saturating_sub(MEASURED))
}

pub fn line_speed(yoru: &Client, playlist: &str, at: f64) -> Option<f64> {
    let text = yoru.text(playlist).ok()?;
    let folder = &playlist[..=playlist.rfind('/')?];
    let begun = Instant::now();
    let mut bytes = 0;
    for name in segments(&text, at) {
        bytes += yoru.within(30).raw(&format!("{folder}{name}")).ok()?.bytes.len();
    }
    (bytes >= LEAST_MEASURED).then(|| bytes as f64 * 8. / begun.elapsed().as_secs_f64().max(0.001))
}

pub fn is_film(track: &AnyTrack) -> bool {
    format!("{:?}", track.kind) == "Video"
}

pub fn is_sound(track: &AnyTrack) -> bool {
    format!("{:?}", track.kind) == "Sound"
}

pub fn is_pictures(track: &AnyTrack) -> bool {
    PICTURES.contains(&track.codec.as_str())
}

fn says(title: &str, words: &[&str]) -> bool {
    title.to_lowercase().split(|letter: char| !letter.is_alphanumeric()).any(|word| words.contains(&word))
}

fn titled_signs(track: &Subtitle) -> bool {
    says(&track.title, &SIGNS) && !says(&track.title, &WHOLE)
}

fn signs_only(track: &Subtitle, all: &[Subtitle]) -> bool {
    let ordinary = |other: &Subtitle| {
        !other.forced && !titled_signs(other) && language(&other.language) == language(&track.language)
    };
    titled_signs(track) || track.forced && !says(&track.title, &WHOLE) && all.iter().any(ordinary)
}

fn spoken(tag: &str, title: &str) -> Option<String> {
    let known = |word: &str| language(word).filter(|name| *name != word.to_uppercase());
    let mut words = title.split(|letter: char| !letter.is_ascii_alphabetic()).filter(|word| word.len() > 2);
    language(tag).or_else(|| words.find_map(known))
}

pub fn best<'a>(made: &'a Stream, languages: &[String], with_dub: WithDub) -> Option<&'a Subtitle> {
    let heard = usize::try_from(made.audio_track).ok().and_then(|at| made.audio.get(at));
    let heard = heard.and_then(|track| spoken(&track.language, &track.title));
    let understood = heard.is_some() && languages.iter().any(|code| language(code) == heard);
    let mut all: Vec<&Subtitle> = made.subtitles.iter().collect();
    all.sort_by_key(|track| (track.pictures, signs_only(track, &made.subtitles), !track.default));
    let find = |signs: bool| {
        languages.iter().find_map(|code| {
            let fits = |track: &&&Subtitle| {
                spoken(&track.language, &track.title) == language(code)
                    && (!signs || signs_only(track, &made.subtitles))
            };
            all.iter().find(fits).copied()
        })
    };
    match with_dub {
        WithDub::Off if understood => None,
        WithDub::Signs if understood => find(true),
        _ => find(false).or_else(|| all.first().copied()),
    }
}

fn named(all: &[(i64, &str, &str)]) -> Vec<Named> {
    let shared = |tag: &str| all.iter().filter(|(_, other, _)| language(other) == language(tag)).nth(1).is_some();
    let made = all.iter().zip(1..).filter_map(|((index, tag, title), at)| {
        let name = track_name(tag, title, at, shared(tag)).into();
        Some(Named { id: i32::try_from(*index).ok()?, name, language: tag.to_string(), pictures: false })
    });
    made.collect()
}

pub fn sounds(made: &Stream) -> Vec<Named> {
    let all: Vec<_> =
        made.audio.iter().map(|track| (track.index, track.language.as_str(), track.title.as_str())).collect();
    named(&all)
}

pub fn words(made: &Stream) -> Vec<Named> {
    let text = made.subtitles.iter().filter(|track| !track.pictures);
    let all: Vec<_> = text.map(|track| (track.index, track.language.as_str(), track.title.as_str())).collect();
    named(&all)
}

pub fn unshown(made: &Stream) -> Vec<String> {
    let pictures = made.subtitles.iter().filter(|track| track.pictures).map(|track| &track.language);
    pictures.chain(&made.unshown_subtitles).cloned().collect()
}

pub fn method(plan: &Plan, step: &str) -> String {
    match plan.video_copy {
        true => "Picture as it is, sound made smaller by the Yoru PC".into(),
        false => format!("Converted to {step}p by the Yoru PC"),
    }
}

pub fn script(yoru: &Client, url: &str, at: f64) -> Reply<Option<Script>> {
    let text = yoru.within(120).text(&format!("{url}?at={}", at.max(0.) as i64))?;
    Ok(files::read("These subtitles", text.as_bytes()).ok())
}

fn encode(name: &str, bytes: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(format!("fontname: {name}\n").as_bytes());
    let mut wide = 0;
    for part in bytes.chunks(3) {
        let byte = |at: usize| part.get(at).map_or(0, |byte| u32::from(*byte));
        let whole = byte(0) << 16 | byte(1) << 8 | byte(2);
        for turn in 0..=part.len() {
            let letter = (whole >> (18 - 6 * turn) & 63) as u8 + 33;
            if wide >= FONT_LINE && letter != b'[' {
                out.push(b'\n');
                wide = 0;
            }
            out.push(letter);
            wide += 1;
        }
    }
    out.push(b'\n');
}

pub fn fonts(yoru: &Client, id: &str, gone: &AtomicBool, beat: &dyn Fn()) -> Option<Vec<u8>> {
    for _ in 0..FONT_TURNS {
        beat();
        if gone.load(Ordering::Acquire) {
            return None;
        }
        let told = yoru.fonts(id).ok()?;
        if !told.ready {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        let mut all = Vec::new();
        for font in told.fonts {
            beat();
            if gone.load(Ordering::Acquire) {
                return None;
            }
            let Ok(file) = yoru.raw(&font.url) else { continue };
            if all.len() + file.bytes.len() / 2 * 3 < MOST_FONTS {
                encode(&font.name, &file.bytes, &mut all);
            }
        }
        return Some(all);
    }
    None
}

pub fn with_fonts(script: Script, fonts: &[u8]) -> Script {
    let place = script.header.windows(EVENTS.len()).rposition(|part| part.eq_ignore_ascii_case(EVENTS));
    let Some(place) = place.filter(|_| !fonts.is_empty()) else { return script };
    let (before, after) = script.header.split_at(place);
    let header = [before, b"[Fonts]\n", fonts, b"\n", after].concat();
    Script { header, ..script }
}

pub struct Asks {
    words: AwayWords,
    core: WeakEntity<Core>,
    focus: FocusHandle,
    keeps: bool,
    _settled: Option<Subscription>,
}

impl Focusable for Asks {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Asks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let keeps = self.keeps;
        let asks = cx.weak_entity();
        let remember = move |on: bool, _: &mut Window, cx: &mut App| {
            asks.update(cx, |asks, cx| {
                asks.keeps = on;
                cx.notify();
            })
            .ok();
        };
        let remembers = self.words.remembers.then(|| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(u(12.))
                .child(div().label_words().text_color(look.text).child(REMEMBER))
                .child(switch("away-remember", REMEMBER, keeps).on_change(remember))
        });
        let buttons = self.words.buttons.iter().enumerate().map(|(at, (words, sitting))| {
            let (core, sitting) = (self.core.clone(), *sitting);
            let made = button(("away", at), *words).tall();
            let made = if at == 0 { made.main().focus(&self.focus) } else { made };
            made.on_click(move |_, window, cx| {
                answer(&core, sitting, keeps, cx);
                layers::close(window, cx);
            })
        });
        div()
            .flex()
            .flex_col()
            .gap(u(20.))
            .child(div().body_words().text_color(look.body).child(self.words.text.clone()))
            .children(remembers)
            .child(div().flex().flex_wrap().gap(u(8.)).children(buttons))
    }
}

fn answer(core: &WeakEntity<Core>, sitting: Option<Sitting>, keeps: bool, cx: &mut App) {
    if let Some(sitting) = sitting {
        if keeps {
            device::keep(ON_MOBILE, kept_answer(sitting), cx);
        }
        core.update(cx, |core, cx| core.sit(sitting, cx)).ok();
    }
}

pub fn ask(words: AwayWords, core: WeakEntity<Core>, window: &mut Window, cx: &mut App) {
    let title = words.title;
    let asked = cx.new(|cx| Asks { words, core: core.clone(), focus: cx.focus_handle(), keeps: false, _settled: None });
    let id = layers::dialog(title, asked.clone(), 480., window, cx);
    if let Some(core) = core.upgrade() {
        let settled = window.observe(&core, cx, move |core, window, cx| {
            if !core.read(cx).asks() {
                layers::close_one(id, window, cx);
            }
        });
        asked.update(cx, |asked, _| asked._settled = Some(settled));
    }
    let closed = move |window: &mut Window, cx: &mut App| {
        if core.update(cx, Core::not_now).unwrap_or(false) {
            nav::stop(window, cx);
        }
    };
    layers::when_closed(id, closed, window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::stream::Track;

    fn runs(line: &mut Line, waiting: bool, from: i64, to: i64) -> bool {
        (from..to).step_by(250).filter(|now| line.is_slow(waiting, true, 60., *now)).count() > 0
    }

    #[test]
    fn two_stalls_soon_after_each_other_mean_a_slow_line() {
        let mut line = Line::default();
        assert!(!runs(&mut line, true, 0, 3_000) && !runs(&mut line, false, 3_000, 30_000));
        assert!(runs(&mut line, true, 30_000, 33_000));
        let mut far = Line::default();
        assert!(!runs(&mut far, true, 0, 3_000) && !runs(&mut far, false, 3_000, 100_000));
        assert!(!runs(&mut far, true, 100_000, 103_000));
    }

    #[test]
    fn waiting_after_a_seek_counts_only_when_it_is_long() {
        let mut line = Line::default();
        for from in [0, 30_000] {
            line.sought(from);
            assert!(!runs(&mut line, true, from, from + 5_000) && !runs(&mut line, false, from + 5_000, from + 6_000));
        }
        line.sought(60_000);
        assert!(runs(&mut line, true, 60_000, 81_000));
    }

    #[test]
    fn the_pace_is_what_arrived_lately_and_starts_over_after_a_seek() {
        let mut line = Line::default();
        for second in 0..60 {
            let to = if second < 20 { second * 4 } else { 80 + (second - 20) / 2 };
            line.read(f64::from(to), i64::from(second) * 1000);
        }
        assert!(line.pace().is_some_and(|pace| (0.4..0.6).contains(&pace)));
        line.sought(60_000);
        assert_eq!(line.pace(), None);
        line.read(10., 60_500);
        line.read(300., 62_000);
        assert_eq!(line.pace(), None);
        line.read(312., 68_000);
        assert_eq!(line.pace(), Some(2.));
        line.read(40., 69_000);
        assert_eq!(line.pace(), None);
    }

    #[test]
    fn each_lowering_waits_twice_as_long_before_going_up() {
        let mut line = Line::default();
        runs(&mut line, false, 0, 61_000);
        assert!(line.is_steady(1) && !line.is_steady(2));
        line.measured(1);
        assert!(!line.is_steady(1));
        runs(&mut line, false, 61_000, 122_000);
        assert!(line.is_steady(1));
        runs(&mut line, true, 122_000, 122_500);
        assert!(!line.is_steady(1));
    }

    #[test]
    fn the_last_whole_pieces_behind_the_place_are_measured() {
        let list = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4?g=2\"\n#EXTINF:6.0,\n0.mp4?g=2\n#EXTINF:6.0,\n1.mp4?g=2\n\
            #EXTINF:6.0,\n2.mp4?g=2\n#EXTINF:6.0,\n3.mp4?g=2\n#EXTINF:6.0,\n4.mp4?g=2\n#EXT-X-ENDLIST\n";
        assert_eq!(segments(list, 31.), ["1.mp4?g=2", "2.mp4?g=2", "3.mp4?g=2"]);
        assert!(segments(list, 5.).is_empty());
    }

    fn subtitle(index: i64, language: &str, title: &str) -> Subtitle {
        Subtitle { index, language: language.into(), title: title.into(), ..Subtitle::default() }
    }

    #[test]
    fn served_subtitles_are_chosen_as_in_the_file() {
        let sound = |language: &str| vec![Track { index: 1, language: language.into(), ..Track::default() }];
        let pictures = Subtitle { pictures: true, default: true, ..subtitle(5, "eng", "") };
        let subtitles = vec![
            pictures.clone(),
            subtitle(2, "eng", "Signs & Songs"),
            subtitle(3, "eng", "Full"),
            subtitle(4, "spa", ""),
        ];
        let made = Stream { audio: sound("jpn"), subtitles, ..Stream::default() };
        let picks = |made: &Stream, code: &str, with_dub| best(made, &[code.to_string()], with_dub).map(|it| it.index);
        assert_eq!(picks(&made, "en", WithDub::Signs), Some(3));
        assert_eq!(picks(&made, "es", WithDub::Signs), Some(4));
        let dub = Stream { audio: sound("eng"), ..made.clone() };
        assert_eq!(picks(&dub, "en", WithDub::Signs), Some(2));
        assert_eq!(picks(&dub, "en", WithDub::Off), None);
        assert_eq!(words(&made).len(), 3);
        assert_eq!(unshown(&made), ["eng"]);
        let only = Stream { subtitles: vec![pictures], ..made };
        assert!(best(&only, &["en".to_string()], WithDub::Same).is_some_and(|track| track.pictures));
    }

    #[test]
    fn fonts_go_before_the_lines() {
        let mut fonts = Vec::new();
        encode("a.ttf", &[0, 1, 0, 255], &mut fonts);
        assert_eq!(fonts, b"fontname: a.ttf\n!!%!`Q\n");
        let script =
            Script { header: b"[Script Info]\n[Events]\nFormat: Text\n".to_vec(), lines: vec![], own_order: false };
        let made = with_fonts(script.clone(), b"fontname: a\n!!\n");
        assert_eq!(made.header, b"[Script Info]\n[Fonts]\nfontname: a\n!!\n\n[Events]\nFormat: Text\n");
        assert_eq!(with_fonts(script.clone(), b""), script);
    }
}
