use super::av::Look;

const BT709: i32 = 1;
const FCC: i32 = 4;
const BT470BG: i32 = 5;
const SMPTE170M: i32 = 6;
const SMPTE240M: i32 = 7;
const BT2020: [i32; 2] = [9, 10];
const TOP_LEFT: i32 = 3;
const CENTER: i32 = 2;
const MOST_TAPS: f32 = 8.;
const WIDEST: f64 = 16384.;

pub type Area = (f32, f32, f32, f32);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Colors {
    pub frame: [f32; 4],
    pub rows: [[f32; 4]; 3],
    pub shift: [f32; 2],
    pub edge: [f32; 2],
    pub gain: f32,
    pub planar: f32,
    pub woven: [f32; 2],
}

pub fn luma_weights(look: &Look) -> (f64, f64) {
    match look.matrix {
        BT709 => (0.2126, 0.0722),
        FCC => (0.30, 0.11),
        BT470BG | SMPTE170M => (0.299, 0.114),
        SMPTE240M => (0.212, 0.087),
        matrix if BT2020.contains(&matrix) => (0.2627, 0.0593),
        _ if look.shown_height > 576 || look.shown_width > 1024 => (0.2126, 0.0722),
        _ => (0.299, 0.114),
    }
}

fn rows(look: &Look) -> [[f32; 4]; 3] {
    let (red, blue) = luma_weights(look);
    let green = 1. - red - blue;
    let top = ((1u32 << look.depth) - 1) as f64;
    let unit = (1u32 << (look.depth - 8)) as f64;
    let (light, black, tint) =
        if look.full_range != 0 { (1., 0., 1.) } else { (top / (219. * unit), 16. / 219., top / (224. * unit)) };
    let middle = 128. * unit / top;
    let row = |u: f64, v: f64| {
        let (u, v) = (u * tint, v * tint);
        [light as f32, u as f32, v as f32, (-black - (u + v) * middle) as f32]
    };
    let to_red = 2. * (1. - red);
    let to_blue = 2. * (1. - blue);
    [row(0., to_red), row(-to_blue * blue / green, -to_red * red / green), row(to_blue, 0.)]
}

pub fn colors(look: &Look, sheet: (u32, u32), planar: bool) -> Colors {
    let (width, height) = (sheet.0 as f32, sheet.1 as f32);
    let halved = |shift: i32| shift > 0;
    let side = halved(look.chroma_x) && look.siting != CENTER;
    let up = halved(look.chroma_y) && look.siting == TOP_LEFT;
    let right = (look.left + look.shown_width) as f32 - 0.5 * (1 << look.chroma_x) as f32;
    let bottom = (look.top + look.shown_height) as f32 - 0.5 * (1 << look.chroma_y) as f32;
    Colors {
        frame: [
            look.left as f32 / width,
            look.top as f32 / height,
            look.shown_width as f32 / width,
            look.shown_height as f32 / height,
        ],
        rows: rows(look),
        shift: [if side { 0.5 / width } else { 0. }, if up { 0.5 / height } else { 0. }],
        edge: [right / width, bottom / height],
        gain: match (planar, look.depth) {
            (_, 8) => 1.,
            (true, depth) => 65535. / ((1u32 << depth) - 1) as f32,
            (false, depth) => 65535. / ((((1u32 << depth) - 1) << (16 - depth)) as f32),
        },
        planar: planar as u8 as f32,
        woven: match look.interlaced {
            0 => [0.; 2],
            _ => [1. / height, 1. / (sheet.1.div_ceil(1 << look.chroma_y)) as f32],
        },
    }
}

pub fn placed(shape: f64, room: (u32, u32)) -> Area {
    let (width, height) = (room.0 as f64, room.1 as f64);
    let (wide, high) = if width / height > shape { (height * shape, height) } else { (width, width / shape) };
    let (wide, high) = (wide.round().max(1.), high.round().max(1.));
    (((width - wide) / 2.).floor() as f32, ((height - high) / 2.).floor() as f32, wide as f32, high as f32)
}

pub fn covering(shape: f64, room: (u32, u32)) -> Area {
    let (width, height) = (room.0 as f64, room.1 as f64);
    let (wide, high) = if width / height > shape { (width, width / shape) } else { (height * shape, height) };
    let (wide, high) = (wide.round().max(1.), high.round().max(1.));
    if !wide.max(high).is_finite() || wide.max(high) > WIDEST {
        return placed(shape, room);
    }
    (((width - wide) / 2.).floor() as f32, ((height - high) / 2.).floor() as f32, wide as f32, high as f32)
}

