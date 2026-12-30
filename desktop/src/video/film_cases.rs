use super::av::Look;
use super::caption_math::slow::Dice;
use super::light_math::{Bright, to_pq};
use super::piece::{Picture, Piece};

const WIDE: i32 = 320;
const HIGH: i32 = 180;
const PQ: i32 = 16;
const HLG: i32 = 18;
const WHOLE: f64 = 10000.;
const PAPER: f64 = 203.;
const GREYS: usize = 220;

pub enum Said {
    Nothing,
    Shapes(Vec<Piece>),
    Pictures(Vec<Picture>),
}

pub enum Way {
    Draw,
    Other,
    Write,
}

pub struct Frame {
    at: f64,
    pub planes: Vec<Vec<u8>>,
    strides: [i32; 3],
}

pub struct Case {
    pub name: &'static str,
    look: Look,
    pub frames: Vec<Frame>,
    pub room: (u32, u32),
    pub fill: bool,
    pub screen: Option<Bright>,
    pub said: Said,
    pub way: Way,
}

impl Case {
    pub fn look(&self, frame: &Frame) -> Look {
        let mut look = Look { at: frame.at, strides: frame.strides, ..self.look };
        for (at, plane) in look.planes.iter_mut().enumerate() {
            *plane = frame.planes.get(at).map_or(std::ptr::null(), |plane| plane.as_ptr());
        }
        look
    }
}

fn plain() -> Look {
    let mut look: Look = unsafe { std::mem::zeroed() };
    (look.width, look.height, look.shown_width, look.shown_height) = (WIDE, HIGH, WIDE, HIGH);
    (look.shape, look.depth, look.chroma_x, look.chroma_y) = (1., 8, 1, 1);
    (look.matrix, look.primaries, look.transfer) = (1, 1, 1);
    look
}

fn wave(kind: u32, x: i32, y: i32, (wide, high): (i32, i32), dice: &mut Dice) -> f64 {
    let (across, down) = (x as f64 / (wide - 1) as f64, y as f64 / (high - 1) as f64);
    let block = |x: i32, y: i32| ((x * 7 + y * 13 + kind as i32 * 5) * 37 % 101) as f64 / 100.;
    match y * 4 / high {
        0 if kind == 1 => 1. - across,
        0 => across,
        1 if kind == 0 => ((x + y) % 2) as f64,
        1 => down,
        2 => block(x / 6, y / 6),
        _ => dice.roll(1025) as f64 / 1024.,
    }
}

fn frame(look: &Look, at: f64, light: f64, packed: bool) -> Frame {
    let mut dice = Dice(77);
    let bytes = if look.depth > 8 { 2 } else { 1 };
    let unit = (1u32 << (look.depth - 8)) as f64;
    let raised = if packed && bytes == 2 { 16 - look.depth } else { 0 };
    let mut planes: Vec<Vec<u8>> = Vec::new();
    let mut strides = [0; 3];
    for kind in 0..3u32 {
        let halved = |size: i32, shift: i32| if kind == 0 { size } else { (size + (1 << shift) - 1) >> shift };
        let size = (halved(look.width, look.chroma_x), halved(look.height, look.chroma_y));
        let (low, room) = match (look.full_range != 0, kind) {
            (true, _) => (0., 256. * unit - 1.),
            (false, 0) => (16. * unit, 219. * unit),
            _ => (16. * unit, 224. * unit),
        };
        let spare = if packed { 0 } else { 10 };
        let mut plane = Vec::new();
        for y in 0..size.1 {
            for x in 0..size.0 + spare {
                let seen = if look.interlaced != 0 && y % 2 == 1 { x + 9 } else { x };
                let part = wave(kind, seen.min(size.0 - 1), y, size, &mut dice);
                let part = if kind == 0 { part * light } else { 0.5 + (part - 0.5) * light };
                let value = ((low + part * room).round() as u16) << raised;
                plane.extend_from_slice(&value.to_le_bytes()[..bytes as usize]);
            }
        }
        strides[kind as usize] = (size.0 + spare) * bytes;
        planes.push(plane);
    }
    if packed {
        let (blue, red) = (planes.remove(1), planes.remove(1));
        let each = bytes as usize;
        planes.push(blue.chunks(each).zip(red.chunks(each)).flat_map(|(blue, red)| [blue, red].concat()).collect());
        strides = [strides[0], strides[1] * 2, 0];
    }
    Frame { at, planes, strides }
}

