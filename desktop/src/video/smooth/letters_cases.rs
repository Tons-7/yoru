use super::super::extras_cases::{input, read};
use super::super::gpu::Gpu;
use super::Size;
use super::brush::Brush;
use super::letters::Letters;
use super::share::{Canvas, Pen};

const SIZE: Size = (320, 240);
const LINE: (u32, u32) = (180, 200);

#[derive(Clone, Copy, PartialEq)]
enum Line {
    None,
    First,
    Other,
}

fn bar(x: u32, y: u32, line: Line) -> Option<u8> {
    let wide = if line == Line::First { 10 } else { 14 };
    if line == Line::None || !(60..260).contains(&x) || !(LINE.0..LINE.1).contains(&y) {
        return None;
    }
    Some(if x % wide < 4 { 250 } else { 5 })
}

fn frame(at: u32, line: Line) -> Vec<u8> {
    let pixel = |x: u32, y: u32| {
        let ground = 90 + ((x + at * 3) / 12 + y / 12) % 2 * 40;
        let light = bar(x, y, line).unwrap_or(ground as u8);
        [light, light, light, 255]
    };
    (0..SIZE.1).flat_map(|y| (0..SIZE.0).flat_map(move |x| pixel(x, y))).collect()
}

struct Table {
    gpu: Gpu,
    pen: Pen,
    letters: Letters,
    brush: Brush,
    into: Canvas,
    next: usize,
}

impl Table {
    fn new(gpu: Gpu) -> Self {
        let pen = Pen::new(&gpu).unwrap();
        let letters = Letters::new(&gpu, SIZE, 3, false).unwrap();
        let (brush, into) = (Brush::new(&gpu).unwrap(), Canvas::new(&gpu, SIZE, false).unwrap());
        Self { gpu, pen, letters, brush, into, next: 0 }
    }

    fn lift(&mut self, line: Line) -> Vec<u8> {
        let place = self.next % 3;
        let before = self.next.checked_sub(1).map(|next| next % 3);
        let drawn = input(&self.gpu, SIZE, &frame(self.next as u32, line));
        let (letters, into) = (&self.letters, &self.into);
        self.pen
            .draw(|gpu| {
                self.brush.work(gpu, |work| work.pass("copy", &[&drawn], letters.target(place), SIZE))?;
                letters.lift(gpu, before, place, into)
            })
            .unwrap();
        self.next += 1;
        read(&self.gpu, &self.into.view)
    }

    fn lift_six(&mut self, line: Line) -> Vec<u8> {
        for _ in 0..5 {
            self.lift(line);
        }
        self.lift(line)
    }

    fn put(&self) -> Vec<u8> {
        let canvas = Canvas::new(&self.gpu, SIZE, false).unwrap();
        let plain = input(&self.gpu, SIZE, &frame(0, Line::None));
        self.brush.work(&self.gpu, |work| work.pass("copy", &[&plain], &canvas.target, SIZE)).unwrap();
        let (from, to) = ((self.next - 2) % 3, (self.next - 1) % 3);
        self.letters.put(from, to).onto(&self.gpu, &self.brush, &canvas).unwrap();
        read(&self.gpu, &canvas.view)
    }
}

fn left(picture: &[u8], line: Line) -> usize {
    let bright = |x: u32, y: u32| picture[((y * SIZE.0 + x) * 4) as usize] > 200;
    let inner = (LINE.0 + 6..LINE.1 - 6).flat_map(|y| (80..240).map(move |x| (x, y)));
    inner.filter(|(x, y)| bar(*x, *y, line) == Some(250) && bright(*x, *y)).count()
}

fn all(line: Line) -> usize {
    left(&frame(0, line), line)
}

#[test]
fn letters_are_lifted_out_and_put_back() {
    let Ok(gpu) = Gpu::open() else { return };
    let mut table = Table::new(gpu);
    let first = table.lift(Line::First);
    assert_eq!(left(&first, Line::First), all(Line::First));
    let lifted = table.lift_six(Line::First);
    assert!(left(&lifted, Line::First) * 50 < all(Line::First));
    assert!(left(&table.put(), Line::First) * 100 > all(Line::First) * 98);
}

#[test]
fn a_new_line_never_mixes_with_the_old_one() {
    let Ok(gpu) = Gpu::open() else { return };
    let mut table = Table::new(gpu);
    table.lift_six(Line::First);
    let changed = table.lift(Line::Other);
    assert!(left(&changed, Line::Other) * 100 > all(Line::Other) * 95);
    table.lift_six(Line::Other);
    assert!(left(&table.put(), Line::Other) * 100 > all(Line::Other) * 98);
}

#[test]
fn a_film_without_letters_stays_as_it_is() {
    let Ok(gpu) = Gpu::open() else { return };
    let mut table = Table::new(gpu);
    assert!(table.lift_six(Line::None) == frame(5, Line::None));
}
