struct Shape {
    fix: usize,
    blocks: &'static [(usize, usize)],
    marks: &'static [usize],
}

const SHAPES: [Shape; 10] = [
    Shape { fix: 10, blocks: &[(1, 16)], marks: &[] },
    Shape { fix: 16, blocks: &[(1, 28)], marks: &[6, 18] },
    Shape { fix: 26, blocks: &[(1, 44)], marks: &[6, 22] },
    Shape { fix: 18, blocks: &[(2, 32)], marks: &[6, 26] },
    Shape { fix: 24, blocks: &[(2, 43)], marks: &[6, 30] },
    Shape { fix: 16, blocks: &[(4, 27)], marks: &[6, 34] },
    Shape { fix: 18, blocks: &[(4, 31)], marks: &[6, 22, 38] },
    Shape { fix: 22, blocks: &[(2, 38), (2, 39)], marks: &[6, 24, 42] },
    Shape { fix: 22, blocks: &[(3, 36), (2, 37)], marks: &[6, 26, 46] },
    Shape { fix: 26, blocks: &[(4, 43), (1, 44)], marks: &[6, 28, 50] },
];

impl Shape {
    fn data(&self) -> usize {
        self.blocks.iter().map(|(count, size)| count * size).sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    pub side: usize,
    dark: Vec<bool>,
}

impl Code {
    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.side + x]
    }

    pub fn runs(&self) -> Vec<(usize, usize, usize)> {
        let mut runs = Vec::new();
        for y in 0..self.side {
            let mut x = 0;
            while x < self.side {
                let long = (x..self.side).take_while(|x| self.dark(*x, y)).count();
                if long > 0 {
                    runs.push((x, y, long));
                }
                x += long.max(1);
            }
        }
        runs
    }
}

pub fn encode(text: &str) -> Option<Code> {
    let bytes = text.as_bytes();
    let head = |version: usize| if version > 9 { 3 } else { 2 };
    let (at, shape) = SHAPES.iter().enumerate().find(|(at, shape)| bytes.len() + head(at + 1) <= shape.data())?;
    let version = at + 1;
    let words = woven(&packed(bytes, version, shape.data()), shape);
    let plain = Board::new(version, shape);
    (0..8)
        .map(|mask| plain.with(&words, mask))
        .map(|board| (board.cost(), board))
        .min_by_key(|(cost, _)| *cost)
        .map(|(_, board)| Code { side: board.side, dark: board.dark })
}

fn packed(bytes: &[u8], version: usize, room: usize) -> Vec<u8> {
    let mut bits = Vec::with_capacity(room * 8);
    let mut push = |value: usize, count: usize| bits.extend((0..count).rev().map(|at| value >> at & 1 == 1));
    push(4, 4);
    push(bytes.len(), if version > 9 { 16 } else { 8 });
    bytes.iter().for_each(|byte| push(usize::from(*byte), 8));
    push(0, 4);
    let whole = |byte: &[bool]| byte.iter().enumerate().fold(0, |sum, (at, on)| sum | u8::from(*on) << (7 - at));
    let mut words: Vec<u8> = bits.chunks(8).map(whole).collect();
    words.truncate(room);
    let filler = [0xec, 0x11].into_iter().cycle().take(room - words.len());
    words.extend(filler);
    words
}

fn times(mut one: u8, mut two: u8) -> u8 {
    let mut sum = 0;
    while two > 0 {
        if two & 1 == 1 {
            sum ^= one;
        }
        one = one << 1 ^ if one & 0x80 > 0 { 0x1d } else { 0 };
        two >>= 1;
    }
    sum
}

fn divisor(count: usize) -> Vec<u8> {
    let mut parts = vec![0; count];
    parts[count - 1] = 1;
    let mut root = 1;
    for _ in 0..count {
        for at in 0..count {
            parts[at] = times(parts[at], root) ^ parts.get(at + 1).copied().unwrap_or(0);
        }
        root = times(root, 2);
    }
    parts
}

fn repair(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut left = vec![0; divisor.len()];
    for byte in data {
        let lead = byte ^ left[0];
        left.rotate_left(1);
        left[divisor.len() - 1] = 0;
        left.iter_mut().zip(divisor).for_each(|(kept, part)| *kept ^= times(*part, lead));
    }
    left
}

fn woven(data: &[u8], shape: &Shape) -> Vec<u8> {
    let divisor = divisor(shape.fix);
    let mut rest = data;
    let mut blocks = Vec::new();
    for size in shape.blocks.iter().flat_map(|(count, size)| std::iter::repeat_n(*size, *count)) {
        let (block, after) = rest.split_at(size);
        blocks.push((block, repair(block, &divisor)));
        rest = after;
    }
    let longest = blocks.iter().map(|(block, _)| block.len()).max().unwrap_or(0);
    let data = (0..longest).flat_map(|at| blocks.iter().filter_map(move |(block, _)| block.get(at).copied()));
    let fixes = (0..shape.fix).flat_map(|at| blocks.iter().map(move |(_, fix)| fix[at]));
    data.chain(fixes).collect()
}

