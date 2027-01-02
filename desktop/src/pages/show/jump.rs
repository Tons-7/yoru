use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Axis, Context, Entity, Role, ScrollHandle, SharedString, Window, canvas, div, px};
use gpui_kit::TestSupportExt as _;

use super::play;
use super::whole::Whole;
use crate::frame::glow::glow;
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::parts::controls::faded_ends;
use crate::parts::glide::Glide;
use crate::parts::{Space, TARGET, rail, ring_inside};

pub const TALL: f32 = TARGET;
const AROUND: f32 = 40.;
const LEAST_NAME: f32 = 120.;
const MOST_NAME: f32 = 420.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Seasons,
    Episodes,
    Related,
    Cast,
    Credits,
    Alike,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum There {
    #[default]
    Coming,
    No,
    Yes,
    Failed,
}

impl Part {
    pub const SHOW: [Self; 6] = [Self::Seasons, Self::Episodes, Self::Related, Self::Cast, Self::Credits, Self::Alike];
    pub const FILM: [Self; 5] = [Self::Seasons, Self::Related, Self::Cast, Self::Credits, Self::Alike];

    pub fn order(film: bool) -> &'static [Self] {
        if film { &Self::FILM } else { &Self::SHOW }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Seasons => "to-seasons",
            Self::Episodes => "to-episodes",
            Self::Related => "to-related",
            Self::Cast => "to-cast",
            Self::Credits => "to-credits",
            Self::Alike => "to-alike",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub part: Part,
    pub name: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub current: Option<Part>,
    pub stuck: bool,
    pub near: Vec<Part>,
}

pub struct Sight {
    pub line: f32,
    pub bottom: f32,
    pub at_end: bool,
    pub stuck: bool,
}

impl Seen {
    pub fn of(tops: &[(Part, f32)], sight: Sight) -> Self {
        let passed = tops.iter().rfind(|(_, top)| *top <= sight.line + 1.);
        let last = tops.last().filter(|(_, top)| sight.at_end && sight.stuck && *top < sight.bottom);
        let current = last.or(passed).or(tops.first()).map(|(part, _)| *part);
        let near = tops.iter().filter(|(_, top)| *top < sight.bottom * 2.).map(|(part, _)| *part).collect();
        Self { current, stuck: sight.stuck, near }
    }
}

pub type Go = Rc<dyn Fn(Part, &mut Window, &mut App)>;

pub struct Jump {
    whole: Entity<Whole>,
    stops: Vec<Stop>,
    current: Option<Part>,
    go: Go,
    scroll: ScrollHandle,
    glide: Glide,
    turned: bool,
    name_wide: Rc<Cell<f32>>,
    name_room: Rc<Cell<f32>>,
}

fn brought(left: f32, right: f32, wide: f32, now: f32) -> Option<f32> {
    if left + now < AROUND {
        (now < 0.).then(|| (AROUND - left).min(0.))
    } else if right + now > wide - AROUND {
        Some(wide - AROUND - right)
    } else {
        None
    }
}

fn room_for_name(name: f32, tabs: f32, need: f32) -> f32 {
    (name + tabs - need).clamp(LEAST_NAME, MOST_NAME)
}

impl Jump {
    pub fn new(whole: Entity<Whole>, go: Go, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        let scroll = ScrollHandle::new();
        let glide = Glide::new(scroll.clone(), Axis::Horizontal);
        let (name_wide, name_room) = (Rc::default(), Rc::new(Cell::new(LEAST_NAME)));
        Self { whole, stops: Vec::new(), current: None, go, scroll, glide, turned: false, name_wide, name_room }
    }

    pub fn show(&mut self, stops: Vec<Stop>, current: Option<Part>, cx: &mut Context<Self>) {
        if self.stops != stops || self.current != current {
            self.turned |= self.current != current;
            (self.stops, self.current) = (stops, current);
            cx.notify();
        }
    }

    fn bring(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.scroll.bounds();
        let at = self.stops.iter().position(|stop| Some(stop.part) == self.current);
        let Some(own) = at.and_then(|at| self.scroll.bounds_for_item(at)).filter(|_| view.size.width > px(0.)) else {
            return;
        };
        self.turned = false;
        let (left, right) = (f32::from(own.left() - view.left()), f32::from(own.right() - view.left()));
        let now = f32::from(self.scroll.offset().x);
        if let Some(to) = brought(left, right, view.size.width.into(), now) {
            self.glide.go(to, cx.entity_id(), window, cx);
        }
    }

