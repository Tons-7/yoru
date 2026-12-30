pub const SHAPE: (u32, u32) = (1920, 1080);

pub const BLACK: [u8; 4] = [0, 0, 0, 255];
pub const CLEAR: [u8; 4] = [0; 4];

const BARS: [[u8; 4]; 7] = [
    [255, 0, 0, 255],
    [0, 255, 0, 255],
    [0, 0, 255, 255],
    [255, 255, 0, 255],
    [0, 255, 255, 255],
    [255, 0, 255, 255],
    [160, 160, 160, 255],
];
const EDGE: [u8; 4] = [255; 4];
const HALF_WHITE: [u8; 4] = [128; 4];

pub fn film(x: usize, y: usize, width: usize, height: usize) -> [u8; 4] {
    let edge = (height / 90).max(2);
    if x < edge || y < edge || x + edge >= width || y + edge >= height {
        return EDGE;
    }
    BARS[x * BARS.len() / width]
}

pub fn titles(x: usize, y: usize, width: usize, height: usize) -> [u8; 4] {
    if !(height * 6 / 10..height * 7 / 10).contains(&y) || !(width / 4..width * 3 / 4).contains(&x) {
        CLEAR
    } else if x < width / 2 {
        EDGE
    } else {
        HALF_WHITE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_film_has_a_white_edge_around_seven_bars() {
        let at = |x, y| film(x, y, 1920, 1080);
        assert_eq!([at(0, 500), at(1919, 500), at(900, 0), at(900, 1079)], [EDGE; 4]);
        for (bar, colour) in BARS.iter().enumerate() {
            assert_eq!(at(1920 * (2 * bar + 1) / 14, 540), *colour);
        }
    }

    #[test]
    fn the_titles_are_clear_around_a_white_and_a_half_white_block() {
        let at = |x, y| titles(x, y, 1920, 1080);
        assert_eq!([at(0, 0), at(960, 540), at(300, 700), at(1919, 1079)], [CLEAR; 4]);
        assert_eq!([at(500, 700), at(1400, 700)], [EDGE, HALF_WHITE]);
    }

    #[test]
    fn tiny_surfaces_have_a_colour_everywhere() {
        for (width, height) in [(1, 1), (2, 3), (7, 1)] {
            for (x, y) in (0..width).flat_map(|x| (0..height).map(move |y| (x, y))) {
                film(x, y, width, height);
                titles(x, y, width, height);
            }
        }
    }
}