#[derive(Clone)]
struct Board {
    side: usize,
    dark: Vec<bool>,
    fixed: Vec<bool>,
}

fn checked(value: usize, bits: usize, pattern: usize) -> usize {
    let mut left = value << bits;
    let top = |value: usize| usize::BITS - value.leading_zeros();
    while top(left) as usize > bits {
        left ^= pattern << (top(left) - top(pattern));
    }
    value << bits | left
}

fn masked(mask: usize, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (x + y).is_multiple_of(3),
        4 => (x / 3 + y / 2).is_multiple_of(2),
        5 => x * y % 2 + x * y % 3 == 0,
        6 => (x * y % 2 + x * y % 3).is_multiple_of(2),
        _ => ((x + y) % 2 + x * y % 3).is_multiple_of(2),
    }
}

impl Board {
    fn new(version: usize, shape: &Shape) -> Self {
        let side = version * 4 + 17;
        let mut board = Self { side, dark: vec![false; side * side], fixed: vec![false; side * side] };
        for at in 0..side {
            board.fix(6, at, at % 2 == 0);
            board.fix(at, 6, at % 2 == 0);
        }
        for (x, y) in [(3, 3), (side - 4, 3), (3, side - 4)] {
            board.corner(x, y);
        }
        let last = shape.marks.len().saturating_sub(1);
        for (row, y) in shape.marks.iter().enumerate() {
            for (column, x) in shape.marks.iter().enumerate() {
                if !matches!((row, column), (0, 0)) && (row, column) != (0, last) && (row, column) != (last, 0) {
                    board.mark(*x, *y);
                }
            }
        }
        board.say_mask(0);
        if version >= 7 {
            let bits = checked(version, 12, 0x1f25);
            for at in 0..18 {
                let (along, across) = (at / 3, side - 11 + at % 3);
                board.fix(across, along, bits >> at & 1 == 1);
                board.fix(along, across, bits >> at & 1 == 1);
            }
        }
        board
    }

    fn fix(&mut self, x: usize, y: usize, dark: bool) {
        let at = y * self.side + x;
        (self.dark[at], self.fixed[at]) = (dark, true);
    }

    fn corner(&mut self, middle_x: usize, middle_y: usize) {
        for y in (middle_y + 1).saturating_sub(5)..=(middle_y + 4).min(self.side - 1) {
            for x in (middle_x + 1).saturating_sub(5)..=(middle_x + 4).min(self.side - 1) {
                let far = x.abs_diff(middle_x).max(y.abs_diff(middle_y));
                if far <= 4 {
                    self.fix(x, y, far != 2 && far != 4);
                }
            }
        }
    }

    fn mark(&mut self, middle_x: usize, middle_y: usize) {
        for y in middle_y - 2..=middle_y + 2 {
            for x in middle_x - 2..=middle_x + 2 {
                self.fix(x, y, x.abs_diff(middle_x).max(y.abs_diff(middle_y)) != 1);
            }
        }
    }

    fn say_mask(&mut self, mask: usize) {
        let bits = checked(mask, 10, 0x537) ^ 0x5412;
        let on = |at: usize| bits >> at & 1 == 1;
        let side = self.side;
        for at in 0..15 {
            let down = match at {
                0..=5 => at,
                6 | 7 => at + 1,
                _ => side - 15 + at,
            };
            let left = match at {
                0..=7 => side - 1 - at,
                8 => 7,
                _ => 14 - at,
            };
            self.fix(8, down, on(at));
            self.fix(left, 8, on(at));
        }
        self.fix(8, side - 8, true);
    }

    fn path(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let side = self.side;
        let columns = (0..side).rev().step_by(2).map(|right| if right <= 6 { right.saturating_sub(1) } else { right });
        columns
            .take((side - 1) / 2)
            .enumerate()
            .flat_map(move |(turn, right)| {
                (0..side).flat_map(move |at| {
                    let y = if turn % 2 == 0 { side - 1 - at } else { at };
                    [(right, y), (right - 1, y)]
                })
            })
            .filter(|(x, y)| !self.fixed[y * self.side + x])
    }

    fn with(&self, words: &[u8], mask: usize) -> Self {
        let mut board = self.clone();
        board.say_mask(mask);
        let bits = words.iter().flat_map(|word| (0..8).rev().map(move |at| word >> at & 1 == 1));
        for ((x, y), bit) in self.path().zip(bits.chain(std::iter::repeat(false))) {
            board.dark[y * self.side + x] = bit != masked(mask, x, y);
        }
        board
    }

