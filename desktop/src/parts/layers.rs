use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, AnyView, App, Bounds, Context, Entity, FocusHandle, Focusable, Pixels, Point, Role,
    SharedString, Window, WindowId, deferred, div, point, px,
};
use gpui_kit::base::FocusTrapElement as _;

use super::button::{button, icon_button};
use super::grow::{self, Face, Place, grow};
use super::menu::{Item, Menu};
use super::motion;
use crate::look::{self, Class, Words, u};

const EDGE: f32 = 8.;
const SLIDE: f32 = 64.;
const GO: Duration = Duration::from_millis(170);
const WIDEST_BUTTON: f32 = 420.;
const TALLEST_BUTTON: f32 = 80.;
const ABOVE_ALL: usize = 100;
const TALLEST_TOP: f32 = 0.7;
const TALLEST_SHEET: f32 = 0.85;
const SHEET_ENDS: (f32, f32) = (8., 12.);

pub(super) fn tallest_menu(window: &Window) -> Pixels {
    let tall = window.viewport_size().height;
    let line = px(2.);
    if super::Space::of(window).narrow() {
        tall * TALLEST_SHEET - window.rem_size() * ((SHEET_ENDS.0 + SHEET_ENDS.1) / 16.) - line
    } else {
        tall - px(2. * EDGE) - line
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Point(Point<Pixels>),
    Under(Bounds<Pixels>),
    UnderRight(Bounds<Pixels>),
    Above(Bounds<Pixels>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Menu(At),
    Panel(At, f32),
    Sheet,
    Dialog(f32),
    Top(f32),
    Stage,
}

pub type Act = Rc<dyn Fn(&mut Window, &mut App)>;

struct Layer {
    id: u64,
    kind: Kind,
    title: SharedString,
    view: AnyView,
    focus: FocusHandle,
    inside: FocusHandle,
    before: Option<FocusHandle>,
    by_key: bool,
    closed: Option<Act>,
    back: Option<Act>,
}

impl Layer {
    fn quick(&self) -> bool {
        matches!(self.kind, Kind::Menu(_) | Kind::Panel(..) | Kind::Top(_))
    }

    fn sudden(&self) -> bool {
        self.quick() && self.by_key
    }
}

#[derive(Default)]
pub struct Layers {
    list: Vec<Layer>,
    going: Vec<Layer>,
    last: u64,
}

#[derive(Default)]
struct Known(std::collections::HashMap<WindowId, Entity<Layers>>);

impl gpui::Global for Known {}

pub fn install(window: &Window, cx: &mut App) -> Entity<Layers> {
    let layers = cx.new(|_| Layers::default());
    let id = window.window_handle().window_id();
    cx.default_global::<Known>().0.insert(id, layers.clone());
    layers
}

pub fn forget(window: WindowId, cx: &mut App) {
    cx.default_global::<Known>().0.remove(&window);
}

fn here(window: &Window, cx: &App) -> Option<Entity<Layers>> {
    cx.try_global::<Known>()?.0.get(&window.window_handle().window_id()).cloned()
}

fn show(kind: Kind, title: SharedString, view: AnyView, focus: FocusHandle, window: &mut Window, cx: &mut App) -> u64 {
    let Some(layers) = here(window, cx) else { return 0 };
    let before = window.focused(cx);
    let by_key = window.last_input_was_keyboard();
    layers.update(cx, |layers, cx| {
        layers.last += 1;
        let id = layers.last;
        layers.going.retain(|old| old.view.entity_id() != view.entity_id());
        layers.list.push(Layer {
            id,
            kind,
            title,
            view,
            focus: focus.clone(),
            inside: cx.focus_handle(),
            before,
            by_key,
            closed: None,
            back: None,
        });
        cx.notify();
        focus.focus(window, cx);
        id
    })
}

pub fn menu(title: impl Into<SharedString>, items: Vec<Item>, at: At, window: &mut Window, cx: &mut App) {
    if items.is_empty() {
        return;
    }
    let title = title.into();
    let menu = cx.new(|cx| Menu::new(title.clone(), items, cx));
    let focus = menu.read(cx).focus().clone();
    show(Kind::Menu(at), title, menu.into(), focus, window, cx);
}

pub fn panel<V: Render + gpui::Focusable>(
    title: impl Into<SharedString>,
    view: Entity<V>,
    at: At,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> u64 {
    let focus = view.focus_handle(cx);
    show(Kind::Panel(at, width), title.into(), view.into(), focus, window, cx)
}

pub fn sheet<V: Render + gpui::Focusable>(
    title: impl Into<SharedString>,
    view: Entity<V>,
    window: &mut Window,
    cx: &mut App,
) -> u64 {
    let focus = view.focus_handle(cx);
    show(Kind::Sheet, title.into(), view.into(), focus, window, cx)
}

pub fn dialog<V: Render + gpui::Focusable>(
    title: impl Into<SharedString>,
    view: Entity<V>,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> u64 {
    let focus = view.focus_handle(cx);
    show(Kind::Dialog(width), title.into(), view.into(), focus, window, cx)
}

pub fn stage<V: Render + gpui::Focusable>(
    title: impl Into<SharedString>,
    view: Entity<V>,
    window: &mut Window,
    cx: &mut App,
) -> u64 {
    let focus = view.focus_handle(cx);
    show(Kind::Stage, title.into(), view.into(), focus, window, cx)
}

pub fn top<V: Render + gpui::Focusable>(
    title: impl Into<SharedString>,
    view: Entity<V>,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> u64 {
    close_search(window, cx);
    let focus = view.focus_handle(cx);
    show(Kind::Top(width), title.into(), view.into(), focus, window, cx)
}

pub fn when_closed(id: u64, run: impl Fn(&mut Window, &mut App) + 'static, window: &Window, cx: &mut App) {
    if let Some(layers) = here(window, cx) {
        layers.update(cx, |layers, _| {
            if let Some(layer) = layers.list.iter_mut().find(|layer| layer.id == id) {
                layer.closed = Some(Rc::new(run));
            }
        });
    }
}

pub fn goes_back(id: u64, to: Act, window: &Window, cx: &mut App) {
    if let Some(layers) = here(window, cx) {
        layers.update(cx, |layers, _| {
            if let Some(layer) = layers.list.iter_mut().find(|layer| layer.id == id) {
                layer.back = Some(to);
            }
        });
    }
}

pub fn step_back(window: &mut Window, cx: &mut App) -> bool {
    let Some(layers) = here(window, cx) else { return false };
    let back = layers.read(cx).list.last().and_then(|layer| layer.back.clone());
    let closed = close(window, cx);
    if let Some(back) = back.filter(|_| closed) {
        back(window, cx);
    }
    closed
}

pub fn any(window: &Window, cx: &App) -> bool {
    here(window, cx).is_some_and(|layers| !layers.read(cx).list.is_empty())
}

fn sheet_wide(class: Class) -> f32 {
    if class == Class::XL { 480. } else { 420. }
}

pub fn sheet_width(window: &Window, cx: &App) -> f32 {
    let class = super::Space::of(window).class;
    let open = here(window, cx)
        .is_some_and(|layers| layers.read(cx).list.iter().any(|layer| matches!(layer.kind, Kind::Sheet)));
    if open && class != Class::S { sheet_wide(class) } else { 0. }
}

pub fn focus_top(window: &mut Window, cx: &mut App) -> bool {
    let Some(layers) = here(window, cx) else { return false };
    let focus = layers.read(cx).list.last().map(|layer| layer.focus.clone());
    focus.inspect(|focus| focus.focus(window, cx)).is_some()
}

pub fn close(window: &mut Window, cx: &mut App) -> bool {
    let Some(layers) = here(window, cx) else { return false };
    let top = layers.read(cx).list.last().map(|layer| layer.id);
    top.is_some_and(|id| close_one(id, window, cx))
}

pub fn close_one(id: u64, window: &mut Window, cx: &mut App) -> bool {
    let Some(layers) = here(window, cx) else { return false };
    let layer = layers.update(cx, |layers, cx| {
        let at = layers.list.iter().position(|layer| layer.id == id)?;
        cx.notify();
        let layer = layers.list.remove(at);
        let (inside, closed) = (layer.inside.clone(), layer.closed.clone());
        let before = match layers.list.get_mut(at) {
            Some(above) => {
                above.before = layer.before.clone();
                None
            }
            None => layer.before.clone(),
        };
        if !layer.sudden() && !cx.reduce_motion() {
            layers.going.push(layer);
            cx.spawn(async move |layers, cx| {
                cx.background_executor().timer(GO).await;
                let gone = |layers: &mut Layers, cx: &mut Context<Layers>| {
                    layers.going.retain(|layer| layer.id != id);
                    cx.notify();
                };
                layers.update(cx, gone).ok();
            })
            .detach();
        }
        Some((before, inside, closed))
    });
    let Some((before, inside, closed)) = layer else { return false };
    if let Some(before) = &before {
        before.focus(window, cx);
    } else if inside.contains_focused(window, cx) {
        window.blur(cx);
    }
    if let Some(closed) = &closed {
        closed(window, cx);
    }
    true
}

pub fn close_search(window: &mut Window, cx: &mut App) -> bool {
    let Some(layers) = here(window, cx) else { return false };
    let open = layers.read(cx).list.iter().find(|layer| matches!(layer.kind, Kind::Top(_))).map(|layer| layer.id);
    open.is_some_and(|id| close_one(id, window, cx))
}

pub fn close_all(window: &mut Window, cx: &mut App) {
    while close(window, cx) {}
}

pub fn walk(window: &mut Window, cx: &mut App, step: fn(&mut Window, &mut App)) {
    step(window, cx);
    let top = here(window, cx).and_then(|layers| {
        let layer = layers.read(cx).list.last()?;
        Some((layer.inside.clone(), layer.focus.clone()))
    });
    let Some((inside, first)) = top else { return };
    let mut seen = Vec::new();
    while !inside.contains_focused(window, cx) {
        let focused = window.focused(cx);
        if seen.contains(&focused) {
            return first.focus(window, cx);
        }
        seen.push(focused);
        step(window, cx);
    }
}

pub struct Question {
    pub title: SharedString,
    pub words: SharedString,
    pub yes: SharedString,
    pub no: SharedString,
    pub red: bool,
}

type Answer = Rc<dyn Fn(&mut Window, &mut App)>;

struct Asked {
    question: Question,
    run: Answer,
    safe: FocusHandle,
}

impl gpui::Focusable for Asked {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.safe.clone()
    }
}

impl Render for Asked {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        let run = self.run.clone();
        let yes = button("yes", self.question.yes.clone());
        let yes = if self.question.red { yes.full_red() } else { yes.main() };
        let no = button("no", self.question.no.clone());
        let words = self.question.words.clone();
        let (yes, no) = match self.question.red {
            true => (yes, no.focus(&self.safe).says(words.clone())),
            false => (yes.focus(&self.safe).says(words.clone()), no),
        };
        div()
            .flex()
            .flex_col()
            .gap(u(20.))
            .child(
                div()
                    .id("question-words")
                    .role(Role::Label)
                    .aria_label(words.clone())
                    .body_words()
                    .text_color(look.body)
                    .child(words),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(u(8.))
                    .child(no.on_click(|_, window, cx| {
                        close(window, cx);
                    }))
                    .child(yes.on_click(move |_, window, cx| {
                        close(window, cx);
                        run(window, cx);
                    })),
            )
    }
}

pub fn ask(question: Question, run: impl Fn(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let title = question.title.clone();
    let asked = cx.new(|cx| Asked { question, run: Rc::new(run), safe: cx.focus_handle() });
    dialog(title, asked, 480., window, cx);
}

fn opens_from(button: Bounds<Pixels>) -> bool {
    let (wide, tall) = (f32::from(button.size.width), f32::from(button.size.height));
    (1. ..=WIDEST_BUTTON).contains(&wide) && (1. ..=TALLEST_BUTTON).contains(&tall)
}

impl Layers {
    fn one(
        &self,
        layer: &Layer,
        stays: bool,
        top: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let look = look::of(cx).clone();
        let id = layer.id;
        let quick = layer.quick();
        let shown = if layer.sudden() { 1. } else { motion::grown(("layer-here", id as usize), stays, window, cx) };
        let words = grow::words(shown, stays);
        let shield = || (!stays).then(|| div().absolute().inset_0().occlude());
        let size = window.viewport_size();
        let body = div()
            .id(("layer", id as usize))
            .occlude()
            .on_any_mouse_down(|event, _, cx| {
                if event.button != gpui::MouseButton::Right {
                    cx.stop_propagation();
                }
            })
            .aria_label(layer.title.clone())
            .text_color(look.text)
            .opacity(words);
        let grown = |place: Place, round: f32, shadow: Vec<gpui::BoxShadow>, from, body: AnyElement| {
            let round = window.rem_size() * (round / 16.);
            let face = Face { fill: look.float, line: look.line, round, shadow };
            grow(("grow", id as usize), place, shown, face, body).from(from).stays(stays).into_any_element()
        };
        let close = cx.listener(move |_, _: &gpui::MouseDownEvent, window, cx| {
            cx.stop_propagation();
            window.defer(cx, move |window, cx| {
                close_one(id, window, cx);
            });
        });
        let under = div()
            .id(("under", id as usize))
            .absolute()
            .inset_0()
            .when(stays, |under| under.occlude().on_any_mouse_down(close));
        let titled = |view: AnyView, side: f32| {
            div()
                .flex()
                .flex_col()
                .size_full()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_start()
                        .gap(u(8.))
                        .pl(u(side))
                        .pr(u(12.))
                        .pt(u(12.))
                        .pb(u(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .min_h(u(44.))
                                .flex()
                                .items_center()
                                .section_words()
                                .text_color(look.text)
                                .child(div().min_w_0().line_clamp(2).child(layer.title.clone())),
                        )
                        .child(div().flex_none().child(icon_button("close", "x", "Close").on_click(
                            move |_, window, cx| {
                                close_one(id, window, cx);
                            },
                        ))),
                )
                .child(
                    div()
                        .id("inside")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .restrict_scroll_to_axis()
                        .px(u(side))
                        .pt(u(6.))
                        .pb(u(side))
                        .child(view),
                )
        };
        let from_below = super::Space::of(window).narrow() && matches!(layer.kind, Kind::Menu(_) | Kind::Panel(..));
        let layer_in = match layer.kind {
            Kind::Menu(_) | Kind::Panel(..) if from_below => body
                .role(if matches!(layer.kind, Kind::Menu(_)) { Role::Menu } else { Role::Dialog })
                .absolute()
                .left_0()
                .right_0()
                .bottom(-size.height * TALLEST_SHEET * (1. - shown.min(1.)) * 0.5)
                .opacity(shown.clamp(0., 1.))
                .max_h(size.height * TALLEST_SHEET)
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
                .bg(look.float)
                .border_t_1()
                .border_color(look.line)
                .rounded_t(u(20.))
                .shadow(look.lifted())
                .pt(u(SHEET_ENDS.0))
                .pb(u(SHEET_ENDS.1))
                .child(layer.view.clone())
                .children(shield())
                .into_any_element(),
            Kind::Menu(at) | Kind::Panel(at, _) => {
                let gap = window.rem_size() * (4. / 16.);
                let (anchor, place, from) = match at {
                    At::Point(place) => (Anchor::TopLeft, place, None),
                    At::Under(it) => (Anchor::TopLeft, point(it.left(), it.bottom() + gap), Some(it)),
                    At::UnderRight(it) => (Anchor::TopRight, point(it.right(), it.bottom() + gap), Some(it)),
                    At::Above(it) => (Anchor::BottomLeft, point(it.left(), it.top() - gap), Some(it)),
                };
                let from = from.filter(|it| opens_from(*it));
                let most = size.height - px(2. * EDGE);
                let body = body
                    .role(if matches!(layer.kind, Kind::Menu(_)) { Role::Menu } else { Role::Dialog })
                    .max_h(most)
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .map(|body| match layer.kind {
                        Kind::Panel(_, width) => body.w(u(width)).max_w(size.width - px(2. * EDGE)),
                        _ => body.min_w(u(260.)).max_w(u(320.)),
                    })
                    .child(layer.view.clone())
                    .children(shield());
                let place = Place::Beside { anchor, at: place, margin: px(EDGE) };
                grown(place, 12., look.floating(), from, body.into_any_element())
            }
            Kind::Sheet => {
                let class = super::Space::of(window).class;
                let body = body
                    .role(Role::Dialog)
                    .bg(look.float)
                    .border_1()
                    .border_color(look.line)
                    .opacity(shown.clamp(0., 1.))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(u(-SLIDE * (1. - shown.min(1.))))
                    .rounded_l(u(16.))
                    .shadow(look.lifted());
                match class {
                    Class::S => body.w_full(),
                    class => body.w(u(sheet_wide(class))),
                }
                .child(titled(layer.view.clone(), 24.))
                .children(shield())
                .into_any_element()
            }
            Kind::Stage => body
                .role(Role::Dialog)
                .absolute()
                .inset_0()
                .opacity(shown.clamp(0., 1.))
                .child(layer.view.clone())
                .children(shield())
                .into_any_element(),
            Kind::Dialog(width) => {
                let body = body
                    .role(Role::Dialog)
                    .w(u(width))
                    .max_w(size.width - px(2. * 24.))
                    .max_h(size.height * 0.85)
                    .flex()
                    .flex_col()
                    .child(titled(layer.view.clone(), 24.))
                    .children(shield());
                grown(Place::Middle, 16., look.lifted(), None, body.into_any_element())
            }
            Kind::Top(width) if super::on_phone() => body
                .role(Role::Dialog)
                .absolute()
                .inset_0()
                .bg(look.page)
                .opacity(shown.clamp(0., 1.))
                .flex()
                .justify_center()
                .child(div().w_full().max_w(u(width)).h_full().child(layer.view.clone()))
                .children(shield())
                .into_any_element(),
            Kind::Top(width) => {
                let whole = super::Space::of(window).class == Class::S;
                let body = body
                    .role(Role::Dialog)
                    .map(|body| if whole { body.w(size.width) } else { body.w(u(width)).max_w(size.width) })
                    .max_h(size.height * TALLEST_TOP)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(layer.view.clone())
                    .children(shield());
                let gap = window.rem_size() / 16.;
                grown(Place::Top { gap }, if whole { 0. } else { 18. }, look.lifted(), None, body.into_any_element())
            }
        };
        let dims = !quick || from_below || matches!(layer.kind, Kind::Top(_));
        let dim = if layer.kind == Kind::Stage { 0.8 } else { 0.5 };
        let under = if !dims { under } else { under.bg(gpui::black().opacity(dim * shown.clamp(0., 1.))) };
        let whole = div().absolute().inset_0().child(under).child(layer_in);
        if top {
            let holds = div().absolute().inset_0().child(whole.track_focus(&layer.focus));
            div().absolute().inset_0().child(holds.focus_trap(("trap", id as usize), &layer.inside)).into_any_element()
        } else {
            whole.into_any_element()
        }
    }
}

impl Render for Layers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let last = self.list.len().saturating_sub(1);
        let going: Vec<_> = self.going.iter().map(|layer| self.one(layer, false, false, window, cx)).collect();
        let list = self.list.iter().enumerate().map(|(at, layer)| self.one(layer, true, at == last, window, cx));
        let list: Vec<_> = going.into_iter().chain(list.collect::<Vec<_>>()).collect();
        div().key_context("Layer").when(!list.is_empty(), |all| {
            all.absolute().inset_0().child(deferred(div().absolute().inset_0().children(list)).with_priority(ABOVE_ALL))
        })
    }
}
