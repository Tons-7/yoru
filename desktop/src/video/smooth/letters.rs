use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;

use super::super::gpu::{Gpu, Target};
use super::brush::{Brush, Sheet, Work};
use super::share::Canvas;
use super::{Size, is_free};

const TALL: u32 = 600;
const LINES: u32 = 480;
const CELL: u32 = 16;
const LEVELS: usize = 5;

fn working(size: Size) -> Size {
    let (width, height) = (size.0.max(1), size.1.max(1));
    if height <= TALL {
        return (width, height);
    }
    let wide = (u64::from(width) * u64::from(LINES)).div_ceil(u64::from(height));
    (wide as u32, LINES)
}

fn halves(size: Size) -> Vec<Size> {
    std::iter::successors(Some(size), |size| Some((size.0.div_ceil(2), size.1.div_ceil(2)))).take(LEVELS + 1).collect()
}

struct Leaf {
    own: Arc<Canvas>,
    small: Sheet,
    ages: Sheet,
    mask: Arc<Sheet>,
}

pub struct Letters {
    brush: Brush,
    leaves: Vec<Leaf>,
    seen: Sheet,
    cells: Sheet,
    down: Vec<Sheet>,
    up: Vec<Sheet>,
}

pub struct Put {
    from: Arc<Canvas>,
    to: Arc<Canvas>,
    mask: Arc<Sheet>,
    done: AtomicBool,
}

impl Put {
    pub fn another(&self) -> Self {
        let Self { from, to, mask, .. } = self;
        Self { from: from.clone(), to: to.clone(), mask: mask.clone(), done: AtomicBool::new(false) }
    }

    pub fn onto(&self, gpu: &Gpu, brush: &Brush, canvas: &Canvas) -> Result<()> {
        if self.done.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        brush.work(gpu, |work| {
            work.pass("put", &[&self.from.view, &self.to.view, &self.mask.view], &canvas.target, self.mask.around)
        })
    }
}

impl Letters {
    pub fn new(gpu: &Gpu, size: Size, places: usize, hdr: bool) -> Result<Self> {
        let small = working(size);
        let grid = (small.0.div_ceil(CELL), small.1.div_ceil(CELL));
        let leaf = |_| {
            Ok(Leaf {
                own: Arc::new(Canvas::new(gpu, size, hdr)?),
                small: Sheet::new(gpu, small, size, false)?,
                ages: Sheet::new(gpu, small, size, false)?,
                mask: Arc::new(Sheet::new(gpu, small, size, false)?),
            })
        };
        let deep = |size: Size| Sheet::new(gpu, size, size, true);
        let sizes = halves(small);
        Ok(Self {
            brush: Brush::new(gpu)?,
            leaves: (0..places).map(leaf).collect::<Result<_>>()?,
            seen: Sheet::new(gpu, small, size, false)?,
            cells: deep(grid)?,
            down: sizes.iter().map(|size| deep(*size)).collect::<Result<_>>()?,
            up: sizes[..LEVELS].iter().map(|size| deep(*size)).collect::<Result<_>>()?,
        })
    }

    pub fn target(&self, place: usize) -> &Target {
        &self.leaves[place].own.target
    }

    pub fn own(&self, place: usize) -> Arc<Canvas> {
        self.leaves[place].own.clone()
    }

    pub fn is_free(&self, place: usize) -> bool {
        is_free(&self.leaves[place].own) && is_free(&self.leaves[place].mask)
    }

    pub fn put(&self, from: usize, to: usize) -> Put {
        let mask = self.leaves[to].mask.clone();
        Put { from: self.own(from), to: self.own(to), mask, done: AtomicBool::new(false) }
    }

    pub fn repeat(&self, gpu: &Gpu, from: usize, to: usize) {
        self.leaves[to].own.copy_from(gpu, &self.leaves[from].own);
    }

    pub fn lift(&self, gpu: &Gpu, before: Option<usize>, place: usize, into: &Canvas) -> Result<()> {
        self.brush.work(gpu, |work| {
            let leaf = &self.leaves[place];
            self.fill(work, &leaf.small, "shrink", &[&leaf.own.view])?;
            let Some(before) = before.map(|at| &self.leaves[at]) else {
                self.fill(work, &leaf.ages, "blank", &[])?;
                self.fill(work, &leaf.mask, "blank", &[])?;
                return work.pass("copy", &[&leaf.own.view], &into.target, leaf.small.around);
            };
            let (old, new) = (&before.small.view, &leaf.small.view);
            self.fill(work, &self.seen, "look", &[old, new, &before.ages.view])?;
            self.fill(work, &self.cells, "count", &[&self.seen.view])?;
            self.fill(work, &leaf.ages, "keep", &[&self.seen.view, &self.cells.view])?;
            self.fill(work, &leaf.mask, "spread", &[old, new, &leaf.ages.view])?;
            self.fill(work, &self.down[0], "cut", &[new, &leaf.mask.view])?;
            for at in 1..self.down.len() {
                self.fill(work, &self.down[at], "halve", &[&self.down[at - 1].view])?;
            }
            for at in (0..self.up.len()).rev() {
                let under = self.up.get(at + 1).unwrap_or(&self.down[at + 1]);
                self.fill(work, &self.up[at], "heal", &[&self.down[at].view, &under.view])?;
            }
            let given = [&leaf.own.view, &self.up[0].view, &leaf.mask.view];
            work.pass("lift", &given, &into.target, leaf.small.around)
        })
    }

    fn fill(
        &self,
        work: &mut Work<'_>,
        sheet: &Sheet,
        entry: &'static str,
        given: &[&super::super::gpu::View],
    ) -> Result<()> {
        work.pass(entry, given, &sheet.target, sheet.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_films_are_looked_at_small() {
        assert_eq!(working((640, 480)), (640, 480));
        assert_eq!(working((1280, 720)), (854, 480));
        assert_eq!(working((1920, 1080)), (854, 480));
        assert_eq!(working((0, 0)), (1, 1));
        assert_eq!(halves((640, 480)).last(), Some(&(20, 15)));
        assert!(halves((1, 1)).iter().all(|size| *size == (1, 1)));
    }
}