pub fn taps(source: u32, shown: f32) -> f32 {
    let ratio = source as f32 / shown;
    if ratio <= 1.05 { 1. } else { (ratio * 2.).ceil().min(MOST_TAPS) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(depth: i32, full: bool) -> Look {
        Look {
            at: 0.,
            lasts: 0.04,
            texture: std::ptr::null_mut(),
            slice: 0,
            width: 1920,
            height: 1080,
            left: 0,
            top: 0,
            shown_width: 1920,
            shown_height: 1080,
            shape: 1.,
            depth,
            chroma_x: 1,
            chroma_y: 1,
            matrix: BT709,
            primaries: 1,
            transfer: 1,
            full_range: full as i32,
            siting: 0,
            planes: [std::ptr::null(); 3],
            strides: [0; 3],
            dolby_only: 0,
            interlaced: 0,
            brightest: 0,
            average: 0,
            master_peak: 0.,
            master_black: 0.,
        }
    }

    fn shown(look: &Look, yuv: [f64; 3]) -> [f64; 3] {
        let top = ((1u32 << look.depth) - 1) as f64;
        rows(look).map(|row| (0..3).map(|at| row[at] as f64 * yuv[at] / top).sum::<f64>() + row[3] as f64)
    }

    fn near(got: [f64; 3], want: [f64; 3]) {
        for at in 0..3 {
            assert!((got[at] - want[at]).abs() < 0.004, "{got:?} is not {want:?}");
        }
    }

    #[test]
    fn black_white_and_red_come_out_right() {
        near(shown(&look(8, false), [16., 128., 128.]), [0.; 3]);
        near(shown(&look(8, false), [235., 128., 128.]), [1.; 3]);
        near(shown(&look(10, false), [64., 512., 512.]), [0.; 3]);
        near(shown(&look(10, false), [940., 512., 512.]), [1.; 3]);
        near(shown(&look(8, true), [0., 128., 128.]), [0.; 3]);
        near(shown(&look(8, true), [255., 128., 128.]), [1.; 3]);
        near(shown(&look(8, false), [63., 102., 240.]), [1., 0., 0.]);
    }

    #[test]
    fn every_bit_depth_reaches_full_brightness() {
        assert!((colors(&look(10, false), (1920, 1088), false).gain * (1023 << 6) as f32 / 65535. - 1.).abs() < 1e-5);
        assert!((colors(&look(10, false), (1920, 1080), true).gain * 1023. / 65535. - 1.).abs() < 1e-5);
    }

    #[test]
    fn hidden_rows_below_the_picture_are_left_out() {
        let colors = colors(&look(8, false), (1920, 1088), true);
        assert!((colors.frame[3] - 1080. / 1088.).abs() < 1e-6);
        assert!((colors.edge[1] - 1079. / 1088.).abs() < 1e-6);
    }

    #[test]
    fn the_picture_keeps_its_shape() {
        assert_eq!(placed(16. / 9., (1920, 1080)), (0., 0., 1920., 1080.));
        assert_eq!(placed(16. / 9., (2560, 1600)), (0., 80., 2560., 1440.));
        assert_eq!(placed(4. / 3., (1920, 1080)), (240., 0., 1440., 1080.));
    }

    #[test]
    fn a_filled_screen_has_no_bars_and_crops_around_the_middle() {
        assert_eq!(covering(16. / 9., (1920, 1080)), (0., 0., 1920., 1080.));
        assert_eq!(covering(16. / 9., (2560, 1600)), (-142., 0., 2844., 1600.));
        assert_eq!(covering(4. / 3., (1920, 1080)), (0., -180., 1920., 1440.));
        assert_eq!(covering(1920. / 816., (1920, 1080)), (-311., 0., 2541., 1080.));
        for room in [(1, 1), (333, 777), (3840, 1600)] {
            for shape in [0.5, 4. / 3., 16. / 9., 2.39] {
                let (left, top, wide, high) = covering(shape, room);
                assert!(left <= 0. && top <= 0.);
                assert!(left + wide >= room.0 as f32 && top + high >= room.1 as f32);
            }
        }
        assert_eq!(covering(200., (1920, 1080)), placed(200., (1920, 1080)));
    }

    #[test]
    fn only_shrinking_averages() {
        assert_eq!(taps(1920, 2560.), 1.);
        assert_eq!(taps(1920, 1920.), 1.);
        assert_eq!(taps(3840, 1920.), 4.);
    }
}