    fn measure(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (scroll, name, room) = (self.scroll.clone(), self.name_wide.clone(), self.name_room.clone());
        let (one, last) = (f32::from(window.rem_size()) / 16., self.stops.len().saturating_sub(1));
        let view = cx.weak_entity();
        canvas(
            move |_, window, _| {
                let (Some(first), Some(last)) = (scroll.bounds_for_item(0), scroll.bounds_for_item(last)) else {
                    return;
                };
                let need = f32::from(last.right() - first.left()) / one;
                let now = room_for_name(name.get() / one, f32::from(scroll.bounds().size.width) / one, need + 1.);
                if name.get() > 0. && (room.replace(now) - now).abs() > 1. {
                    window.on_next_frame(move |_, cx| {
                        view.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    fn stop(&self, stop: &Stop, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let on = self.current == Some(stop.part);
        let (go, part) = (self.go.clone(), stop.part);
        let (ring, text) = (ring_inside(look), look.text);
        let spoken: SharedString = if on { format!("{}, in view", stop.name).into() } else { stop.name.clone() };
        div()
            .id(part.id())
            .role(Role::Link)
            .aria_label(spoken)
            .tab_index(0)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(6.))
            .h(u(TALL))
            .min_w(u(TARGET))
            .px(u(10.))
            .rounded(u(8.))
            .cursor_pointer()
            .label_words()
            .whitespace_nowrap()
            .text_color(if on { look.text } else { look.muted })
            .hover(move |it| it.text_color(text))
            .focus_visible(move |it| it.shadow(ring))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                go(part, window, cx);
            })
            .child(stop.name.clone())
            .when(on, |it| {
                it.child(
                    div().absolute().left(u(10.)).right(u(10.)).bottom(u(4.)).h(u(3.)).rounded_full().bg(look.accent),
                )
            })
            .test_support()
    }

    fn head(&self, cx: &mut Context<Self>) -> gpui::Div {
        let look = look::of(cx).clone();
        let known = self.whole.read(cx).known(cx);
        let wide = self.name_wide.clone();
        let measure = canvas(move |bounds, _, _| wide.set(bounds.size.width.into()), |_, _, _, _| {});
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(12.))
            .child(
                picture(known.cover.map(SharedString::from))
                    .colour(known.colour.map(SharedString::from))
                    .w(u(28.))
                    .h(u(42.))
                    .flex_none()
                    .rounded(u(4.)),
            )
            .child(
                div()
                    .relative()
                    .child(measure.absolute().inset_0())
                    .max_w(u(self.name_room.get()))
                    .strong_words()
                    .text_color(look.text)
                    .truncate()
                    .child(SharedString::from(known.title)),
            )
            .child(play::small(&self.whole, cx))
    }
}

impl Render for Jump {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let space = Space::of(window);
        if self.turned {
            self.bring(window, cx);
        }
        let head = (!space.narrow()).then(|| self.head(cx));
        let measure = (!space.narrow()).then(|| self.measure(window, cx));
        let play = space.narrow().then(|| div().flex_none().child(play::small(&self.whole, cx)));
        let stops: Vec<_> = self.stops.iter().map(|stop| self.stop(stop, cx)).collect();
        div()
            .w_full()
            .h(u(TALL))
            .pl(u(space.left() - rail()))
            .pr(u(space.class.side()))
            .flex()
            .items_center()
            .gap(u(12.))
            .relative()
            .bg(look.page)
            .border_b_1()
            .border_color(look.line)
            .child(glow(&look, 1.))
            .children(head)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .id("stops")
                            .role(Role::Navigation)
                            .aria_label("Parts of this page")
                            .w_full()
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&self.scroll)
                            .flex()
                            .items_center()
                            .children(stops),
                    )
                    .child(faded_ends(&self.scroll, look.page))
                    .child(self.glide.wheel()),
            )
            .children(measure)
            .children(play)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOPS: [(Part, f32); 4] =
        [(Part::Seasons, 400.), (Part::Episodes, 500.), (Part::Cast, 1500.), (Part::Alike, 2600.)];

    fn seen(scrolled: f32, stuck: bool, at_end: bool) -> Seen {
        let tops = TOPS.map(|(part, top)| (part, top - scrolled));
        Seen::of(&tops, Sight { line: 100., bottom: 860., at_end, stuck })
    }

    #[test]
    fn the_strip_moves_only_as_far_as_the_stop_needs() {
        assert_eq!(brought(0., 80., 300., 0.), None);
        assert_eq!(brought(100., 180., 300., 0.), None);
        assert_eq!(brought(250., 330., 300., 0.), Some(-70.));
        assert_eq!(brought(0., 80., 300., -70.), Some(0.));
        assert_eq!(brought(90., 170., 300., -70.), Some(-50.));
    }

    #[test]
    fn the_name_takes_what_the_tabs_leave() {
        assert_eq!(room_for_name(120., 500., 300.), 320.);
        assert_eq!(room_for_name(320., 300., 300.), 320.);
        assert_eq!(room_for_name(120., 200., 300.), LEAST_NAME);
        assert_eq!(room_for_name(60., 1500., 300.), MOST_NAME);
    }

    #[test]
    fn the_part_under_the_line_is_marked() {
        assert_eq!(seen(0., false, false).current, Some(Part::Seasons));
        assert_eq!(seen(400., true, false).current, Some(Part::Episodes));
        assert_eq!(seen(1399., true, false).current, Some(Part::Cast));
    }

    #[test]
    fn a_short_last_part_is_marked_at_the_end_of_the_page() {
        assert_eq!(seen(1900., true, false).current, Some(Part::Cast));
        assert_eq!(seen(1900., true, true).current, Some(Part::Alike));
        assert_eq!(seen(0., false, true).current, Some(Part::Seasons));
    }

    #[test]
    fn parts_are_near_within_one_more_window() {
        assert_eq!(seen(0., false, false).near, [Part::Seasons, Part::Episodes, Part::Cast]);
        assert_eq!(seen(1000., true, false).near.len(), 4);
        assert_eq!(
            Seen::of(&[], Sight { line: 0., bottom: 0., at_end: true, stuck: true }),
            Seen { stuck: true, ..Seen::default() }
        );
    }

    #[test]
    fn a_film_has_the_order_of_a_series_without_episodes() {
        let series = Part::order(false).iter().filter(|part| **part != Part::Episodes);
        assert!(series.eq(Part::order(true)));
        assert_eq!(Part::order(true).last(), Some(&Part::Alike));
    }
}
