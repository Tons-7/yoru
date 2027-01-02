use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Axis, Bounds, Div, ElementId, EntityId, FocusHandle, Keystroke, MouseButton, Pixels, ScrollHandle,
    Subscription, Window, canvas, div, px,
};
use gpui_kit::component::scroll::Scrollbar;

use crate::look::u;
use crate::parts::glide::Glide;
use crate::parts::{BAR, below};

const AROUND: f32 = 400.;
const ABOVE: f32 = BAR + 12.;
const BELOW: f32 = 24.;
const LINE: f32 = 80.;
const GROWS_FOR: Duration = Duration::from_millis(1500);

fn one(window: &Window) -> f32 {
    f32::from(window.rem_size()) / 16.
}

fn target(top: f32, bottom: f32, seen: f32, height: f32) -> Option<f32> {
    if top < seen + ABOVE {
        return Some((top - ABOVE).max(0.));
    }
    (bottom > seen + height - BELOW).then(|| (bottom - height + BELOW).min(top - ABOVE).max(0.))
}

fn between(tops: &[f32], from: f32, to: f32) -> Range<usize> {
    let count = tops.len().saturating_sub(1);
    let first = tops.iter().skip(1).take_while(|end| **end <= from).count();
    let last = tops.iter().take(count).take_while(|top| **top < to).count();
    first.min(last)..last
}

pub fn even(count: usize, height: f32) -> Vec<f32> {
    (0..=count).map(|at| at as f32 * height).collect()
}

pub fn stacked(heights: impl IntoIterator<Item = f32>) -> Vec<f32> {
    let mut tops = vec![0.];
    for height in heights {
        tops.push(tops.last().copied().unwrap_or_default() + height);
    }
    tops
}

pub struct Back {
    to: Option<f32>,
    since: Option<Instant>,
}

impl Back {
    pub fn to(offset: f32) -> Self {
        Self { to: (offset < 0.).then_some(offset), since: None }
    }

    pub fn waits(&self) -> bool {
        self.to.is_some()
    }
}

#[derive(Clone)]
pub struct Track {
    scroll: ScrollHandle,
    glide: Glide,
    page: EntityId,
    root: Rc<Cell<Pixels>>,
}

impl Track {
    pub fn new(page: EntityId) -> Self {
        let scroll = ScrollHandle::new();
        Self { glide: Glide::new(scroll.clone(), Axis::Vertical), scroll, page, root: Rc::default() }
    }

    pub fn glide(&self) -> Glide {
        self.glide.clone()
    }

    pub fn offset(&self) -> f32 {
        f32::from(self.scroll.offset().y)
    }

    pub fn place(&self, offset: f32) {
        self.scroll.set_offset(gpui::point(px(0.), px(offset)));
    }

    pub fn come_back(&self, back: &mut Back, ready: bool, window: &Window) {
        let Some(to) = back.to.filter(|_| ready) else { return };
        let most = -f32::from(self.scroll.max_offset().y);
        let late = back.since.get_or_insert_with(Instant::now).elapsed() >= GROWS_FOR;
        if self.offset() < -1. {
            back.to = None;
        } else if most <= to + 1. || late {
            self.place(to.max(most));
            back.to = None;
        } else {
            window.request_animation_frame();
        }
    }

    pub fn to_top(&self, window: &mut Window, cx: &mut App) -> bool {
        let moved = self.offset() < 0.;
        if moved {
            self.glide.go(0., self.page, window, cx);
        }
        moved
    }

    pub fn reveal(&self, top: f32, bottom: f32, window: &mut Window, cx: &mut App) {
        let one = one(window);
        let height = f32::from(self.scroll.bounds().size.height) / one - below(cx);
        if let Some(to) = target(top, bottom, -self.offset() / one, height) {
            self.glide.go(-to * one, self.page, window, cx);
        }
    }

