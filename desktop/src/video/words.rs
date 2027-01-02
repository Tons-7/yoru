use std::collections::HashSet;
use std::sync::Arc;

use anyhow::Result;

use super::av::{Media, Packet, TitleDecoder, Titled};
use super::files::{Script, is_japanese, says_japanese};
use super::piece::{Picture, Piece};
use super::subtitle_look::{Wish, restyle};
use super::titles::{Style, Titles};
use super::tones::Tones;

const MOST_TEXT: usize = 64 << 20;
const MOST_PICTURES: usize = 192 << 20;
const PLAIN_HEIGHT: f64 = 288.;
const LONGEST: f64 = 1e9;
pub const LOOK_BACK: f64 = 30.;

#[derive(Clone, Debug, PartialEq)]
pub enum Words {
    Shapes(Vec<Piece>),
    Pictures(Vec<Picture>),
}

impl Words {
    pub fn none() -> Arc<Self> {
        Arc::new(Self::Shapes(Vec::new()))
    }
}

#[derive(Clone, Debug)]
pub struct Own {
    pub track: i32,
    pub script: Arc<Script>,
}

impl PartialEq for Own {
    fn eq(&self, other: &Self) -> bool {
        self.track == other.track && Arc::ptr_eq(&self.script, &other.script)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    pub picked: Option<i32>,
    pub own: Vec<Own>,
    pub room: (u32, u32),
    pub storage: (u32, u32),
    pub film: Option<Tones>,
    pub wish: Wish,
    pub delay: f64,
    pub fonts: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct Line {
    at: i64,
    lasts: i64,
    text: Vec<u8>,
}

#[derive(Clone, Debug)]
struct Shown {
    at: f64,
    until: f64,
    untold: bool,
    words: Arc<Words>,
    size: usize,
}

#[derive(Default)]
struct Kept {
    lines: Vec<Line>,
    seen: HashSet<(i64, i64, Vec<u8>)>,
    shown: Vec<Shown>,
    newest: Option<f64>,
    size: usize,
}

struct Lane {
    track: i32,
    japanese: bool,
    decoder: TitleDecoder,
    earlier: TitleDecoder,
    kept: Kept,
}

pub struct Draft {
    fonts: Vec<(String, Vec<u8>)>,
    lanes: Vec<Lane>,
}

pub struct Writer {
    titles: Titles,
    lanes: Vec<Lane>,
    setting: Setting,
    made: Vec<Style>,
    height: f64,
    last: Arc<Words>,
}

fn whole_ms(seconds: f64) -> i64 {
    (seconds.clamp(-LONGEST, LONGEST) * 1000.).round() as i64
}

fn body(text: &[u8], own_order: bool) -> &[u8] {
    if own_order {
        return text;
    }
    text.iter().position(|byte| *byte == b',').map_or(text, |comma| &text[comma + 1..])
}

fn script_number(header: &str, name: &str) -> Option<f64> {
    header
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        .filter_map(|(_, value)| value.trim().parse::<f64>().ok())
        .find(|number| *number > 0.)
}

fn script_height(header: &[u8]) -> f64 {
    let header = String::from_utf8_lossy(header);
    let from_width = |width| if width == 1280. { 1024. } else { width * 3. / 4. };
    script_number(&header, "PlayResY")
        .or_else(|| script_number(&header, "PlayResX").map(from_width))
        .unwrap_or(PLAIN_HEIGHT)
}

impl Kept {
    fn line(&mut self, line: Line, own_order: bool) -> bool {
        let size = line.text.len() * 2;
        if self.size + size > MOST_TEXT || line.lasts <= 0 {
            return false;
        }
        if !self.seen.insert((line.at, line.lasts, body(&line.text, own_order).to_vec())) {
            return false;
        }
        self.size += size;
        self.lines.push(line);
        true
    }

    fn picture(&mut self, at: f64, lasts: Option<f64>, pictures: Vec<Picture>) -> (f64, f64) {
        let place = self.shown.partition_point(|shown| shown.at < at - 0.001);
        let next = self.shown[place..].iter().find(|shown| shown.at > at + 0.001).map_or(f64::MAX, |shown| shown.at);
        let until = lasts.map_or(next, |lasts| (at + lasts).min(next));
        if self.shown.get(place).is_some_and(|shown| shown.at <= at + 0.001) {
            return (at, at);
        }
        if let Some(before) = place.checked_sub(1).map(|place| &mut self.shown[place]) {
            before.until = before.until.min(at);
        }
        let size = pictures.iter().map(|picture| picture.pixels.len()).sum();
        self.size += size;
        let untold = lasts.is_none();
        self.shown.insert(place, Shown { at, until, untold, words: Arc::new(Words::Pictures(pictures)), size });
        self.newest = Some(at);
        self.trim(at);
        (at, until)
    }

    fn close_open(&mut self) {
        let newest = self.newest.take();
        let open = |shown: &&mut Shown| shown.until == f64::MAX || shown.untold && Some(shown.at) == newest;
        for shown in self.shown.iter_mut().filter(open) {
            shown.until = shown.until.min(shown.at + LOOK_BACK);
        }
    }

    fn trim(&mut self, near: f64) {
        while self.size > MOST_PICTURES && self.shown.len() > 1 {
            let far = |shown: &Shown| (shown.at - near).abs();
            let last = self.shown.len() - 1;
            let gone = if far(&self.shown[0]) > far(&self.shown[last]) { 0 } else { last };
            self.size -= self.shown.remove(gone).size;
        }
    }

    fn at(&self, seconds: f64) -> Option<Arc<Words>> {
        let place = self.shown.partition_point(|shown| shown.at <= seconds);
        let shown = &self.shown[place.checked_sub(1)?];
        (seconds < shown.until).then(|| shown.words.clone())
    }
}

impl Setting {
    fn own(&self) -> Option<&Own> {
        self.own.iter().find(|own| Some(own.track) == self.picked)
    }
}

impl Draft {
    pub fn new(media: &mut Media, tracks: &[i32]) -> Self {
        let known = media.tracks();
        let lanes = tracks
            .iter()
            .filter_map(|track| {
                let (decoder, earlier) = (media.titles(*track).ok()?, media.titles(*track).ok()?);
                let japanese = known.iter().any(|one| one.index == *track && says_japanese(&one.language));
                Some(Lane { track: *track, japanese, decoder, earlier, kept: Kept::default() })
            })
            .collect();
        Self { fonts: media.fonts(), lanes }
    }

    pub fn wants(&self, picked: Option<i32>) -> Vec<(i32, bool)> {
        self.lanes.iter().map(|lane| (lane.track, !lane.decoder.pictures() || picked == Some(lane.track))).collect()
    }

    pub fn drawn(&self) -> Vec<i32> {
        self.lanes.iter().filter(|lane| lane.decoder.pictures()).map(|lane| lane.track).collect()
    }

    pub fn writer(self) -> Result<Writer> {
        let mut titles = Titles::new()?;
        for (name, data) in &self.fonts {
            titles.add_font(name, data);
        }
        Ok(Writer {
            titles,
            lanes: self.lanes,
            setting: Setting::default(),
            made: Vec::new(),
            height: PLAIN_HEIGHT,
            last: Words::none(),
        })
    }
}

impl Writer {
    pub fn jumped(&mut self) {
        for lane in &mut self.lanes {
            lane.decoder.flush();
            lane.earlier.flush();
            lane.kept.close_open();
        }
    }

    pub fn read(&mut self, track: i32, packet: &Packet, earlier: bool) -> Option<(f64, f64)> {
        let picked = self.setting.picked == Some(track);
        let lane = self.lanes.iter_mut().find(|lane| lane.track == track)?;
        let own_order = lane.decoder.own_order();
        let mut span: Option<(f64, f64)> = None;
        let decoder = if earlier { &mut lane.earlier } else { &mut lane.decoder };
        for titled in decoder.decode(packet) {
            let (from, to) = match titled {
                Titled::Line { at, lasts, text } => {
                    let line = Line { at: whole_ms(at), lasts: whole_ms(lasts), text };
                    if !lane.kept.line(line.clone(), own_order) {
                        continue;
                    }
                    if picked {
                        self.titles.line(line.at, line.lasts, &line.text);
                    }
                    (at, at + lasts)
                }
                Titled::Pictures { at, lasts, pictures } => lane.kept.picture(at, lasts, pictures),
            };
            span = Some(span.map_or((from, to), |(first, last)| (first.min(from), last.max(to))));
        }
        let delay = self.setting.delay;
        span.filter(|_| picked).map(|(from, to)| (from + delay, to + delay))
    }

    pub fn adjust(&mut self, setting: Setting) -> Result<()> {
        let before = std::mem::replace(&mut self.setting, setting);
        let own = before.own() != self.setting.own();
        let switched = own || (before.picked, before.fonts) != (self.setting.picked, self.setting.fonts);
        if self.setting.room != before.room || self.setting.storage != before.storage {
            self.titles.room(self.setting.room, self.setting.storage);
        }
        self.titles.set_film(self.setting.film);
        if switched {
            self.last = Words::none();
            if let Err(error) = self.start() {
                self.setting.picked = None;
                return Err(error);
            }
        }
        if switched || self.setting.wish != before.wish {
            self.titles.set_styles(&restyle(&self.made, &self.setting.wish, self.height));
        }
        Ok(())
    }

    fn start(&mut self) -> Result<()> {
        self.made = Vec::new();
        if let Some(Own { script, .. }) = self.setting.own() {
            self.titles.set_japanese(is_japanese(script, ""));
            self.titles.start(&script.header, script.own_order)?;
            self.height = script_height(&script.header);
            self.made = self.titles.styles();
            for (at, lasts, text) in &script.lines {
                self.titles.line(*at, *lasts, text);
            }
            return Ok(());
        }
        let picked = self.setting.picked;
        let lane = self.lanes.iter().find(|lane| Some(lane.track) == picked && !lane.decoder.pictures());
        let Some(lane) = lane else { return Ok(()) };
        let header = lane.decoder.header();
        self.titles.set_japanese(lane.japanese);
        self.titles.start(&header, lane.decoder.own_order())?;
        self.height = script_height(&header);
        self.made = self.titles.styles();
        for line in &lane.kept.lines {
            self.titles.line(line.at, line.lasts, &line.text);
        }
        Ok(())
    }

    pub fn draw(&mut self, seconds: f64) -> Arc<Words> {
        let lane = self.lanes.iter().find(|lane| Some(lane.track) == self.setting.picked);
        if lane.is_none() && self.setting.own().is_none() {
            return self.last.clone();
        }
        let seconds = seconds - self.setting.delay;
        if let Some(lane) = lane.filter(|lane| lane.decoder.pictures()) {
            match lane.kept.at(seconds) {
                Some(words) => self.last = words,
                None if *self.last != Words::Shapes(Vec::new()) => self.last = Words::none(),
                None => {}
            }
        } else if self.setting.room.0 > 0
            && self.setting.room.1 > 0
            && let Some(pieces) = self.titles.draw(whole_ms(seconds))
        {
            self.last = Arc::new(Words::Shapes(pieces));
        }
        self.last.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at: i64, text: &str) -> Line {
        Line { at, lasts: 2000, text: text.as_bytes().to_vec() }
    }

    fn picture(x: i32) -> Vec<Picture> {
        vec![Picture { x, ..Picture::default() }]
    }

    const SCRIPT: &str = "[Script Info]\nPlayResX: 1280\nPlayResY: 720\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\n\
                          Style: Main,Arial,60\n[Events]\nDialogue: 0,0:00:01.00,0:00:09.00,Main,,0,0,0,,Hello\n";

    fn script_of(text: &str) -> Arc<Script> {
        Arc::new(super::super::files::read("a.ass", text.as_bytes()).unwrap())
    }

    fn setting(picked: Option<i32>, script: &Arc<Script>) -> Setting {
        let own = [1, 2].map(|track| Own { track, script: script.clone() }).to_vec();
        Setting { picked, own, room: (1280, 720), storage: (1280, 720), ..Setting::default() }
    }

    fn writer() -> Writer {
        Draft { fonts: Vec::new(), lanes: Vec::new() }.writer().unwrap()
    }

    #[test]
    fn a_standing_line_comes_back_after_off_and_on_and_after_a_switch() {
        let (script, mut writer) = (script_of(SCRIPT), writer());
        writer.adjust(setting(Some(1), &script)).unwrap();
        let hello = writer.draw(2.);
        assert_ne!(*hello, *Words::none());
        writer.adjust(setting(None, &script)).unwrap();
        assert_eq!(*writer.draw(2.), *Words::none());
        writer.adjust(setting(Some(1), &script)).unwrap();
        assert_eq!(*writer.draw(2.), *hello);
        writer.adjust(setting(Some(2), &script)).unwrap();
        assert_eq!(*writer.draw(2.), *hello);
    }

    #[test]
    fn a_script_that_does_not_start_loses_no_other_setting() {
        let (script, mut writer) = (script_of(SCRIPT), writer());
        let bad = Script { header: "Style: a\n".repeat(6000).into(), ..(*script).clone() };
        assert!(writer.adjust(setting(Some(1), &Arc::new(bad))).is_err());
        assert_eq!(*writer.draw(2.), *Words::none());
        writer.adjust(setting(Some(1), &script)).unwrap();
        assert_ne!(*writer.draw(2.), *Words::none());
    }

    #[test]
    fn a_line_read_twice_is_kept_once() {
        let mut kept = Kept::default();
        assert!(kept.line(line(1000, "0,0,Default,,0,0,0,,Hello"), false));
        assert!(!kept.line(line(1000, "7,0,Default,,0,0,0,,Hello"), false));
        assert!(kept.line(line(1000, "8,0,Default,,0,0,0,,Bye"), false));
        assert_eq!(kept.lines.len(), 2);
    }

    #[test]
    fn doubled_lines_of_a_real_script_stay_doubled() {
        let mut kept = Kept::default();
        assert!(kept.line(line(1000, "4,0,Sign,,0,0,0,,Shop"), true));
        assert!(kept.line(line(1000, "5,0,Sign,,0,0,0,,Shop"), true));
        assert!(!kept.line(line(1000, "5,0,Sign,,0,0,0,,Shop"), true));
    }

    #[test]
    fn a_picture_stays_until_the_next_one() {
        let mut kept = Kept::default();
        kept.picture(1., None, picture(1));
        kept.picture(4., None, Vec::new());
        assert!(kept.at(0.5).is_none());
        assert_eq!(*kept.at(3.9).unwrap(), Words::Pictures(picture(1)));
        assert_eq!(*kept.at(4.5).unwrap(), Words::Pictures(Vec::new()));
        kept.picture(2., Some(0.5), picture(2));
        assert_eq!(*kept.at(1.5).unwrap(), Words::Pictures(picture(1)));
        assert_eq!(*kept.at(2.2).unwrap(), Words::Pictures(picture(2)));
        assert!(kept.at(3.).is_none());
        kept.picture(2., Some(0.5), picture(9));
        assert_eq!(kept.shown.len(), 3);
    }

    #[test]
    fn a_picture_read_last_before_a_jump_ends_before_a_later_known_one() {
        let mut kept = Kept::default();
        kept.picture(200., None, picture(1));
        kept.picture(50., None, picture(1));
        assert!(kept.at(85.).is_some());
        kept.close_open();
        assert!(kept.at(60.).is_some() && kept.at(85.).is_none() && kept.at(205.).is_some());
    }

    #[test]
    fn a_picture_without_an_end_does_not_stay_for_good_after_a_jump() {
        let mut kept = Kept::default();
        kept.picture(5., None, picture(1));
        assert!(kept.at(60.).is_some());
        kept.close_open();
        assert!(kept.at(34.).is_some() && kept.at(60.).is_none());
        kept.picture(8., None, Vec::new());
        assert_eq!(*kept.at(20.).unwrap(), Words::Pictures(Vec::new()));
    }

    #[test]
    fn far_pictures_go_first_when_memory_is_full() {
        let big = |x| vec![Picture { x, pixels: vec![0; MOST_PICTURES / 3], ..Picture::default() }];
        let mut kept = Kept::default();
        for at in 1..=5 {
            kept.picture(at as f64 * 10., None, big(at));
        }
        assert!(kept.size <= MOST_PICTURES);
        assert_eq!(kept.shown.first().map(|shown| shown.at), Some(30.));
    }

    #[test]
    fn the_script_says_how_tall_it_is() {
        assert_eq!(script_height(b"[Script Info]\r\nPlayResX: 1920\r\nPlayResY: 1080\r\n"), 1080.);
        assert_eq!(script_height(b"[Script Info]\nPlayResY: 0\n"), PLAIN_HEIGHT);
        assert_eq!(script_height(b""), PLAIN_HEIGHT);
        assert_eq!(script_height(b"playresy : 720"), 720.);
        assert_eq!(script_height(b"PlayResX: 1920"), 1440.);
        assert_eq!(script_height(b"PlayResX: 1280"), 1024.);
    }
}