    fn cost(&self) -> usize {
        let side = self.side;
        let row = |y: usize| (0..side).map(move |x| self.dark[y * side + x]).collect::<Vec<_>>();
        let column = |x: usize| (0..side).map(move |y| self.dark[y * side + x]).collect::<Vec<_>>();
        let lines: usize = (0..side).map(|at| line_cost(&row(at)) + line_cost(&column(at))).sum();
        let mut squares = 0;
        for y in 0..side - 1 {
            for x in 0..side - 1 {
                let at = y * side + x;
                let same = [at + 1, at + side, at + side + 1].iter().all(|near| self.dark[*near] == self.dark[at]);
                squares += usize::from(same) * 3;
            }
        }
        let dark = self.dark.iter().filter(|dark| **dark).count();
        let balance = (dark * 20).abs_diff(side * side * 10) / (side * side) * 10;
        lines + squares + balance
    }
}

fn line_cost(line: &[bool]) -> usize {
    const LOOKS_LIKE_A_CORNER: [[bool; 11]; 2] = [
        [true, false, true, true, true, false, true, false, false, false, false],
        [false, false, false, false, true, false, true, true, true, false, true],
    ];
    let same = line.chunk_by(|one, two| one == two).map(<[bool]>::len);
    let runs: usize = same.filter(|long| *long >= 5).map(|long| long - 2).sum();
    let corners = line.windows(11).filter(|part| LOOKS_LIKE_A_CORNER.iter().any(|corner| corner == part)).count();
    runs + corners * 40
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_words_are_those_of_the_standard() {
        let data = [32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17];
        assert_eq!(repair(&data, &divisor(10)), [196, 35, 39, 119, 235, 215, 231, 226, 93, 23]);
    }

    #[test]
    fn the_words_about_mask_and_version_are_those_of_the_standard() {
        assert_eq!(checked(0, 10, 0x537) ^ 0x5412, 0b101010000010010);
        assert_eq!(checked(5, 10, 0x537) ^ 0x5412, 0b100000011001110);
        assert_eq!(checked(7, 12, 0x1f25), 0b000111110010010100);
        assert_eq!(checked(10, 12, 0x1f25), 0b001010010011010011);
    }

    fn read_back(code: &Code) -> Vec<u8> {
        let version = (code.side - 17) / 4;
        let shape = &SHAPES[version - 1];
        let plain = Board::new(version, shape);
        let said = (0..15).filter(|at| {
            let down = match at {
                0..=5 => *at,
                6 | 7 => at + 1,
                _ => code.side - 15 + at,
            };
            code.dark(8, down)
        });
        let said = said.fold(0, |sum, at| sum | 1 << at) ^ 0x5412;
        let mask = said >> 10;
        let bits: Vec<bool> = plain.path().map(|(x, y)| code.dark(x, y) != masked(mask, x, y)).collect();
        let words: Vec<u8> =
            bits.chunks_exact(8).map(|byte| byte.iter().fold(0, |sum, on| sum << 1 | u8::from(*on))).collect();
        let sizes: Vec<usize> =
            shape.blocks.iter().flat_map(|(count, size)| std::iter::repeat_n(*size, *count)).collect();
        let mut blocks: Vec<Vec<u8>> = vec![Vec::new(); sizes.len()];
        let mut from = words.iter();
        for at in 0..sizes.iter().max().copied().unwrap() {
            for (block, size) in blocks.iter_mut().zip(&sizes) {
                if at < *size {
                    block.push(*from.next().unwrap());
                }
            }
        }
        let data = blocks.concat();
        let wide = version > 9;
        let nibbles: Vec<u8> = data.iter().flat_map(|byte| [byte >> 4, byte & 15]).collect();
        let count = nibbles[1..if wide { 5 } else { 3 }].iter().fold(0, |sum, part| sum * 16 + usize::from(*part));
        let from = if wide { 5 } else { 3 };
        nibbles[from..from + count * 2].chunks(2).map(|pair| pair[0] << 4 | pair[1]).collect()
    }

    #[test]
    fn every_size_can_be_read_back() {
        for long in [1, 14, 15, 26, 42, 62, 84, 106, 122, 152, 180, 213] {
            let text: String = "https://yoru.example/?token=0aZ9-_".chars().cycle().take(long).collect();
            let code = encode(&text).unwrap();
            assert_eq!(read_back(&code), text.as_bytes(), "{long}");
        }
    }

    #[test]
    fn a_text_too_long_has_no_code() {
        assert!(encode(&"a".repeat(213)).is_some());
        assert!(encode(&"a".repeat(214)).is_none());
    }

    #[test]
    fn runs_cover_exactly_the_dark_squares() {
        let code = encode("http://192.168.1.20:4321/?token=abc").unwrap();
        let dark = (0..code.side * code.side).filter(|at| code.dark(at % code.side, at / code.side)).count();
        assert_eq!(code.runs().iter().map(|(.., long)| long).sum::<usize>(), dark);
    }
}
