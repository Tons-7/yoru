use std::collections::VecDeque;

use anyhow::Result;

use super::av::Look;
use super::flow::Shot;

pub const SIDE: usize = 8;
pub const CELLS: usize = SIDE * SIDE;
const WINDOW: usize = 30;
const PER_FRAME: i32 = (CELLS * 4 * 256 / 128) as i32;

pub type Grid = [[i32; 3]; CELLS];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub on: bool,
    pub softened: u64,
    pub trouble: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict {
    Keep,
    Blend(f64),
    Repeat,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Recipe {
    pub size: [f32; 2],
    pub share: f32,
    pub unused: f32,
}

#[derive(Default)]
struct Judge {
    history: VecDeque<i32>,
    last: Option<Grid>,
}

pub trait Hands {
    fn measure(&mut self, shot: &Shot) -> Result<Grid>;

    fn owned(&mut self, shot: &Shot) -> Result<Shot>;

    fn mix(&mut self, last: &Shot, shot: &Shot, share: f64) -> Result<Shot>;

    fn layout(&self, _: &Shot) -> usize {
        0
    }
}

#[derive(Default)]
pub struct Eye {
    judge: Judge,
    last: Option<Shot>,
}

pub fn cell(color: [f32; 4]) -> [i32; 3] {
    std::array::from_fn(|at| (color[at] * 255. + 0.01) as i32)
}

pub fn plane_size(look: &Look, at: usize) -> (usize, usize) {
    let halved = |size: i32, shift: i32| {
        let size = size.max(0) as usize;
        if at == 0 { size } else { (size + (1 << shift) - 1) >> shift }
    };
    (halved(look.width, look.chroma_x), halved(look.height, look.chroma_y))
}

fn alike(one: &Look, other: &Look) -> bool {
    let about = |look: &Look| {
        let size = (look.width, look.height, look.left, look.top, look.shown_width, look.shown_height);
        let kind = (look.depth, look.chroma_x, look.chroma_y, look.matrix, look.transfer, look.full_range);
        (size, kind, look.texture.is_null())
    };
    about(one) == about(other)
}

fn change(one: &Grid, other: &Grid) -> i32 {
    one.iter().flatten().zip(other.iter().flatten()).map(|(one, other)| (one - other).abs()).sum()
}

impl Judge {
    fn recent(&self) -> i32 {
        let weighed = self.history.iter().enumerate().map(|(at, change)| at as i32 * change);
        weighed.sum::<i32>() / self.history.len().max(1) as i32
    }

    fn limit(&self) -> i32 {
        PER_FRAME * self.history.len() as i32
    }

    fn judge(&self, grid: &Grid) -> Verdict {
        let Some(last) = &self.last else { return Verdict::Keep };
        let (limit, recent, change) = (self.limit(), self.recent(), change(grid, last));
        if recent + change < limit {
            Verdict::Keep
        } else if recent >= limit {
            Verdict::Repeat
        } else {
            Verdict::Blend((limit - recent) as f64 / change as f64)
        }
    }

    fn showed(&mut self, grid: Option<Grid>) {
        let change = match (&grid, &self.last) {
            (Some(grid), Some(last)) => change(grid, last),
            _ => 0,
        };
        if self.history.len() == WINDOW {
            self.history.pop_front();
        }
        self.history.push_back(change);
        self.last = grid.or(self.last.take());
    }
}

impl Eye {
    pub fn soften(&mut self, hands: &mut impl Hands, shot: Shot) -> Result<(Shot, bool)> {
        let fits = |last: &Shot| alike(&last.look, &shot.look) && hands.layout(last) == hands.layout(&shot);
        if self.last.as_ref().is_some_and(|last| !fits(last)) {
            *self = Self::default();
        }
        let grid = hands.measure(&shot)?;
        let verdict = self.judge.judge(&grid);
        let (shown, grid) = match (verdict, self.last.take()) {
            (Verdict::Blend(share), Some(last)) => {
                let made = hands.mix(&last, &shot, share)?;
                let grid = hands.measure(&made)?;
                (made, Some(grid))
            }
            (Verdict::Repeat, Some(last)) => {
                let mut again = last.again();
                (again.look.at, again.look.lasts) = (shot.look.at, shot.look.lasts);
                (again, None)
            }
            _ => {
                self.last = Some(hands.owned(&shot)?);
                self.judge.showed(Some(grid));
                return Ok((shot, false));
            }
        };
        self.last = Some(shown.again());
        self.judge.showed(grid);
        Ok((shown, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(light: i32) -> Grid {
        [[light; 3]; CELLS]
    }

    fn run(lights: impl IntoIterator<Item = i32>) -> (Vec<Verdict>, Vec<f64>) {
        let mut judge = Judge::default();
        let (mut said, mut shown, mut last) = (Vec::new(), Vec::new(), 0.);
        for light in lights {
            let verdict = judge.judge(&plain(light));
            last = match verdict {
                Verdict::Keep => light as f64,
                Verdict::Blend(share) => last + (light as f64 - last) * share,
                Verdict::Repeat => last,
            };
            judge.showed((verdict != Verdict::Repeat).then(|| plain(last as i32)));
            said.push(verdict);
            shown.push(last);
        }
        (said, shown)
    }

    fn swing(shown: &[f64]) -> f64 {
        shown.windows(2).map(|pair| (pair[1] - pair[0]).abs()).sum::<f64>() / (shown.len() - 1) as f64
    }

    #[test]
    fn the_limit_grows_like_the_filters_own() {
        let mut judge = Judge::default();
        let limits: Vec<i32> = (0..40)
            .map(|_| {
                judge.showed(Some(plain(9)));
                judge.limit()
            })
            .collect();
        assert_eq!((limits[0], limits[1], limits[29], limits[39]), (512, 1024, 15360, 15360));
    }

    #[test]
    fn late_changes_weigh_most() {
        let mut judge = Judge { last: Some(plain(0)), ..Judge::default() };
        judge.history = VecDeque::from([900, 90, 30]);
        assert_eq!(judge.recent(), (90 + 2 * 30) / 3);
        assert_eq!(judge.judge(&plain(7)), Verdict::Keep);
        assert_eq!(judge.judge(&plain(10)), Verdict::Blend((3. * 512. - 50.) / 1920.));
    }

    #[test]
    fn calm_pictures_pass_untouched() {
        let still = run([120; 90]).0;
        let fade = run((0..120).map(|at| at * 2)).0;
        let cuts = run((0..240).map(|at| if at / 48 % 2 == 0 { 60 } else { 120 })).0;
        for said in [still, fade, cuts] {
            assert!(said.iter().all(|said| *said == Verdict::Keep), "{said:?}");
        }
    }

    #[test]
    fn a_strobe_is_held_down() {
        let (said, shown) = run((0..96).map(|at| if at % 2 == 0 { 10 } else { 240 }));
        assert_eq!(said[0], Verdict::Keep);
        assert!(matches!(said[1], Verdict::Blend(share) if share < 0.05));
        assert!(shown.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 20.), "{shown:?}");
        assert!(swing(&shown) < 6., "{}", swing(&shown));
    }

    #[test]
    fn the_first_flash_is_dimmed_and_the_next_ones_nearly_stand_still() {
        let (said, _) = run([20; 40].into_iter().chain([220, 20]));
        let Verdict::Blend(first) = said[40] else { panic!("{said:?}") };
        let Verdict::Blend(second) = said[41] else { panic!("{said:?}") };
        assert!((first - 15360. / (200. * 192.)).abs() < 1e-9);
        assert!(second < 0.1, "{second}");
    }

    #[test]
    fn small_flicker_is_left_alone() {
        let flicker = (0..90).map(|at| if at % 2 == 0 { 100 } else { 104 });
        let (said, _) = run([100; 30].into_iter().chain(flicker));
        assert!(said.iter().all(|said| *said == Verdict::Keep), "{said:?}");
    }

    #[test]
    fn calm_returns_after_the_flashing() {
        let strobe = (0..48).map(|at| if at % 2 == 0 { 10 } else { 240 });
        let (said, shown) = run(strobe.chain([128; 60]));
        assert_eq!(shown.last(), Some(&128.));
        assert_eq!(said.last(), Some(&Verdict::Keep));
    }

    #[test]
    fn a_jump_starts_afresh() {
        let mut judge = Judge::default();
        for at in 0..40 {
            judge.showed(Some(plain(if at % 2 == 0 { 0 } else { 250 })));
        }
        assert_eq!(judge.judge(&plain(0)), Verdict::Repeat);
        judge = Judge::default();
        assert_eq!(judge.judge(&plain(250)), Verdict::Keep);
        judge.showed(Some(plain(250)));
        assert_eq!(judge.history, [0]);
    }

    #[test]
    fn a_cell_counts_whole_steps_of_light() {
        assert_eq!(cell([0., 128. / 255., 1., 0.3]), [0, 128, 255]);
        assert_eq!(cell([0.5, 0.999, 0.0039, 0.]), [127, 254, 1]);
    }
}