    pub fn draw(&self, id: &'static str, content: impl IntoElement) -> Div {
        let root = self.root.clone();
        let start = canvas(move |bounds, _, _| root.set(bounds.top()), |_, _, _, _| {});
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id(id)
                    .size_full()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .child(start.absolute().top_0().left_0().w_full().h_0())
                            .child(content),
                    ),
            )
            .child(self.glide.wheel())
            .child(Scrollbar::vertical(&self.scroll))
    }

    pub fn scroll_key(&self, press: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
        let one = one(window);
        let height = f32::from(self.scroll.bounds().size.height) / one;
        let end = f32::from(self.scroll.max_offset().y) / one;
        let Some(to) = scrolled(press, -self.offset() / one, height - BAR, end) else { return false };
        self.glide.go(-to * one, self.page, window, cx);
        true
    }

    pub fn hold(&self, id: impl Into<ElementId>, child: impl IntoElement, window: &mut Window, cx: &mut App) -> Div {
        let own = self.clone();
        let held = window.use_keyed_state(id, cx, move |window, cx| {
            let (focus, place) = (cx.focus_handle(), Rc::<Cell<Bounds<Pixels>>>::default());
            let ear = cx.on_focus_in(&focus, window, move |held: &mut Held, window, cx| {
                if window.last_input_was_keyboard() {
                    let (one, place) = (one(window), held.place.get());
                    let top = f32::from(place.top() - own.root.get()) / one;
                    own.reveal(top, top + f32::from(place.size.height) / one, window, cx);
                }
            });
            Held { focus, place, _ear: ear }
        });
        let (focus, place) = held.read_with(cx, |held, _| (held.focus.clone(), held.place.clone()));
        let measured = canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {});
        div()
            .relative()
            .track_focus(&focus)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(measured.absolute().inset_0())
            .child(child)
    }
}

struct Held {
    focus: FocusHandle,
    place: Rc<Cell<Bounds<Pixels>>>,
    _ear: Subscription,
}

fn scrolled(press: &Keystroke, seen: f32, page: f32, end: f32) -> Option<f32> {
    if press.modifiers.modified() {
        return None;
    }
    let to = match press.key.as_str() {
        "up" => seen - LINE,
        "down" => seen + LINE,
        "pageup" => seen - page,
        "pagedown" => seen + page,
        "home" => 0.,
        "end" => end,
        _ => return None,
    };
    Some(to.clamp(0., end.max(0.)))
}

#[derive(Clone)]
pub struct Strip {
    track: Track,
    place: Rc<Cell<Pixels>>,
    line: Rc<Cell<Bounds<Pixels>>>,
}

impl Strip {
    pub fn new(track: &Track) -> Self {
        Self { track: track.clone(), place: Rc::default(), line: Rc::default() }
    }

    pub fn bounds_of(&self, top: f32, height: f32, window: &Window) -> Bounds<Pixels> {
        let (one, mut row) = (one(window), self.line.get());
        row.origin.y += px(top * one);
        row.size.height = px(height * one);
        row
    }

    pub fn seen(&self, tops: &[f32], window: &Window) -> Range<usize> {
        let one = one(window);
        let from = (-self.track.offset() - f32::from(self.place.get())) / one;
        let height = f32::from(window.viewport_size().height) / one;
        between(tops, from - AROUND, from + height + AROUND)
    }

    pub fn show(&self, top: f32, bottom: f32, window: &mut Window, cx: &mut App) {
        let start = f32::from(self.place.get()) / one(window);
        self.track.reveal(start + top, start + bottom, window, cx);
    }

    pub fn draw(&self, height: f32, children: impl IntoIterator<Item = impl IntoElement>) -> Div {
        let (root, place, page) = (self.track.root.clone(), self.place.clone(), self.track.page);
        let line = self.line.clone();
        let measured = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            line.set(bounds);
            let new = bounds.top() - root.get();
            if (f32::from(new) - f32::from(place.replace(new))).abs() > AROUND / 2. {
                window.on_next_frame(move |_, cx| cx.notify(page));
            }
        };
        div()
            .relative()
            .w_full()
            .h(u(height))
            .child(canvas(measured, |_, _, _, _| {}).absolute().top_0().left_0().w_full().h_0())
            .children(children)
    }
}

