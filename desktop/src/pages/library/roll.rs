use std::rc::Rc;

use gpui::{App, Axis, EntityId, Pixels, Size, Window, point, px, size};
use gpui_kit::base::VirtualListScrollHandle;

use crate::parts::glide::Glide;

pub struct Roll<L> {
    pub lines: Vec<L>,
    pub sizes: Rc<Vec<Size<Pixels>>>,
    pub scroll: VirtualListScrollHandle,
    pub glide: Glide,
    tops: Vec<f32>,
    unit: f32,
}

pub fn unit(window: &Window) -> f32 {
    f32::from(window.rem_size()) / 16.
}

pub fn tops(heights: &[f32]) -> Vec<f32> {
    let mut tops = Vec::with_capacity(heights.len() + 1);
    let mut top = 0.;
    tops.push(0.);
    for height in heights {
        top += height;
        tops.push(top);
    }
    tops
}

pub fn line_at(tops: &[f32], y: f32) -> usize {
    let after = tops.partition_point(|top| *top <= y);
    after.saturating_sub(1).min(tops.len().saturating_sub(2))
}

pub fn brought(top: f32, bottom: f32, seen: f32, room: f32) -> Option<f32> {
    if top < seen {
        Some(top.max(0.))
    } else if bottom > seen + room {
        Some((bottom - room).min(top).max(0.))
    } else {
        None
    }
}

impl<L> Default for Roll<L> {
    fn default() -> Self {
        let scroll = VirtualListScrollHandle::new();
        let glide = Glide::new(scroll.base_handle().clone(), Axis::Vertical);
        Self { lines: Vec::new(), sizes: Rc::default(), scroll, glide, tops: vec![0.], unit: 1. }
    }
}

impl<L> Roll<L> {
    pub fn fill(&mut self, lines: Vec<L>, heights: &[f32], unit: f32) {
        let sizes: Vec<_> = heights.iter().map(|height| size(px(0.), px(height * unit))).collect();
        if *self.sizes != sizes {
            self.sizes = Rc::new(sizes);
        }
        (self.lines, self.tops, self.unit) = (lines, tops(heights), unit);
        let (room, last) = (self.room(), (self.end() - self.room()).max(0.));
        if room > 0. && !self.lines.is_empty() && self.scrolled() > last {
            self.see(last);
        }
    }

    pub fn scrolled(&self) -> f32 {
        -f32::from(self.scroll.base_handle().offset().y) / self.unit
    }

    pub fn see(&self, y: f32) {
        let handle = self.scroll.base_handle();
        handle.set_offset(point(handle.offset().x, px(-y.max(0.) * self.unit)));
    }

    pub fn top(&self, at: usize) -> f32 {
        self.tops.get(at).copied().unwrap_or_else(|| self.end())
    }

    pub fn tall(&self, at: usize) -> f32 {
        self.top(at + 1) - self.top(at)
    }

    pub fn end(&self) -> f32 {
        self.tops.last().copied().unwrap_or_default()
    }

    pub fn at(&self, y: f32) -> Option<usize> {
        (!self.lines.is_empty()).then(|| line_at(&self.tops, y))
    }

    pub fn room(&self) -> f32 {
        f32::from(self.scroll.base_handle().bounds().size.height) / self.unit
    }

    pub fn left(&self) -> f32 {
        f32::from(self.scroll.base_handle().bounds().left())
    }

    pub fn over(&self) -> f32 {
        f32::from(self.scroll.base_handle().bounds().top())
    }

    pub fn go(&self, y: f32, view: EntityId, window: &mut Window, cx: &mut App) {
        let far = (y - self.scrolled()).abs() > self.room() * 1.5;
        if far {
            self.see(y);
            cx.notify(view);
        } else {
            self.glide.go(-y * self.unit, view, window, cx);
        }
    }

    pub fn bring(&self, at: usize, head: f32, foot: f32, view: EntityId, window: &mut Window, cx: &mut App) {
        let (top, bottom) = (self.top(at) - head, self.top(at + 1));
        let room = self.room() - foot;
        if let Some(y) = brought(top, bottom, self.scrolled(), room) {
            self.go(y, view, window, cx);
        }
    }

    pub fn to_top(&self, view: EntityId, window: &mut Window, cx: &mut App) -> bool {
        let down = self.scrolled() > 1.;
        self.glide.go(0., view, window, cx);
        down
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_found_by_its_place() {
        let tops = tops(&[50., 300., 300., 40.]);
        assert_eq!(tops, [0., 50., 350., 650., 690.]);
        let at = |y| line_at(&tops, y);
        assert_eq!((at(-5.), at(0.), at(49.), at(50.), at(649.)), (0, 0, 0, 1, 2));
        assert_eq!((at(9000.), line_at(&[0.], 10.)), (3, 0));
    }

    #[test]
    fn only_what_is_out_of_sight_is_brought_into_it() {
        assert_eq!(brought(100., 200., 50., 400.), None);
        assert_eq!(brought(20., 120., 50., 400.), Some(20.));
        assert_eq!(brought(500., 600., 50., 400.), Some(200.));
        assert_eq!(brought(500., 1400., 50., 400.), Some(500.));
        assert_eq!(brought(-40., 60., 10., 400.), Some(0.));
    }
}
