use std::cell::Cell;
use std::cmp::Ordering;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, Bounds, ClickEvent, Context, Hsla, MouseButton, Pixels, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::Frame;
use super::bar::measured;
use crate::actions::opens_menu;
use crate::images::picture;
use crate::look::{self, Class, Look, Words, u};
use crate::nav;
use crate::parts::button::{button, icon_button};
use crate::parts::caption::moves_window;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::{icon, ring_inside, tip};
use crate::state::tabs::{Entry, Tab};

const COVER: f32 = 22.;
const NARROWEST: f32 = 132.;
const WIDEST: f32 = 220.;
const TIGHT: f32 = 190.;

#[derive(Clone)]
struct Dragged {
    id: u64,
    from: usize,
    title: SharedString,
}

struct Ghost(SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        div()
            .px(u(12.))
            .py(u(8.))
            .rounded(u(10.))
            .bg(look.control)
            .text_color(look.text)
            .label_words()
            .child(self.0.clone())
    }
}

fn tab_menu(id: u64, pinned: bool, alone: bool) -> Vec<Item> {
    let act = |words: &'static str, run: fn(&mut crate::state::tabs::Tabs, u64)| {
        Item::run(words, move |window, cx| {
            nav::tabs(window, cx, |tabs| run(tabs, id));
        })
    };
    let pin = if pinned {
        act("Unpin", |tabs, id| {
            tabs.pin(id, false);
        })
        .icon("pin-off")
    } else {
        act("Pin", |tabs, id| {
            tabs.pin(id, true);
        })
        .icon("pin")
    };
    let mut items = vec![
        pin,
        Item::run("Duplicate", move |window, cx| {
            nav::one_more(window, cx, |tabs| tabs.duplicate(id));
        })
        .icon("copy"),
        act("Move left", |tabs, id| {
            tabs.shift(id, -1);
        })
        .icon("arrow-left"),
        act("Move right", |tabs, id| {
            tabs.shift(id, 1);
        })
        .icon("arrow-right"),
        Item::line(),
        act("Close", |tabs, id| {
            tabs.close(id);
        })
        .icon("x")
        .keys("Ctrl W"),
    ];
    if !alone {
        items.push(act("Close others", |tabs, id| {
            tabs.close_others(id);
        }));
    }
    items
}

fn sign(entry: &Entry, ink: Hsla, look: &Look) -> AnyElement {
    if entry.cover.is_empty() {
        return icon(entry.place.icon()).flex_none().size(u(16.)).text_color(ink).into_any_element();
    }
    picture(SharedString::from(entry.cover.clone()))
        .at(0.5, 0.2)
        .flex_none()
        .size(u(COVER))
        .rounded(u(5.))
        .bg(look.control)
        .into_any_element()
}

