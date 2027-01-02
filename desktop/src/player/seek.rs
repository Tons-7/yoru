use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Corners, Entity, EventEmitter, FocusHandle, Focusable, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Role, SharedString, Window, black, canvas, div, px, relative, white,
};
use gpui_kit::TestSupportExt as _;

use super::bits::{Spot, along, glass, measure};
use super::core::Core;
use super::peeks::Peeks;
use crate::look::{self, Look, Words, u};
use crate::parts::button::spinner;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::touch::{Touch, Toucher};
use crate::parts::{icon, motion, ring};
use crate::rules::library::clock_time;
use crate::rules::skipping::{Part, bar_marks, part_at, part_name};
use crate::server::episodes::Skip;

const LINE: f32 = 4.;
const LINE_OVER: f32 = 6.;
const HANDLE: f32 = 14.;
const GAP: f64 = 3.;
const PREVIEW: f32 = 240.;
const TALLEST: f32 = 180.;
const PILL: f32 = 30.;
const PILL_TIME: Duration = Duration::from_millis(130);
const BOUNCE: Duration = Duration::from_millis(260);

pub enum Moved {
    To(f64),
    Drag,
    Mark { at: f64, ending: bool },
}

pub struct Seek {
    core: Entity<Core>,
    peeks: Entity<Peeks>,
    bar: Spot,
    held: Option<f64>,
    over: Option<f64>,
    focus: FocusHandle,
    toucher: Toucher,
    pub scale: f32,
    pub jump: Jump,
}

#[derive(Default)]
pub struct Jump {
    pub on: bool,
    pub back: bool,
    pub count: SharedString,
    pub since: Option<Instant>,
}

impl EventEmitter<Moved> for Seek {}

impl Focusable for Seek {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub left: f64,
    pub width: f64,
}

pub fn pieces(cuts: &[f64], wide: f64) -> Vec<Piece> {
    let gap = if wide > 0. { GAP / wide } else { 0. };
    let mut at: Vec<f64> = cuts.iter().copied().filter(|cut| *cut > gap * 2. && *cut < 1. - gap * 2.).collect();
    at.sort_by(f64::total_cmp);
    at.dedup_by(|b, a| *b - *a < gap * 2.);
    let ends = at.iter().copied().chain([1.]);
    let mut from = 0.;
    ends.map(|end| {
        let last = end >= 1.;
        let piece = Piece { left: from, width: (end - from - if last { 0. } else { gap }).max(0.) };
        from = end;
        piece
    })
    .collect()
}

pub fn filled(piece: Piece, to: f64) -> f32 {
    if piece.width <= 0. { 0. } else { ((to - piece.left) / piece.width).clamp(0., 1.) as f32 }
}

fn cuts(skips: &[Skip], length: f64) -> Vec<f64> {
    if length <= 0. {
        return Vec::new();
    }
    skips.iter().flat_map(|skip| [skip.start / length, skip.end / length]).collect()
}

fn picture_size(wide: f32, tall: f32) -> (f32, f32) {
    let most = wide / PREVIEW * TALLEST;
    let height = wide * tall;
    if height > most { (most / tall, most) } else { (wide, height) }
}

fn pill_size(count: &str, scale: f32) -> (f32, f32) {
    ((44. + 9.5 * count.chars().count() as f32) * scale, PILL * scale)
}

fn kept_inside(at: f32, long: f32, bar: f32) -> f32 {
    if bar <= long { 0. } else { at.clamp(long / 2., bar - long / 2.) - at }
}

fn mark_colour(kind: &str, look: &Look) -> gpui::Hsla {
    match Part::of(kind) {
        Some(Part::Recap | Part::Preview | Part::Eyecatch) => look.wait,
        _ => look.air,
    }
}

impl Seek {
    pub fn new(core: Entity<Core>, cx: &mut Context<Self>) -> Self {
        let peeks = cx.new(Peeks::new);
        cx.observe(&core, |seek, core, cx| {
            let core = core.read(cx);
            let stream = core.described().unwrap_or_default().to_string();
            let (film, parts, calm) = (core.film(), core.parts().clone(), core.status().waiting);
            seek.peeks.update(cx, |peeks, cx| {
                peeks.of(&stream, film, cx);
                peeks.arrived(&parts, calm);
            });
            cx.notify();
        })
        .detach();
        cx.observe(&peeks, |_, _, cx| cx.notify()).detach();
        Self {
            core,
            peeks,
            bar: Rc::default(),
            toucher: Toucher::default(),
            held: None,
            over: None,
            focus: cx.focus_handle(),
            scale: 1.,
            jump: Jump::default(),
        }
    }

    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    pub fn leave(&mut self) {
        self.over = None;
    }