fn case(name: &'static str, look: Look) -> Case {
    let frames = vec![frame(&look, 0., 1., false)];
    let (room, screen) = ((WIDE as u32, HIGH as u32), None);
    Case { name, look, frames, room, fill: false, screen, said: Said::Nothing, way: Way::Draw }
}

fn packed(name: &'static str, look: Look) -> Case {
    let frames = vec![frame(&look, 0., 1., true)];
    Case { frames, ..case(name, look) }
}

fn shapes() -> Said {
    let mut dice = Dice(19);
    Said::Shapes((0..5).map(|at| dice.piece((at * 50, at * 50 + 40), (90, 140), (90, 60))).collect())
}

fn pictures() -> Said {
    let mut dice = Dice(29);
    let canvas = (360, 240);
    Said::Pictures(vec![dice.picture((40, 180), (150, 40), canvas), dice.picture((260, 20), (80, 30), canvas)])
}

pub fn cases() -> Vec<Case> {
    let sd = plain();
    let deep = Look { depth: 10, ..sd };
    let hdr = Look { matrix: 2, primaries: 9, transfer: PQ, ..deep };
    let hlg = Look { transfer: HLG, ..hdr };
    let four = Look { chroma_x: 0, chroma_y: 0, ..sd };
    let odd = Look { width: 319, height: 179, shown_width: 319, shown_height: 179, ..sd };
    let cut = Look { left: 8, top: 2, shown_width: 300, shown_height: 170, ..sd };
    let bright = Some(Bright { white: 240., peak: 600. });
    let larger = (700, 500);
    let lights = |look: &Look, lights: &[f64]| -> Vec<Frame> {
        lights.iter().enumerate().map(|(at, light)| frame(look, at as f64 / 24., *light, false)).collect()
    };
    vec![
        case("film-8bit-420", sd),
        case("film-10bit-420", deep),
        case("film-12bit-420", Look { depth: 12, ..sd }),
        case("film-8bit-422", Look { chroma_y: 0, ..sd }),
        case("film-8bit-444", four),
        case("film-10bit-444", Look { depth: 10, ..four }),
        case("film-odd-size", odd),
        case("film-full-range", Look { full_range: 1, ..sd }),
        case("film-full-range-10bit", Look { full_range: 1, ..deep }),
        case("film-bt601", Look { matrix: 6, ..sd }),
        case("film-bt2020", Look { matrix: 9, ..deep }),
        case("film-siting-top-left", Look { siting: 3, ..sd }),
        case("film-siting-center", Look { siting: 2, ..sd }),
        case("film-interlaced", Look { interlaced: 1, ..sd }),
        case("film-interlaced-10bit", Look { interlaced: 1, ..deep }),
        case("film-interlaced-422", Look { interlaced: 1, chroma_y: 0, ..sd }),
        packed("film-nv12", sd),
        packed("film-p010", deep),
        packed("film-nv12-interlaced", Look { interlaced: 1, ..sd }),
        packed("film-p010-hdr", hdr),
        case("film-cropped", cut),
        Case { room: (141, 79), ..case("film-shrink", sd) },
        Case { room: (300, 171), ..case("film-shrink-a-little", sd) },
        Case { room: larger, ..case("film-grow", sd) },
        Case { room: larger, fill: true, ..case("film-fill", sd) },
        Case { room: (90, 170), fill: true, ..case("film-fill-shrink", sd) },
        Case { room: larger, ..case("film-stretched-pixels", Look { shape: 4. / 3., ..cut }) },
        Case { room: larger, way: Way::Other, ..case("film-other", sd) },
        Case { room: larger, way: Way::Write, ..case("film-write", sd) },
        case("film-hdr10-as-sdr", hdr),
        Case { room: larger, ..case("film-hdr10-as-sdr-grow", hdr) },
        Case { frames: lights(&hdr, &[0.55, 0.55, 0.62, 0.6, 0.64]), ..case("film-hdr10-as-sdr-rising", hdr) },
        Case { frames: lights(&hdr, &[0.5, 1.]), ..case("film-hdr10-as-sdr-new-scene", hdr) },
        case("film-hdr10-plain-colours", Look { primaries: 1, ..hdr }),
        case("film-hlg-as-sdr", hlg),
        Case { screen: bright, ..case("film-hdr10-on-hdr", hdr) },
        Case { screen: bright, room: larger, ..case("film-hdr10-on-hdr-grow", hdr) },
        Case { screen: bright, room: (141, 79), ..case("film-hlg-on-hdr-shrink", hlg) },
        Case { said: shapes(), ..case("film-shapes", sd) },
        Case { said: pictures(), ..case("film-pictures", sd) },
        Case { said: pictures(), room: (640, 400), ..case("film-pictures-grow", sd) },
        Case { said: shapes(), screen: bright, ..case("film-shapes-on-hdr", hdr) },
        Case { said: pictures(), screen: bright, ..case("film-pictures-on-hdr", hdr) },
    ]
}