impl Frame {
    fn tab(
        &self,
        at: usize,
        tab: &Tab,
        (open, alone, tight): (bool, bool, bool),
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let look = look::of(cx);
        let (id, pinned) = (tab.id, tab.pinned());
        let title = SharedString::from(tab.entry().title());
        let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (under, below) = (place.clone(), place.clone());
        let strong = open && look.plain;
        let (ink, words) = match open {
            _ if strong => (look.on_accent, look.on_accent),
            true => (look.accent_text, look.text),
            false => (look.muted, look.muted),
        };
        let (fill, over) = (if strong { look.accent } else { look.control }, look.hover_row);
        let dragged = Dragged { id, from: at, title: title.clone() };
        let edge = look.accent_text;
        let tucked = tight && !open;
        let group = SharedString::from(format!("tab-{id}"));
        div()
            .id(("tab", id as usize))
            .group(group.clone())
            .role(Role::Tab)
            .aria_label(title.clone())
            .aria_selected(open)
            .tab_index(0)
            .relative()
            .child(measured(&place))
            .h(u(36.))
            .flex()
            .items_center()
            .gap(u(8.))
            .rounded(u(10.))
            .cursor_pointer()
            .occlude()
            .map(|it| {
                if pinned {
                    it.flex_none().w(u(44.)).justify_center()
                } else {
                    let end = if tucked { 10. } else { 0. };
                    it.flex_1().min_w(u(NARROWEST)).max_w(u(WIDEST)).pl(u(10.)).pr(u(end))
                }
            })
            .when(open, |it| it.bg(fill))
            .when(!open, |it| it.hover(move |it| it.bg(over)))
            .focus_visible(|it| it.shadow(ring_inside(look)))
            .tooltip(tip(title.clone()))
            .on_click(cx.listener(move |_, _, window, cx| {
                nav::tabs(window, cx, |tabs| tabs.choose(id));
            }))
            .on_aux_click(cx.listener(move |_, event: &ClickEvent, window, cx| {
                if event.is_middle_click() {
                    nav::tabs(window, cx, |tabs| tabs.close(id));
                }
            }))
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                layers::menu("", tab_menu(id, pinned, alone), At::Under(under.get()), window, cx);
            })
            .on_key_down(move |event, window, cx| {
                if opens_menu(&event.keystroke) {
                    cx.stop_propagation();
                    layers::menu("", tab_menu(id, pinned, alone), At::Under(below.get()), window, cx);
                }
            })
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| Ghost(dragged.title.clone())))
            .drag_over::<Dragged>(move |it, dragged, _, _| match dragged.from.cmp(&at) {
                Ordering::Less => it.border_r_2().border_color(edge),
                Ordering::Equal => it,
                Ordering::Greater => it.border_l_2().border_color(edge),
            })
            .on_drop(cx.listener(move |_, dragged: &Dragged, window, cx| {
                nav::tabs(window, cx, |tabs| tabs.move_to(dragged.id, at));
            }))
            .child(sign(tab.entry(), ink, look))
            .when(!pinned, |it| {
                it.child(div().flex_1().min_w_0().truncate().label_words().text_color(words).child(title.clone()))
                    .child(
                        div()
                            .id(("close-tab", id as usize))
                            .role(Role::Button)
                            .aria_label(SharedString::from(format!("Close {title}")))
                            .w(u(36.))
                            .h_full()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded(u(10.))
                            .when(tucked, |it| {
                                it.absolute()
                                    .top_0()
                                    .right_0()
                                    .bg(over)
                                    .opacity(0.)
                                    .group_hover(group, |it| it.opacity(1.))
                            })
                            .hover(move |it| it.bg(fill))
                            .on_click(cx.listener(move |_, _, window, cx| {
                                if tucked && window.last_input_was_touch() {
                                    return;
                                }
                                cx.stop_propagation();
                                nav::tabs(window, cx, |tabs| tabs.close(id));
                            }))
                            .child(icon("x").size(u(16.)).text_color(if strong { look.on_accent } else { look.muted }))
                            .test_support(),
                    )
            })
            .test_support()
            .into_any_element()
    }

    pub fn tab_row(&self, class: Class, close: bool, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let yoru = nav::yoru(cx);
        let (list, open) = {
            let tabs = yoru.read(cx).tabs(self.id);
            (tabs.list().to_vec(), tabs.open().id)
        };
        let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let under = place.clone();
        let every = move |list: Vec<Tab>| {
            let pinned = list.iter().any(|tab| tab.id == open && tab.pinned());
            let items: Vec<Item> = list
                .into_iter()
                .map(|tab| {
                    let id = tab.id;
                    Item::run(tab.entry().title(), move |window, cx| {
                        nav::tabs(window, cx, |tabs| tabs.choose(id));
                    })
                    .icon(tab.entry().place.icon())
                    .ticked(id == open)
                })
                .collect();
            let several = items.len() > 1;
            let mut items = items;
            items.push(Item::line());
            items.extend(tab_menu(open, pinned, true).into_iter().take(2));
            items.push(
                Item::run("Close this tab", move |window, cx| {
                    nav::tabs(window, cx, |tabs| tabs.close(open));
                })
                .icon("x")
                .keys("Ctrl W"),
            );
            if several {
                items.push(Item::run("Close other tabs", move |window, cx| {
                    nav::tabs(window, cx, |tabs| tabs.close_others(open));
                }));
            }
            items
        };
        let all = list.clone();
        if matches!(class, Class::S | Class::M) {
            let count = list.len();
            let words = if close { count.to_string() } else { format!("{count} tabs") };
            return div()
                .relative()
                .occlude()
                .child(measured(&place))
                .child(button("tabs", words).name(format!("{count} tabs")).plain().after("chevron-down").on_click(
                    move |_, window, cx| {
                        layers::menu("Tabs", every(all.clone()), At::Under(under.get()), window, cx);
                    },
                ))
                .into_any_element();
        }
        let alone = list.len() < 2;
        let room = f32::from(self.tab_scroll.bounds().size.width) / (f32::from(window.rem_size()) / 16.);
        let tight = room > 0. && room / (list.len() as f32) < TIGHT;
        let tabs: Vec<_> =
            list.iter().enumerate().map(|(at, tab)| self.tab(at, tab, (tab.id == open, alone, tight), cx)).collect();
        if self.tab_seen.replace((open, list.len())) != (open, list.len())
            && let Some(at) = list.iter().position(|tab| tab.id == open)
        {
            self.tab_scroll.scroll_to_item(at);
        }
        moves_window(div())
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(u(4.))
            .child(
                div()
                    .id("tab-row")
                    .role(Role::TabList)
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(u(4.))
                    .overflow_x_scroll()
                    .track_scroll(&self.tab_scroll)
                    .children(tabs),
            )
            .when(self.tab_scroll.max_offset().x > gpui::px(0.), |row| {
                row.child(div().relative().flex_none().occlude().child(measured(&place)).child(
                    icon_button("all-tabs", "chevron-down", "All tabs").on_click(move |_, window, cx| {
                        layers::menu("Tabs", every(all.clone()), At::UnderRight(under.get()), window, cx);
                    }),
                ))
            })
            .into_any_element()
    }
}
