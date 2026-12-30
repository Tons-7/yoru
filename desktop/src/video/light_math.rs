use super::av::Look;

const PQ: i32 = 16;
const HLG: i32 = 18;
const UNSAID: i32 = 2;
const BT2020: i32 = 9;
const ICTCP: i32 = 14;
const IPT: i32 = 15;
const WHOLE: f64 = 10000.;
const PAPER: f64 = 203.;
const HLG_PEAK: f64 = 1000.;
const SOFT: f32 = 0.1;
pub const BINS: usize = 512;
pub const SIDE: u32 = 16;
const GRID: (u32, u32) = (1920, 1080);
const LEAP: f64 = 0.1;
const RISE: f64 = 0.6;
const FALL: f64 = 0.8;
const LONGEST_STEP: f64 = 0.5;

type Rows = [[f64; 3]; 3];
type Spots = [[f64; 2]; 3];

const D65: [f64; 2] = [0.3127, 0.3290];
const WIDE: Spots = [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]];
const PLAIN: Spots = [[0.640, 0.330], [0.300, 0.600], [0.150, 0.060]];
const CINEMA: Spots = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bright {
    pub white: f64,
    pub peak: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shine {
    hlg: bool,
    spots: Spots,
    limit: f64,
}

#[cfg(all(windows, not(feature = "cross")))]
pub const PLAIN_FILM: Shine = Shine { hlg: false, spots: PLAIN, limit: WHOLE };

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tone {
    inward: [[f32; 4]; 3],
    outward: [[f32; 4]; 3],
    back: [[f32; 4]; 3],
    white: f32,
    most: f32,
    most_code: f32,
    hlg: f32,
    soft: f32,
    bright: f32,
    spare: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Meter {
    pub grid: [u32; 2],
    rise: f32,
    fall: f32,
    fresh: f32,
    limit: f32,
    leap: f32,
    idle: f32,
}

pub fn refusal(look: &Look) -> Option<&'static str> {
    if look.dolby_only != 0 || look.matrix == IPT {
        return Some("this file is Dolby Vision only, so its colours would come out wrong. Another release will play");
    }
    (look.matrix == ICTCP).then_some("this file stores its colours in a rare way (ICtCp) that can't be shown yet")
}

pub fn matrix(look: &Look) -> i32 {
    if look.matrix == UNSAID && matches!(look.transfer, PQ | HLG) { BT2020 } else { look.matrix }
}

pub fn shine(look: &Look) -> Option<Shine> {
    let spots = match look.primaries {
        1 => PLAIN,
        11 | 12 => CINEMA,
        _ => WIDE,
    };
    match look.transfer {
        PQ => Some(Shine { hlg: false, spots, limit: WHOLE }),
        HLG => Some(Shine { hlg: true, spots, limit: HLG_PEAK }),
        _ => None,
    }
}

pub fn is_hdr(look: &Look) -> bool {
    shine(look).is_some()
}

pub fn to_pq(nits: f64) -> f64 {
    let p = (nits / WHOLE).clamp(0., 1.).powf(2610. / 16384.);
    ((3424. / 4096. + 2413. / 128. * p) / (1. + 2392. / 128. * p)).powf(2523. / 32.)
}

fn times(one: Rows, two: Rows) -> Rows {
    std::array::from_fn(|y| std::array::from_fn(|x| (0..3).map(|at| one[y][at] * two[at][x]).sum()))
}

fn inverse(of: Rows) -> Rows {
    let small = |y: usize, x: usize| {
        let (a, b, c, d) = ((y + 1) % 3, (y + 2) % 3, (x + 1) % 3, (x + 2) % 3);
        of[a][c] * of[b][d] - of[a][d] * of[b][c]
    };
    let whole: f64 = (0..3).map(|x| of[0][x] * small(0, x)).sum();
    std::array::from_fn(|y| std::array::from_fn(|x| small(x, y) / whole))
}

fn to_eye(spots: Spots) -> Rows {
    let lift = |[x, y]: [f64; 2]| [x / y, 1., (1. - x - y) / y];
    let (columns, white) = (spots.map(lift), lift(D65));
    let bare: Rows = std::array::from_fn(|y| std::array::from_fn(|x| columns[x][y]));
    let parts = inverse(bare).map(|row| (0..3).map(|at| row[at] * white[at]).sum::<f64>());
    std::array::from_fn(|y| std::array::from_fn(|x| bare[y][x] * parts[x]))
}

fn between(from: Spots, to: Spots) -> [[f32; 4]; 3] {
    let rows = times(inverse(to_eye(to)), to_eye(from));
    rows.map(|row| [row[0] as f32, row[1] as f32, row[2] as f32, 0.])
}

pub fn tone(shine: &Shine, screen: Option<Bright>) -> Tone {
    let white = screen.map_or(PAPER, |screen| screen.white);
    let most = screen.map_or(PAPER, |screen| screen.peak.max(white));
    Tone {
        inward: between(shine.spots, WIDE),
        outward: between(WIDE, PLAIN),
        back: between(PLAIN, WIDE),
        white: (white / WHOLE) as f32,
        most: (most / WHOLE) as f32,
        most_code: to_pq(most) as f32,
        hlg: shine.hlg as u8 as f32,
        soft: if screen.is_some() { 0. } else { SOFT },
        bright: screen.is_some() as u8 as f32,
        spare: [0.; 2],
    }
}

pub fn meter(shine: &Shine, size: (u32, u32), last: Option<f64>, at: f64) -> Meter {
    let step = last.map(|last| at - last).filter(|step| (0. ..=LONGEST_STEP).contains(step));
    let pace = |time: f64| (1. - (-step.unwrap_or(0.) / time).exp()) as f32;
    Meter {
        grid: [size.0.clamp(1, GRID.0), size.1.clamp(1, GRID.1)],
        rise: pace(RISE),
        fall: pace(FALL),
        fresh: step.is_none() as u8 as f32,
        limit: to_pq(shine.limit) as f32,
        leap: pace(LEAP),
        idle: 0.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_label_does_not_cut_highlights() {
        let look = Look { transfer: PQ, ..unsafe { std::mem::zeroed() } };
        assert!(shine(&look).is_some());
        assert_eq!(shine(&Look { brightest: 400, master_peak: 1000., ..look }), shine(&look));
    }

    #[test]
    fn dolby_vision_without_a_normal_picture_is_refused() {
        let mut look: Look = unsafe { std::mem::zeroed() };
        look.matrix = BT2020;
        assert_eq!(refusal(&look), None);
        assert!(refusal(&Look { dolby_only: 5, ..look }).is_some());
        assert!(refusal(&Look { matrix: IPT, ..look }).is_some());
        assert!(refusal(&Look { matrix: ICTCP, ..look }).is_some());
    }

    fn near(got: Rows, want: Rows, by: f64) {
        for (got, want) in got.iter().flatten().zip(want.iter().flatten()) {
            assert!((got - want).abs() < by, "{got} is not {want}");
        }
    }

    #[test]
    fn colour_conversions_match_the_published_tables() {
        let wide = [[0.6370, 0.1446, 0.1689], [0.2627, 0.6780, 0.0593], [0.0000, 0.0281, 1.0610]];
        near(to_eye(WIDE), wide, 1e-4);
        let plain = [[0.6274, 0.3293, 0.0433], [0.0691, 0.9195, 0.0114], [0.0164, 0.0880, 0.8956]];
        near(times(inverse(to_eye(WIDE)), to_eye(PLAIN)), plain, 1e-4);
        near(times(inverse(to_eye(WIDE)), to_eye(WIDE)), [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], 1e-12);
    }

    #[test]
    fn pq_matches_the_published_points() {
        for (nits, code) in [(0., 0.), (0.1, 0.0623), (1., 0.1499), (100., 0.5081), (203., 0.5807), (1000., 0.7518)] {
            assert!((to_pq(nits) - code).abs() < 1e-4, "{nits}");
        }
        assert_eq!(to_pq(WHOLE), 1.);
    }

    #[test]
    fn a_jump_starts_measuring_anew() {
        let shine = Shine { hlg: false, spots: WIDE, limit: WHOLE };
        let fresh = |last, at| meter(&shine, (3840, 2160), last, at).fresh == 1.;
        assert!(fresh(None, 0.) && fresh(Some(5.), 4.9) && fresh(Some(5.), 6.));
        assert!(!fresh(Some(5.), 5.04) && !fresh(Some(5.), 5.));
        assert_eq!(meter(&shine, (3840, 2160), None, 0.).grid, [1920, 1080]);
        assert_eq!(meter(&shine, (640, 0), None, 0.).grid, [640, 1]);
    }

    #[test]
    fn a_screen_that_says_less_than_white_still_shows_white() {
        let shine = Shine { hlg: false, spots: WIDE, limit: WHOLE };
        let tone = tone(&shine, Some(Bright { white: 300., peak: 100. }));
        assert_eq!((tone.white, tone.most), (0.03, 0.03));
    }
}