pub fn from_pq(code: f64) -> f64 {
    let p = code.clamp(0., 1.).powf(32. / 2523.);
    WHOLE * ((p - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * p)).powf(16384. / 2610.)
}

pub fn published(code: f64, most: f64) -> f64 {
    let knee = 2. * most - 1.;
    if most >= 1. || code < knee {
        return code;
    }
    let t = (code - knee) / (1. - knee);
    let (square, cube) = (t * t, t * t * t);
    let start = (2. * cube - 3. * square + 1.) * knee + (cube - 2. * square + t) * (1. - knee);
    start + (3. * square - 2. * cube) * most
}

pub fn check_greys(draw: impl Fn(&Look, Option<Bright>) -> Vec<u32>) {
    let light: Vec<u16> = (0..2 * GREYS).map(|at| (64 + at % GREYS * 4) as u16).collect();
    let grey = vec![512u16; 2 * GREYS];
    let mut look = Look { depth: 10, transfer: PQ, matrix: 2, primaries: 9, chroma_x: 0, chroma_y: 0, ..plain() };
    (look.width, look.height, look.shown_width, look.shown_height) = (GREYS as i32, 2, GREYS as i32, 2);
    look.planes = [&light, &grey, &grey].map(|plane| plane.as_ptr().cast());
    look.strides = [2 * GREYS as i32; 3];
    for screen in [None, Some(Bright { white: 240., peak: 600. }), Some(Bright { white: 120., peak: WHOLE })] {
        let most = to_pq(screen.map_or(PAPER, |screen| screen.peak));
        for (at, got) in draw(&look, screen).into_iter().take(GREYS).enumerate() {
            let code = published(at as f64 * 4. / 876., most);
            let (got, want) = match screen {
                Some(_) => (got & 1023, code * 1023.),
                None => (got & 255, (from_pq(code) / PAPER).powf(1. / 2.4) * 255.),
            };
            assert!((got as f64 - want).abs() < 1.6, "{at}: {got} is not {want}");
        }
    }
}

pub fn check_woven(draw: impl Fn(&Look) -> Vec<u32>) {
    let rows_of = |light: &dyn Fn(u8) -> u8, interlaced: bool| -> Vec<u8> {
        let light: Vec<u8> = (0..16).flat_map(|row| [light(row); 16]).collect();
        let grey = vec![128u8; 256];
        let mut look = Look { full_range: 1, interlaced: interlaced as i32, ..plain() };
        (look.width, look.height, look.shown_width, look.shown_height) = (16, 16, 16, 16);
        look.planes = [light.as_ptr(), grey.as_ptr(), grey.as_ptr()];
        look.strides = [16; 3];
        draw(&look).chunks(16).map(|row| (row[8] >> 8 & 255) as u8).collect()
    };
    let close = |got: Vec<u8>, want: &dyn Fn(u8) -> u8| {
        assert!(got.iter().zip(0..).all(|(got, row)| got.abs_diff(want(row)) <= 2), "{got:?}");
    };
    let comb = |row: u8| if row % 2 == 0 { 200 } else { 60 };
    let slope = |row: u8| 40 + row * 4;
    close(rows_of(&comb, false), &comb);
    close(rows_of(&comb, true), &|_| 200);
    close(rows_of(&slope, true), &slope);
}
