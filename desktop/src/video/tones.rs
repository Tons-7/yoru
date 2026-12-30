#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tones {
    pub red: f64,
    pub blue: f64,
    pub full: bool,
}

const SD: (f64, f64) = (0.299, 0.114);
const HD: (f64, f64) = (0.2126, 0.0722);
const SMPTE240M: (f64, f64) = (0.212, 0.087);
const FCC: (f64, f64) = (0.30, 0.11);

impl Tones {
    pub const fn new((red, blue): (f64, f64), full: bool) -> Self {
        Self { red, blue, full }
    }

    pub const fn hd() -> Self {
        Self::new(HD, false)
    }

    pub fn of_script(named: i32) -> Option<Self> {
        Some(match named {
            0 | 3 => Self::new(SD, false),
            4 => Self::new(SD, true),
            5 => Self::new(HD, false),
            6 => Self::new(HD, true),
            7 => Self::new(SMPTE240M, false),
            8 => Self::new(SMPTE240M, true),
            9 => Self::new(FCC, false),
            10 => Self::new(FCC, true),
            _ => return None,
        })
    }

    fn room(&self) -> (f64, f64, f64) {
        if self.full { (0., 255., 255.) } else { (16., 219., 224.) }
    }

    pub fn seen_as(&self, film: &Self, [red, green, blue]: [u8; 3]) -> [u8; 3] {
        let [red, green, blue] = [red, green, blue].map(|part| part as f64 / 255.);
        let light = self.red * red + (1. - self.red - self.blue) * green + self.blue * blue;
        let tints = [(blue - light) / (1. - self.blue), (red - light) / (1. - self.red)];
        let ((black, most, tint), (new_black, new_most, new_tint)) = (self.room(), film.room());
        let light = (black + light * most - new_black) / new_most;
        let [blue, red] = tints.map(|part| part * tint / new_tint);
        let (blue, red) = (light + blue * (1. - film.blue), light + red * (1. - film.red));
        let green = (light - film.red * red - film.blue * blue) / (1. - film.red - film.blue);
        [red, green, blue].map(|part| (part * 255.).round().clamp(0., 255.) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_change_like_in_the_web_player() {
        let old = Tones::of_script(0).unwrap();
        let film = Tones::hd();
        assert_eq!(old.seen_as(&film, [200, 0, 0]), [217, 19, 0]);
        assert_eq!(old.seen_as(&film, [0, 200, 0]), [0, 169, 0]);
        assert_eq!(old.seen_as(&film, [0, 0, 200]), [0, 12, 208]);
        assert_eq!(old.seen_as(&film, [100, 150, 200]), [95, 148, 203]);
        let full = Tones::of_script(6).unwrap();
        assert_eq!(full.seen_as(&film, [0, 200, 0]), [0, 213, 0]);
    }

    #[test]
    fn greys_and_the_same_matrix_stay() {
        let (old, new) = (Tones::of_script(3).unwrap(), Tones::of_script(5).unwrap());
        for grey in [0, 1, 90, 254, 255] {
            assert_eq!(old.seen_as(&new, [grey; 3]), [grey; 3]);
        }
        for color in [[255, 0, 0], [1, 2, 3], [250, 128, 7]] {
            assert_eq!(new.seen_as(&Tones::hd(), color), color);
        }
        assert_eq!((Tones::of_script(1), Tones::of_script(2)), (None, None));
    }
}