pub fn at(top: f32, height: f32, child: impl IntoElement) -> Div {
    div().absolute().left_0().right_0().top(u(top)).h(u(height)).child(child)
}

pub fn step(press: &Keystroke, now: usize, count: usize) -> Option<usize> {
    if press.modifiers.modified() || count == 0 {
        return None;
    }
    let last = count - 1;
    Some(
        match press.key.as_str() {
            "up" => now.saturating_sub(1),
            "down" => now + 1,
            "home" => 0,
            "end" => last,
            "pageup" => now.saturating_sub(8),
            "pagedown" => now + 8,
            _ => return None,
        }
        .min(last),
    )
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;

    fn press(key: &str) -> Keystroke {
        Keystroke { key: key.into(), ..Keystroke::default() }
    }

    #[test]
    fn only_rows_near_the_window_are_drawn() {
        let tops = even(500, 64.);
        assert_eq!(between(&tops, 0., 640.), 0..10);
        assert_eq!(between(&tops, 6400., 7040.), 100..110);
        assert_eq!(between(&tops, 90_000., 91_000.), 500..500);
        assert_eq!(between(&tops, -900., -100.), 0..0);
        assert_eq!(between(&even(0, 64.), 0., 100.), 0..0);
    }

    #[test]
    fn heights_become_places() {
        assert_eq!(stacked([40., 64., 64.]), vec![0., 40., 104., 168.]);
    }

    #[test]
    fn keys_move_inside_the_list() {
        assert_eq!(step(&press("down"), 2, 3), Some(2));
        assert_eq!(step(&press("up"), 0, 3), Some(0));
        assert_eq!(step(&press("end"), 0, 3), Some(2));
        assert_eq!(step(&press("pagedown"), 1, 30), Some(9));
        assert_eq!(step(&press("x"), 1, 30), None);
        assert_eq!(step(&press("down"), 0, 0), None);
    }

    #[test]
    fn a_hidden_row_comes_into_sight() {
        assert_eq!(target(100., 160., 0., 800.), None);
        assert_eq!(target(1000., 1064., 0., 800.), Some(288.));
        assert_eq!(target(100., 164., 400., 800.), Some(40.));
    }

    #[test]
    fn keys_scroll_a_page_and_stop_at_its_ends() {
        assert_eq!(scrolled(&press("down"), 0., 700., 1000.), Some(80.));
        assert_eq!(scrolled(&press("pagedown"), 600., 700., 1000.), Some(1000.));
        assert_eq!(scrolled(&press("up"), 10., 700., 1000.), Some(0.));
        assert_eq!(scrolled(&press("end"), 0., 700., -5.), Some(0.));
        assert_eq!(scrolled(&press("enter"), 0., 700., 1000.), None);
    }

    struct Tall {
        track: Track,
        rows: Vec<FocusHandle>,
    }

    impl Render for Tall {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let rows = self.rows.iter().enumerate().map(|(at, focus)| {
                let row = div().h(px(100.)).w_full().track_focus(focus);
                self.track.hold(("row", at), row, window, cx)
            });
            let rows: Vec<_> = rows.collect();
            div().relative().size_full().child(self.track.draw("tall", div().children(rows)))
        }
    }

    #[gpui_kit::test]
    fn what_takes_focus_by_key_comes_into_sight(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = cx.open_window(gpui::size(px(800.), px(600.)), |_, cx| Tall {
            track: Track::new(cx.entity_id()),
            rows: (0..20).map(|_| cx.focus_handle()).collect(),
        });
        let (track, rows) = window.update(cx, |tall, _, _| (tall.track.clone(), tall.rows.clone())).unwrap();
        let mut offsets = Vec::new();
        for row in [1, 12, 0] {
            cx.update_window(window.into(), |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
                window.press("x", cx);
                rows[row].focus(window, cx);
            })
            .unwrap();
            for _ in 0..3 {
                cx.run_until_parked();
                cx.update_window(window.into(), |_, window, cx| window.render_frame(cx)).unwrap();
            }
            offsets.push(track.offset());
        }
        assert_eq!(offsets, [0., -724., 0.]);
    }
}
