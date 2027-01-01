pub const LEAD: f64 = 0.034;
const LATE: f64 = 0.03;
const NOTICED: f64 = 0.008;
const FROZEN: f64 = 0.25;
const HAIR: f64 = 0.002;
const UNHEARD: f64 = 0.04;
const PLAIN_FRAME: f64 = 1. / 24.;
const SOUND_START: f64 = 0.12;
const REFILL: f64 = 2.;
const PICTURE_AHEAD: f64 = 4.;
const SOUND_AHEAD: f64 = 2.;
const MOST_SOUND: f64 = 20.;
const MOST_BYTES: usize = 64 << 20;
const QUIET: f64 = 3.;
const LARGEST_CANVAS: u64 = 3_700_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Other,
    H264,
    Hevc,
    Av1,
    Vp9,
    Older(i32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Light {
    #[default]
    Plain,
    Pq,
    Hlg,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FilmShape {
    pub kind: Kind,
    pub tag: u32,
    pub size: (u32, u32),
    pub shown: (u32, u32),
    pub depth: i32,
    pub subsampled: bool,
    pub dolby_only: bool,
    pub bt2020: bool,
    pub light: Light,
    pub full_range: bool,
    pub rate: f64,
    pub setup: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Wait(f64),
    Show(f64),
    Drop,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Fill {
    pub landed: bool,
    pub pictures: bool,
    pub pictures_over: bool,
    pub seen_until: f64,
    pub sound: bool,
    pub sound_over: bool,
    pub sound_ahead: f64,
    pub read_ahead: f64,
    pub all_read: bool,
    pub full: bool,
    pub dry: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Kind {
    pub fn mime(self) -> &'static str {
        match self {
            Self::H264 => "video/avc",
            Self::Hevc => "video/hevc",
            Self::Av1 => "video/av01",
            Self::Vp9 => "video/x-vnd.on2.vp9",
            Self::Older(_) | Self::Other => "",
        }
    }
}

impl FilmShape {
    pub fn lasts(&self) -> f64 {
        if self.rate > 1. && self.rate < 1000. { 1. / self.rate } else { PLAIN_FRAME }
    }

    pub fn name(&self) -> String {
        let name = match self.kind {
            Kind::H264 => "H.264",
            Kind::Hevc => "HEVC",
            Kind::Av1 => "AV1",
            Kind::Vp9 => "VP9",
            Kind::Older(_) => "older",
            Kind::Other => return "this format".to_string(),
        };
        if self.depth > 8 { format!("{name} {}-bit", self.depth) } else { name.to_string() }
    }

    pub fn refused(&self) -> Option<String> {
        let whole = self.size.0 > 0 && self.size.1 > 0;
        if self.kind == Kind::Other || !whole {
            return Some("Yoru can't play this video format on a phone yet.".to_string());
        }
        if self.dolby_only {
            return Some("This video is Dolby Vision only. Pick another release.".to_string());
        }
        if self.needs_own() && !self.can_be_own() {
            return Some(format!("Phones can't play {} video like this. Pick another release.", self.name()));
        }
        None
    }

    pub fn needs_own(&self) -> bool {
        matches!(self.kind, Kind::Older(_)) || (self.kind == Kind::H264 && self.depth > 8) || !self.subsampled
    }

    pub fn can_be_own(&self) -> bool {
        let known = matches!(self.kind, Kind::H264 | Kind::Hevc | Kind::Vp9 | Kind::Older(_));
        known && self.light == Light::Plain && self.depth <= 12
    }

    pub fn largest_packet(&self) -> i32 {
        (self.size.0 as u64 * self.size.1 as u64 * 3 / 4).clamp(2 << 20, 32 << 20) as i32
    }
}

pub fn step(early: f64, since_shown: f64) -> Step {
    if early > LEAD {
        Step::Wait(early - LEAD)
    } else if early < -LATE && since_shown < FROZEN {
        Step::Drop
    } else {
        Step::Show(early.max(0.))
    }
}

pub fn is_late(early: f64) -> bool {
    early < -NOTICED
}

pub fn held_back(clock: f64, sound_from: f64, sound_ahead: f64) -> Option<f64> {
    let most = sound_from + UNHEARD;
    (sound_ahead > 0. && clock > most).then_some(most)
}

pub fn reached(at: f64, lasts: f64, target: f64) -> bool {
    at + lasts > target + HAIR
}

impl Fill {
    pub fn can_start(&self) -> bool {
        let filled = !self.dry || self.all_read || self.full || self.read_ahead >= REFILL;
        self.landed && filled && (!self.sound || self.sound_over || self.sound_ahead >= SOUND_START)
    }

    pub fn is_over(&self, now: f64) -> bool {
        let heard = !self.sound || (self.sound_over && self.sound_ahead <= 0.);
        self.landed && self.pictures_over && now >= self.seen_until && heard
    }

    pub fn is_starved(&self, now: f64) -> bool {
        let unseen = !self.pictures && !self.pictures_over && now > self.seen_until + FROZEN;
        let unheard = self.sound && !self.sound_over && self.sound_ahead <= 0.;
        unseen || unheard
    }
}

pub fn has_enough(picture_ahead: f64, sound_ahead: Option<f64>, bytes: usize) -> bool {
    let sound = sound_ahead.unwrap_or(f64::MAX);
    bytes >= MOST_BYTES
        || (picture_ahead >= PICTURE_AHEAD && sound >= SOUND_AHEAD)
        || sound_ahead.is_some_and(|sound| sound >= MOST_SOUND)
}

pub fn is_full(bytes: usize) -> bool {
    bytes >= MOST_BYTES
}

pub fn is_quiet(read_to: f64, heard_to: f64) -> bool {
    read_to > heard_to + QUIET
}

pub fn place(seconds: f64, length: f64) -> f64 {
    let last = if length > 0. { length } else { f64::MAX };
    if seconds.is_finite() { seconds.clamp(0., last) } else { 0. }
}

fn starts(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at + 3 <= bytes.len() {
        if bytes[at..at + 3] == [0, 0, 1] {
            let from = if at > 0 && bytes[at - 1] == 0 { at - 1 } else { at };
            found.push((from, at + 3));
            at += 3;
        } else {
            at += 1;
        }
    }
    found
}

pub fn setup_parts(kind: Kind, setup: &[u8]) -> Vec<Vec<u8>> {
    if setup.is_empty() {
        return Vec::new();
    }
    if kind != Kind::H264 {
        return vec![setup.to_vec()];
    }
    const PICTURE_SET: u8 = 8;
    let starts = starts(setup);
    let (mut sequence, mut picture) = (Vec::new(), Vec::new());
    for (index, &(from, body)) in starts.iter().enumerate() {
        let to = starts.get(index + 1).map_or(setup.len(), |next| next.0);
        let Some(first) = setup.get(body) else { continue };
        let part = if first & 0x1f == PICTURE_SET { &mut picture } else { &mut sequence };
        part.extend_from_slice(&setup[from..to]);
    }
    vec![sequence, picture].into_iter().filter(|part| !part.is_empty()).collect()
}

impl Area {
    pub fn new(left: i32, top: i32, width: u32, height: u32) -> Self {
        Self { left, top, right: left.saturating_add_unsigned(width), bottom: top.saturating_add_unsigned(height) }
    }

    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    pub fn width(&self) -> u32 {
        (self.right as i64 - self.left as i64).max(0) as u32
    }

    pub fn height(&self) -> u32 {
        (self.bottom as i64 - self.top as i64).max(0) as u32
    }

    pub fn within(&self, other: &Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    pub fn with(&self, other: &Self) -> Self {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

pub fn fitted(room: (u32, u32), shape: (u32, u32)) -> Area {
    if shape.0 == 0 || shape.1 == 0 {
        return Area::new(0, 0, room.0, room.1);
    }
    let wide = room.1 as u64 * shape.0 as u64 / shape.1 as u64;
    let (width, height) = if wide <= room.0 as u64 {
        (wide as u32, room.1)
    } else {
        (room.0, (room.0 as u64 * shape.1 as u64 / shape.0 as u64) as u32)
    };
    Area::new(((room.0 - width) / 2) as i32, ((room.1 - height) / 2) as i32, width, height)
}

pub fn canvas(window: (u32, u32)) -> (u32, u32) {
    let pixels = window.0 as u64 * window.1 as u64;
    if pixels <= LARGEST_CANVAS {
        return window;
    }
    let share = (LARGEST_CANVAS as f64 / pixels as f64).sqrt();
    let side = |side: u32| ((side as f64 * share) as u32).max(1);
    (side(window.0), side(window.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(kind: Kind, depth: i32) -> FilmShape {
        FilmShape { kind, depth, size: (1920, 1080), shown: (1920, 1080), subsampled: true, ..Default::default() }
    }

    #[test]
    fn a_frame_waits_then_shows_and_is_dropped_when_too_late() {
        assert_eq!(step(0.134, 0.04), Step::Wait(0.134 - LEAD));
        assert_eq!(step(0.02, 0.04), Step::Show(0.02));
        assert_eq!(step(LEAD, 0.04), Step::Show(LEAD));
        assert_eq!(step(-0.02, 0.04), Step::Show(0.));
        assert_eq!(step(-0.031, 0.04), Step::Drop);
        assert_eq!(step(-2., 0.24), Step::Drop);
        assert_eq!(step(-2., 0.25), Step::Show(0.));
        assert!(!is_late(-0.005) && is_late(-0.02));
    }

    #[test]
    fn a_slow_decoder_still_shows_four_pictures_a_second() {
        let (mut shown, mut since, mut now) = (0, 1., 0.);
        for frame in 0..240 {
            now += 0.06;
            since += 0.06;
            if let Step::Show(_) = step(frame as f64 / 24. - now, since) {
                (shown, since) = (shown + 1, 0.);
            }
        }
        assert!((45..70).contains(&shown), "{shown}");
    }

    #[test]
    fn the_film_waits_for_a_speaker_that_wakes_late() {
        assert_eq!(held_back(10.02, 10., 1.), None);
        assert_eq!(held_back(12., 10., 1.), Some(10. + UNHEARD));
        assert_eq!(held_back(12., 10., 0.), None);
    }

    #[test]
    fn a_seek_lands_on_the_frame_that_covers_the_place() {
        let lasts = 1. / 24.;
        let landed = |target: f64| (0..240).map(|frame| frame as f64 / 24.).find(|at| reached(*at, lasts, target));
        assert_eq!(landed(0.), Some(0.));
        assert_eq!(landed(5.), Some(5.));
        assert_eq!(landed(5.02), Some(5.));
        assert_eq!(landed(5. + lasts), Some(121. / 24.));
        assert_eq!(landed(9999.), None);
    }

    #[test]
    fn playing_starts_only_with_a_picture_and_sound() {
        let mut fill = Fill { landed: true, pictures: true, sound: true, ..Default::default() };
        assert!(!fill.can_start());
        fill.sound_ahead = 0.2;
        assert!(fill.can_start());
        fill.dry = true;
        assert!(!fill.can_start());
        fill.read_ahead = 2.5;
        assert!(fill.can_start());
        assert!(Fill { read_ahead: 0., all_read: true, ..fill }.can_start());
        assert!(!Fill { landed: false, ..fill }.can_start());
        assert!(Fill { sound: false, sound_ahead: 0., ..fill }.can_start());
        assert!(Fill { sound_over: true, sound_ahead: 0., ..fill }.can_start());
    }

    #[test]
    fn it_waits_when_picture_or_sound_runs_out() {
        let good =
            Fill { landed: true, pictures: true, seen_until: 10., sound: true, sound_ahead: 1., ..Default::default() };
        assert!(!good.is_starved(10.));
        assert!(Fill { sound_ahead: 0., ..good }.is_starved(10.));
        assert!(!Fill { sound_ahead: 0., sound_over: true, ..good }.is_starved(10.));
        assert!(!Fill { pictures: false, ..good }.is_starved(10.1));
        assert!(Fill { pictures: false, ..good }.is_starved(10.3));
        assert!(!Fill { pictures: false, pictures_over: true, ..good }.is_starved(10.3));
    }

    #[test]
    fn it_is_over_when_all_is_seen_and_heard() {
        let end = Fill {
            landed: true,
            pictures_over: true,
            seen_until: 20.,
            sound: true,
            sound_over: true,
            all_read: true,
            ..Default::default()
        };
        assert!(end.is_over(20.) && !end.is_over(19.9));
        assert!(!Fill { sound_ahead: 0.5, ..end }.is_over(20.));
        assert!(!Fill { pictures_over: false, ..end }.is_over(20.));
        assert!(Fill { sound: false, sound_over: false, ..end }.is_over(20.));
    }

    #[test]
    fn reading_stops_when_both_are_ahead() {
        assert!(!has_enough(5., Some(0.5), 0));
        assert!(!has_enough(1., Some(5.), 0));
        assert!(has_enough(5., Some(2.5), 0));
        assert!(has_enough(5., None, 0));
        assert!(has_enough(0., Some(0.), MOST_BYTES) && is_full(MOST_BYTES));
        assert!(has_enough(0., Some(25.), 0));
    }

    #[test]
    fn a_place_stays_inside_the_film() {
        assert_eq!(place(-4., 100.), 0.);
        assert_eq!(place(120., 100.), 100.);
        assert_eq!(place(50., 100.), 50.);
        assert_eq!(place(120., 0.), 120.);
        assert_eq!(place(f64::NAN, 100.), 0.);
    }

    #[test]
    fn only_formats_phones_play_are_taken() {
        assert_eq!(film(Kind::H264, 8).refused(), None);
        assert_eq!(film(Kind::Hevc, 10).refused(), None);
        assert_eq!(film(Kind::Av1, 10).refused(), None);
        let deep = film(Kind::H264, 10);
        assert!(deep.refused().is_none() && deep.needs_own());
        assert!(FilmShape { light: Light::Pq, ..deep }.refused().unwrap().contains("H.264 10-bit"));
        assert!(film(Kind::Hevc, 10).can_be_own() && !film(Kind::Hevc, 10).needs_own());
        assert!(!film(Kind::Av1, 8).can_be_own());
        assert!(film(Kind::Older(16), 8).refused().is_none() && film(Kind::Older(16), 8).needs_own());
        assert!(film(Kind::Other, 8).refused().is_some());
        assert!(FilmShape { dolby_only: true, ..film(Kind::Hevc, 10) }.refused().unwrap().contains("Dolby"));
        assert!(FilmShape { subsampled: false, ..film(Kind::Hevc, 8) }.refused().is_none());
        assert!(FilmShape { subsampled: false, ..film(Kind::Av1, 8) }.refused().is_some());
        assert!(FilmShape { size: (0, 0), ..film(Kind::Hevc, 8) }.refused().is_some());
    }

    #[test]
    fn h264_setup_is_split_in_two() {
        let setup = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3, 0, 0, 1, 0x68, 4];
        let parts = setup_parts(Kind::H264, &setup);
        assert_eq!(parts, [setup[..7].to_vec(), setup[7..].to_vec()]);
        assert_eq!(setup_parts(Kind::Hevc, &setup), [setup.to_vec()]);
        assert!(setup_parts(Kind::H264, &[]).is_empty());
        assert!(setup_parts(Kind::H264, &[0, 0, 1]).is_empty());
    }

    #[test]
    fn a_picture_is_centred_with_bars() {
        assert_eq!(fitted((2400, 1080), (1920, 1080)), Area::new(240, 0, 1920, 1080));
        assert_eq!(fitted((1080, 2400), (1920, 1080)), Area::new(0, 896, 1080, 607));
        assert_eq!(fitted((1920, 1080), (1920, 1080)), Area::new(0, 0, 1920, 1080));
        assert_eq!(fitted((100, 50), (0, 0)), Area::new(0, 0, 100, 50));
        assert_eq!(fitted((0, 0), (16, 9)), Area::new(0, 0, 0, 0));
    }

    #[test]
    fn areas_join_and_cut() {
        let (one, two) = (Area::new(0, 0, 10, 10), Area::new(5, 5, 10, 10));
        assert_eq!(one.with(&two), Area::new(0, 0, 15, 15));
        assert_eq!(one.within(&two), Area::new(5, 5, 5, 5));
        assert_eq!(Area::default().with(&two), two);
        assert_eq!(two.with(&Area::default()), two);
        assert!(one.within(&Area::new(20, 0, 5, 5)).is_empty());
        assert_eq!(one.within(&Area::new(20, 0, 5, 5)).width(), 0);
    }

    #[test]
    fn a_huge_window_gets_a_smaller_canvas() {
        assert_eq!(canvas((2400, 1080)), (2400, 1080));
        let (width, height) = canvas((3840, 2160));
        assert!(width as u64 * height as u64 <= LARGEST_CANVAS);
        assert!((width as f64 / height as f64 - 16. / 9.).abs() < 0.01);
    }
}
