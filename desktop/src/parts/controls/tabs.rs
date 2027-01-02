use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Axis, Bounds, Context, ElementId, Hsla, KeyDownEvent, Role, ScrollHandle, SharedString, Size, Window, canvas,
    div, fill, linear_color_stop as stop, linear_gradient, point,
};
use gpui_kit::TestSupportExt as _;

use super::super::button::icon_button;
use super::super::glide::Glide;
use super::super::motion::Spot;
use super::super::{TARGET, on_phone, ring_inside};
use super::{Did, along, kept};
use crate::look::{self, Words, u};
use crate::rules::library::grouped;

const FADE: f32 = 36.;

struct Tab<T> {
    value: T,
    name: SharedString,
    count: Option<i64>,
}

#[derive(IntoElement)]
pub struct PageTabs<T: Clone + PartialEq + 'static> {
    id: ElementId,
    name: SharedString,
    value: T,
    tabs: Vec<Tab<T>>,
    change: Option<Did<T>>,
}

pub fn page_tabs<T: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    value: T,
) -> PageTabs<T> {
    PageTabs { id: id.into(), name: name.into(), value, tabs: Vec::new(), change: None }
}

impl<T: Clone + PartialEq + 'static> PageTabs<T> {
    pub fn tab(self, value: T, name: impl Into<SharedString>) -> Self {
        self.tab_with(value, name, None)
    }

    pub fn tab_with(mut self, value: T, name: impl Into<SharedString>, count: impl Into<Option<i64>>) -> Self {
        self.tabs.push(Tab { value, name: name.into(), count: count.into() });
        self
    }

    pub fn on_change(self, change: impl Fn(T, &mut Window, &mut App) + 'static) -> Self {
        Self { change: Some(Rc::new(change)), ..self }
    }
}

struct Strip {
    scroll: ScrollHandle,
    glide: Glide,
    chosen: Option<usize>,
    ends: Rc<Cell<(bool, bool)>>,
}

impl Strip {
    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        let scroll = ScrollHandle::new();
        Self { glide: Glide::new(scroll.clone(), Axis::Horizontal), scroll, chosen: None, ends: Rc::default() }
    }
}

fn ends(scroll: &ScrollHandle) -> (bool, bool) {
    let (offset, most) = (f32::from(scroll.offset().x), f32::from(scroll.max_offset().x));
    (offset < -1., -offset < most - 1.)
}

pub fn faded_ends(scroll: &ScrollHandle, page: Hsla) -> impl IntoElement + use<> {
    let scroll = scroll.clone();
    canvas(
        |_, _, _| {},
        move |at, _, window, _| {
            let (before, after) = ends(&scroll);
            let wide = gpui::px(FADE).min(at.size.width);
            let high = Size { width: wide, height: at.size.height };
            let ground = |way| linear_gradient(way, stop(page, 0.), stop(page.opacity(0.), 1.));
            if before {
                window.paint_quad(fill(Bounds::new(at.origin, high), ground(90.)));
            }
            if after {
                let from = point(at.right() - wide, at.origin.y);
                window.paint_quad(fill(Bounds::new(from, high), ground(270.)));
            }
        },
    )
    .absolute()
    .inset_0()
}

impl<T: Clone + PartialEq + 'static> RenderOnce for PageTabs<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        let ring = ring_inside(&look);
        let strip = kept(self.id.clone(), window, cx, Strip::new);
        let at = self.tabs.iter().position(|tab| tab.value == self.value);
        let (scroll, glide, seen) = strip.update(cx, |strip, _| {
            if strip.chosen != at {
                strip.chosen = at;
                if let Some(at) = at {
                    strip.scroll.scroll_to_item(at);
                }
            }
            (strip.scroll.clone(), strip.glide.clone(), strip.ends.clone())
        });
        let view = window.current_view();
        let (before, after) = seen.get();
        let change = self.change;
        let values: Vec<T> = self.tabs.iter().map(|tab| tab.value.clone()).collect();
        let count = values.len();
        let spot = Spot::default();
        let tabs: Vec<_> = self
            .tabs
            .into_iter()
            .enumerate()
            .map(|(index, tab)| {
                let chosen = at == Some(index);
                let press = change.clone().filter(|_| !chosen);
                let value = tab.value.clone();
                let ink = if chosen { look.text } else { look.muted };
                let over = look.text;
                let spoken = match tab.count {
                    Some(count) => SharedString::from(format!("{}, {count}", tab.name)),
                    None => tab.name.clone(),
                };
                div()
                    .id(("tab", index))
                    .group("tab")
                    .role(Role::Tab)
                    .aria_label(spoken)
                    .aria_selected(chosen)
                    .aria_position_in_set(index + 1)
                    .aria_size_of_set(count)
                    .when(chosen, |it| it.aria_active_descendant())
                    .relative()
                    .h(u(TARGET))
                    .min_w(u(TARGET))
                    .px(u(12.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .gap(u(6.))
                    .whitespace_nowrap()
                    .strong_words()
                    .when(press.is_some(), |it| it.cursor_pointer())
                    .when_some(press, |it, press| it.on_click(move |_, window, cx| press(value.clone(), window, cx)))
                    .child(div().text_color(ink).group_hover("tab", move |it| it.text_color(over)).child(tab.name))
                    .children(tab.count.map(|count| div().small_words().text_color(look.muted).child(grouped(count))))
                    .when(chosen, |tab| {
                        let line = div().absolute().left(u(12.)).right(u(12.)).bottom_0().h(u(2.));
                        tab.child(line.child(spot.here()))
                    })
                    .test_support()
            })
            .collect();
        let arrow = |id: &'static str, sign: &'static str, name: &'static str, way: f32, there: bool| {
            let (glide, scroll) = (glide.clone(), scroll.clone());
            icon_button(id, sign, name).off((!there).then(SharedString::default)).on_click(move |_, window, cx| {
                let by = f32::from(scroll.bounds().size.width) * 0.8;
                glide.push(way * by, view, window, cx);
            })
        };
        let measured = scroll.clone();
        div()
            .w_full()
            .flex()
            .items_center()
            .child(
                div()
                    .id(self.id)
                    .role(Role::TabList)
                    .aria_label(self.name)
                    .tab_index(0)
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(u(TARGET))
                    .ml(u(-12.))
                    .rounded(u(8.))
                    .focus_visible(move |all| all.shadow(ring))
                    .when_some(change, |all, change| {
                        all.on_key_down(move |event: &KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers.modified() {
                                return;
                            }
                            let key = event.keystroke.key.as_str();
                            let to = if matches!(key, "up" | "down") { None } else { along(key, at, values.len()) };
                            let Some(to) = to else { return };
                            cx.stop_propagation();
                            if Some(to) != at {
                                change(values[to].clone(), window, cx);
                            }
                        })
                    })
                    .child(
                        div()
                            .id("strip")
                            .size_full()
                            .flex()
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&scroll)
                            .children(tabs)
                            .child(spot.mark(look.accent, 1.)),
                    )
                    .child(faded_ends(&scroll, look.page))
                    .child(glide.wheel())
                    .child(
                        canvas(
                            move |_, window, _| {
                                let now = ends(&measured);
                                if seen.replace(now) != now {
                                    window.on_next_frame(move |_, cx| cx.notify(view));
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_0(),
                    )
                    .test_support(),
            )
            .when((before || after) && !on_phone(), |all| {
                all.child(arrow("earlier-tabs", "chevron-left", "Earlier tabs", 1., before)).child(arrow(
                    "later-tabs",
                    "chevron-right",
                    "More tabs",
                    -1.,
                    after,
                ))
            })
    }
}