    pub fn shown_part(&self) -> Option<f64> {
        self.held
    }

    fn press(&mut self, x: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        self.held = Some(along(self.bar.get(), x));
        self.over = None;
        self.focus.focus(window, cx);
        cx.emit(Moved::Drag);
        cx.notify();
    }

    pub fn drag(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if self.held.is_some() {
            self.held = Some(along(self.bar.get(), x));
            cx.emit(Moved::Drag);
            cx.notify();
        }
    }

    pub fn let_go(&mut self, cx: &mut Context<Self>) {
        let Some(part) = self.held.take() else { return };
        let length = self.core.read(cx).seen().length;
        if length > 0. {
            cx.emit(Moved::To(part * length));
        }
        cx.notify();
    }

    pub fn give_up(&mut self, cx: &mut Context<Self>) -> bool {
        let held = self.held.take().is_some();
        if held {
            cx.notify();
        }
        held
    }

    fn menu(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.toucher.is_held() {
            return;
        }
        cx.stop_propagation();
        let (length, live) = {
            let core = self.core.read(cx);
            (core.seen().length, core.place().is_some())
        };
        let at = along(self.bar.get(), event.position.x) * length;
        let seek = cx.weak_entity();
        let mark = |words: &'static str, ending: bool| {
            let seek = seek.clone();
            Item::run(words, move |_, cx| {
                seek.update(cx, |_, cx| cx.emit(Moved::Mark { at, ending })).ok();
            })
        };
        let time = clock_time(at);
        let copied = time.clone();
        let mut items = Vec::new();
        if live {
            items.push(mark("Mark opening starts here", false).icon("flag"));
            items.push(mark("Mark ending starts here", true).icon("flag"));
            items.push(Item::line());
        }
        items.push(
            Item::run("Copy time", move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone())))
                .icon("copy")
                .note(time),
        );
        layers::menu("", items, At::Point(event.position), window, cx);
    }

    fn preview(&self, at: f64, length: f64, skips: &[Skip], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let picture = self.picture(at * length, cx);
        let look = look::of(cx);
        let bar = self.bar.get();
        let wide = f32::from(bar.size.width).max(1.);
        let half = self.preview_width() / 2.;
        let middle = (at as f32 * wide).clamp(half.min(wide / 2.), (wide - half).max(wide / 2.));
        let name = part_at(skips, at * length).map(|skip| part_name(&skip.kind));
        let mark = self.core.read(cx).marking();
        let words = match (name, mark) {
            (_, true) => Some("Ends here".to_string()),
            (name, _) => name,
        };
        div().absolute().bottom(u(40.)).left(px(middle)).child(
            div()
                .relative()
                .left(px(-half))
                .w(px(half * 2.))
                .flex()
                .flex_col()
                .items_center()
                .gap(u(6.))
                .children(picture)
                .child(
                    div()
                        .flex()
                        .gap(u(8.))
                        .px(u(10.))
                        .py(u(4.))
                        .rounded(u(8.))
                        .bg(if look.plain { look.float } else { black().opacity(0.8) })
                        .label_words()
                        .text_color(white())
                        .child(clock_time(at * length))
                        .children(words.map(|words| div().text_color(glass(0.75)).child(words))),
                ),
        )
    }

    fn preview_width(&self) -> f32 {
        PREVIEW * if self.scale > 1. { 4. / 3. } else { self.scale }
    }

    fn picture(&self, seconds: f64, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let picture = self.peeks.update(cx, |peeks, cx| peeks.at(seconds, cx))?;
        let size = picture.size(0);
        let (width, height) = picture_size(self.preview_width(), size.height.0 as f32 / size.width.0.max(1) as f32);
        let round = u(10.);
        Some(
            div()
                .w(px(width))
                .h(px(height))
                .rounded(round)
                .overflow_hidden()
                .border_1()
                .border_color(glass(0.2))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let corners = Corners::all(round.to_pixels(window.rem_size()));
                            let _ = window.paint_image(bounds, bounds, corners, picture, 0, false);
                        },
                    )
                    .size_full(),
                ),
        )
    }

    pub fn row_height() -> f32 {
        44.
    }
}

