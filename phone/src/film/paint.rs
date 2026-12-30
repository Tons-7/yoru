use super::piece::Piece;
use super::rules::Area;

pub struct Canvas<'a> {
    pub pixels: &'a mut [u8],
    pub stride: usize,
    pub width: u32,
    pub height: u32,
}

fn part(value: u32, share: u32) -> u32 {
    let whole = value * share + 128;
    (whole + (whole >> 8)) >> 8
}

pub fn blend(under: &mut [u8; 4], [red, green, blue]: [u8; 3], share: u32) {
    let left = 255 - share;
    for (below, above) in under.iter_mut().zip([red, green, blue, 255]) {
        *below = (part(above as u32, share) + part(*below as u32, left)).min(255) as u8;
    }
}

pub fn bounds(pieces: &[Piece]) -> Area {
    pieces
        .iter()
        .map(|piece| Area::new(piece.x, piece.y, piece.width, piece.height))
        .fold(Area::default(), |all, one| all.with(&one))
}

impl Canvas<'_> {
    fn whole(&self) -> Area {
        Area::new(0, 0, self.width, self.height)
    }

    fn row(&mut self, y: i32, left: i32, right: i32) -> &mut [u8] {
        let start = y as usize * self.stride;
        &mut self.pixels[(start + left as usize) * 4..(start + right as usize) * 4]
    }

    pub fn clear(&mut self, area: Area) {
        let area = area.within(&self.whole());
        if !area.is_empty() {
            for y in area.top..area.bottom {
                self.row(y, area.left, area.right).fill(0);
            }
        }
    }

    pub fn piece(&mut self, piece: &Piece, area: Area) {
        let own = Area::new(piece.x, piece.y, piece.width, piece.height);
        let seen = own.within(&area).within(&self.whole());
        if seen.is_empty() || piece.color[3] == 0 {
            return;
        }
        let [red, green, blue, alpha] = piece.color;
        let (skip, wide) = ((seen.left - own.left) as usize, piece.width as usize);
        for y in seen.top..seen.bottom {
            let from = (y - own.top) as usize * wide + skip;
            let cover = &piece.cover[from..from + seen.width() as usize];
            let row = self.row(y, seen.left, seen.right).as_chunks_mut::<4>().0;
            for (under, &cover) in row.iter_mut().zip(cover) {
                match part(cover as u32, alpha as u32) {
                    0 => {}
                    255 => *under = [red, green, blue, 255],
                    share => blend(under, [red, green, blue], share),
                }
            }
        }
    }

    pub fn repaint(&mut self, pieces: &[Piece], area: Area) {
        self.clear(area);
        for piece in pieces {
            self.piece(piece, area);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(x: i32, y: i32, width: u32, height: u32, color: [u8; 4], cover: u8) -> Piece {
        Piece { x, y, width, height, color, cover: vec![cover; (width * height) as usize] }
    }

    fn painted(pieces: &[Piece], area: Area) -> Vec<u8> {
        let mut pixels = vec![9; 6 * 4 * 4];
        Canvas { pixels: &mut pixels, stride: 6, width: 5, height: 4 }.repaint(pieces, area);
        pixels
    }

    fn at(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
        pixels[(y * 6 + x) * 4..][..4].try_into().unwrap()
    }

    const ALL: Area = Area { left: 0, top: 0, right: 5, bottom: 4 };

    #[test]
    fn colors_are_weighed_by_their_cover() {
        let mut under = [0; 4];
        blend(&mut under, [255, 100, 0], 128);
        assert_eq!(under, [128, 50, 0, 128]);
        blend(&mut under, [255, 255, 255], 255);
        assert_eq!(under, [255; 4]);
        let mut same = [10, 20, 30, 40];
        blend(&mut same, [255, 255, 255], 0);
        assert_eq!(same, [10, 20, 30, 40]);
    }

    #[test]
    fn a_color_is_never_brighter_than_its_cover() {
        for share in 0..=255 {
            for first in [0, 1, 77, 128, 254, 255] {
                let mut under = [0; 4];
                blend(&mut under, [255, 3, 200], first);
                blend(&mut under, [255, 90, 255], share);
                assert!(under[..3].iter().all(|part| *part <= under[3]), "{first} {share} {under:?}");
            }
        }
    }

    #[test]
    fn pieces_are_cut_at_the_edges() {
        let pixels =
            painted(&[piece(-2, -1, 4, 3, [255, 0, 0, 255], 255), piece(4, 3, 9, 9, [0, 255, 0, 255], 255)], ALL);
        assert_eq!(at(&pixels, 1, 1), [255, 0, 0, 255]);
        assert_eq!(at(&pixels, 2, 1), [0; 4]);
        assert_eq!(at(&pixels, 0, 2), [0; 4]);
        assert_eq!(at(&pixels, 4, 3), [0, 255, 0, 255]);
        assert_eq!(at(&pixels, 5, 3), [9; 4]);
        painted(&[piece(i32::MIN, i32::MAX, 2, 2, [1, 2, 3, 255], 255)], ALL);
    }

    #[test]
    fn only_the_given_area_is_touched() {
        let area = Area { left: 1, top: 1, right: 3, bottom: 2 };
        let pixels = painted(&[piece(0, 0, 5, 4, [8, 8, 8, 255], 255)], area);
        for (x, y) in (0..5).flat_map(|x| (0..4).map(move |y| (x, y))) {
            let inside = (1..3).contains(&x) && y == 1;
            assert_eq!(at(&pixels, x, y), if inside { [8, 8, 8, 255] } else { [9; 4] });
        }
        assert_eq!(painted(&[], Area { left: -5, top: -5, right: 99, bottom: 99 })[..4], [0; 4]);
    }

    #[test]
    fn later_pieces_lie_on_top_and_clear_ones_do_nothing() {
        let bottom = piece(0, 0, 2, 2, [255, 255, 255, 255], 255);
        let half = piece(0, 0, 2, 2, [0, 0, 0, 128], 255);
        let none = piece(0, 0, 2, 2, [255, 0, 0, 0], 255);
        assert_eq!(at(&painted(&[bottom, half, none], ALL), 0, 0), [127, 127, 127, 255]);
    }

    #[test]
    fn bounds_hold_every_piece() {
        assert!(bounds(&[]).is_empty());
        let all = bounds(&[piece(3, 4, 5, 6, [0; 4], 0), piece(1, 9, 2, 2, [0; 4], 0)]);
        assert_eq!(all, Area { left: 1, top: 4, right: 8, bottom: 11 });
    }
}