impl Render for Seek {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let core = self.core.read(cx);
        let status = core.seen();
        let length = status.length;
        let skips = core.skips(cx);
        let ranges = skips.as_ref().map_or(&[][..], |skips| &skips.ranges);
        let loaded: Vec<(f64, f64)> = match core.loaded() {
            Some(loaded) if loaded.complete => vec![(0., 1.)],
            Some(loaded) if length > 0. => {
                loaded.ranges.iter().map(|(from, to)| (from / length, to / length)).collect()
            }
            _ if length > 0. => vec![(status.seconds / length, status.read_to / length)],
            _ => Vec::new(),
        };
        let now = if length > 0. { (status.seconds / length).clamp(0., 1.) } else { 0. };
        let at = self.held.unwrap_or(now);
        let missing = self.held.is_none() && status.waiting && !core.arrived_at(status.seconds);
        let focused = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let lively = self.held.is_some() || self.over.is_some() || focused;
        let line = if lively { LINE_OVER } else { LINE } * self.scale;
        let wide = f64::from(self.bar.get().size.width);
        let accent = look.accent;
        let bits = pieces(&cuts(ranges, length), wide).into_iter().map(|piece| {
            let part = |part: f32, colour| {
                div().absolute().left_0().top_0().bottom_0().w(relative(part)).bg(colour).rounded_full()
            };
            let arrived = loaded.iter().filter_map(|(from, to)| {
                let left = filled(piece, *from);
                let right = filled(piece, *to);
                (right > left).then(|| {
                    div().absolute().top_0().bottom_0().left(relative(left)).w(relative(right - left)).bg(glass(0.3))
                })
            });
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(piece.left as f32))
                .w(relative(piece.width as f32))
                .rounded_full()
                .overflow_hidden()
                .bg(glass(0.22))
                .children(arrived)
                .child(part(filled(piece, at), accent))
        });
        let marks: Vec<_> = bar_marks(ranges, length)
            .into_iter()
            .zip(ranges)
            .map(|(mark, skip)| {
                div()
                    .absolute()
                    .top(u(12. * self.scale.max(1.)))
                    .left(relative(mark.left.clamp(0., 1.) as f32))
                    .w(relative(mark.width.min(1. - mark.left.clamp(0., 1.)) as f32))
                    .h(px(2.))
                    .rounded_full()
                    .bg(mark_colour(&skip.kind, &look))
            })
            .collect();
        let pointed = self.held.or(self.over).filter(|_| length > 0.);
        let preview = pointed.map(|at| self.preview(at.clamp(0., 1.), length, ranges, cx));
        if preview.is_none() {
            self.peeks.update(cx, |peeks, _| peeks.rest());
        }
        let handle = HANDLE * self.scale;
        let counts = self.jump.on && self.held.is_none();
        let pill = motion::here("seek-pill", counts, PILL_TIME, window, cx);
        let missing = missing && pill <= 0.;
        let since = self.jump.since.map_or(1., |at| (at.elapsed().as_secs_f32() / BOUNCE.as_secs_f32()).min(1.));
        let since = if cx.reduce_motion() { 1. } else { since };
        if pill > 0. && since < 1. {
            window.request_animation_frame();
        }
        let bounce = 1. + 0.14 * (1. - since).powi(2);
        let (pill_long, pill_tall) = pill_size(&self.jump.count, self.scale);
        let long = handle + (pill_long * bounce - handle) * pill;
        let tall = handle + (pill_tall * bounce - handle) * pill;
        let bar_long = wide as f32 * 16. / f32::from(window.rem_size());
        let aside = kept_inside(at as f32 * bar_long, long, bar_long) * pill;
        let counted = (pill > 0.).then(|| {
            let sign = if self.jump.back { "rewind" } else { "fast-forward" };
            div()
                .id("counted")
                .role(Role::Status)
                .aria_label(self.jump.count.clone())
                .flex()
                .when(!self.jump.back, |it| it.flex_row_reverse())
                .items_center()
                .gap(u(4. * self.scale))
                .strong_words()
                .text_size(u(15. * self.scale))
                .line_height(u(20. * self.scale))
                .whitespace_nowrap()
                .text_color(black())
                .opacity(pill * pill)
                .child(icon(sign).size(u(14. * self.scale)).text_color(black()))
                .child(self.jump.count.clone())
                .test_support()
        });
        let shadow = if focused { ring(&look) } else { Vec::new() };
        let spoken = format!("{} of {}", clock_time(at * length), clock_time(length));
        div()
            .id("position")
            .role(Role::Slider)
            .aria_label("Position")
            .aria_value(spoken)
            .aria_numeric_value(at * length)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(length)
            .track_focus(&self.focus.clone().tab_stop(true))
            .relative()
            .flex_1()
            .min_w(u(60.))
            .h(u(Self::row_height()))
            .flex()
            .items_center()
            .cursor_pointer()
            .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(|seek, over: &bool, _, cx| {
                if !over && seek.over.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|seek, event: &MouseMoveEvent, _, cx| {
                if seek.held.is_none() {
                    seek.over = Some(along(seek.bar.get(), event.position.x));
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|seek, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    seek.press(event.position.x, window, cx);
                }),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(|seek, event, window, cx| seek.menu(event, window, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|seek, _: &MouseUpEvent, _, cx| seek.let_go(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|seek, _: &MouseUpEvent, _, cx| seek.let_go(cx)))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(measure(&self.bar))
            .child(
                div().relative().w_full().h(u(line)).children(bits).children(marks).child(
                    div()
                        .absolute()
                        .top(u((line - tall) / 2.))
                        .left(relative(at as f32))
                        .ml(u(aside - long / 2.))
                        .w(u(long))
                        .h(u(tall))
                        .rounded_full()
                        .shadow(shadow)
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if missing { black().opacity(0.7) } else { white() })
                        .children(counted)
                        .when(missing, |it| it.child(spinner("arriving", handle, white()))),
                ),
            )
            .children(preview)
            .child(self.toucher.area({
                let seek = cx.weak_entity();
                move |touch, window, cx| {
                    let follow = |seek: &mut Self, cx: &mut Context<Self>| match touch {
                        Touch::Down(at) => seek.press(at.x, window, cx),
                        Touch::Move(at) => seek.drag(at.x, cx),
                        Touch::Up(at) => {
                            seek.drag(at.x, cx);
                            seek.let_go(cx);
                        }
                        Touch::Lost => {
                            seek.give_up(cx);
                        }
                    };
                    seek.update(cx, follow).ok();
                }
            }))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_without_parts_is_one_piece() {
        assert_eq!(pieces(&[], 600.), vec![Piece { left: 0., width: 1. }]);
    }

    #[test]
    fn parts_leave_a_gap_of_three_pixels() {
        let made = pieces(&[0.5], 300.);
        assert_eq!(made.len(), 2);
        assert!((made[0].width - 0.49).abs() < 1e-9, "{made:?}");
        assert_eq!((made[1].left, made[1].width), (0.5, 0.5));
    }

    #[test]
    fn cuts_at_the_ends_or_on_top_of_each_other_are_left_out() {
        assert_eq!(pieces(&[0., 0.001, 1.], 300.).len(), 1);
        assert_eq!(pieces(&[0.5, 0.501, 0.2], 300.).len(), 3);
        assert_eq!(pieces(&[f64::NAN, 0.5], 300.).len(), 2);
    }

    #[test]
    fn the_pill_stays_inside_the_bar() {
        assert_eq!(kept_inside(300., 80., 600.), 0.);
        assert_eq!(kept_inside(0., 80., 600.), 40.);
        assert_eq!(kept_inside(595., 80., 600.), -35.);
        assert_eq!(kept_inside(10., 80., 0.), 0.);
    }

    #[test]
    fn the_small_picture_keeps_its_shape() {
        assert_eq!(picture_size(240., 9. / 16.), (240., 135.));
        assert_eq!(picture_size(240., 0.75), (240., 180.));
        assert_eq!(picture_size(320., 2.), (120., 240.));
    }

    #[test]
    fn a_piece_fills_only_inside_itself() {
        let piece = Piece { left: 0.5, width: 0.25 };
        assert_eq!((filled(piece, 0.2), filled(piece, 0.625), filled(piece, 0.9)), (0., 0.5, 1.));
        assert_eq!(filled(Piece { left: 0., width: 0. }, 1.), 0.);
    }
}
