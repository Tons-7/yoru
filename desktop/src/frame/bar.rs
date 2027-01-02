use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Bounds, Context, Div, MouseButton, Pixels, Role, SharedString, Window, canvas, div, px};
use gpui_kit::TestSupportExt as _;

use super::Frame;
use super::glow::glow;
use crate::look::{self, Class, Look, Words, u};
use crate::nav::{self, Top};
use crate::pages;
use crate::parts::button::icon_button;
use crate::parts::caption::{lights_room, moves_window, window_buttons};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::{BAR, RAIL, Space, icon, on_phone, rail, ring};
use crate::rules::keys::as_written_here;
use crate::state::places::Place;

const CENTRED: f32 = 1240.;
const LOGO: f32 = 24.;
const FIELD_FROM: f32 = 900.;
const SLIM: f32 = 380.;
const CLOSE: f32 = 620.;
const CLOSEST: f32 = 530.;

pub type Spot = Rc<Cell<Bounds<Pixels>>>;

pub fn measured(place: &Spot) -> impl IntoElement + use<> {
    let place = place.clone();
    canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().inset_0()
}

fn logo(class: Class, look: &Look, window: &Window) -> Div {
    let name = div().title_words().text_size(u(LOGO)).line_height(u(LOGO)).text_color(look.text);
    let dot = div().mb(u(3.)).size(u(6.)).rounded_full().bg(look.accent);
    div()
        .h(u(BAR))
        .flex()
        .flex_none()
        .items_center()
        .map(|all| match lights_room(window) {
            room if room > px(0.) => all.pl(room).pr(u(12.)),
            _ if rail() > 0. => all.w(u(RAIL)).justify_center(),
            _ if on_phone() && Space::of(window).page < SLIM => all.pl(u(12.)).pr(u(4.)),
            _ => all.pl(u(class.side())).pr(u(12.)),
        })
        .child(div().flex().items_end().gap(u(3.)).child(name.child("Yoru")).child(dot))
}

fn steps(ahead: bool, window: &Window, cx: &App) -> Vec<Item> {
    let yoru = nav::yoru(cx);
    let yoru = yoru.read(cx);
    let tab = yoru.tabs(yoru.window_of(window)).open();
    let list: Vec<_> = if ahead { tab.ahead().collect() } else { tab.behind().collect() };
    list.into_iter()
        .take(crate::state::tabs::MENU_STEPS)
        .map(|(by, entry)| {
            Item::run(entry.title(), move |window, cx| nav::step(by, window, cx)).icon(entry.place.icon())
        })
        .collect()
}

impl Frame {
    fn step_button(&self, ahead: bool, there: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (id, sign, name) =
            if ahead { ("forward", "chevron-right", "Forward") } else { ("back", "chevron-left", "Back") };
        let place = Spot::default();
        let at = place.clone();
        let _ = cx;
        div()
            .relative()
            .child(measured(&place))
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                let items = steps(ahead, window, cx);
                layers::menu("", items, At::Under(at.get()), window, cx);
            })
            .child(icon_button(id, sign, name).off((!there).then(SharedString::default)).on_click(
                move |_, window, cx| {
                    if ahead {
                        nav::forward(window, cx);
                    } else {
                        nav::back(window, cx);
                    }
                },
            ))
    }

    fn search_field(&self, class: Class, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let wide = match class {
            Class::S => 0.,
            Class::M => 260.,
            Class::L => 420.,
            Class::XL => 520.,
        };
        let (fill, over, line) = (look.card.opacity(0.85), look.control, look.line);
        div()
            .id("search")
            .role(Role::Button)
            .aria_label("Search shows, episodes, settings")
            .tab_index(0)
            .occlude()
            .w(u(wide))
            .min_w(u(200.))
            .h(u(44.))
            .flex()
            .flex_shrink(1.)
            .items_center()
            .rounded(u(12.))
            .cursor_pointer()
            .focus_visible(|field| field.shadow(ring(look)))
            .on_click(|_, window, cx| pages::search::open(window, cx))
            .child(
                div()
                    .w_full()
                    .h(u(36.))
                    .px(u(12.))
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .rounded(u(10.))
                    .bg(fill)
                    .border_1()
                    .border_color(line)
                    .hover(move |field| field.bg(over))
                    .child(icon("search").size(u(16.)).text_color(look.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .body_words()
                            .text_color(look.muted)
                            .child(if class == Class::M { "Search" } else { "Search shows, episodes, settings" }),
                    )
                    .when(!on_phone(), |field| {
                        let keys = as_written_here("Ctrl K");
                        field.child(div().flex_none().tiny_words().text_color(look.quiet).child(keys))
                    }),
            )
            .test_support()
    }

    fn person(&self, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let place = Spot::default();
        let at = place.clone();
        let over = look.control_hover;
        div().relative().child(measured(&place)).child(
            div()
                .id("person")
                .role(Role::Button)
                .aria_label(self.face.read(cx).spoken(cx))
                .tab_index(0)
                .occlude()
                .size(u(44.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .focus_visible(|it| it.shadow(ring(look)))
                .hover(move |it| it.bg(over))
                .on_click(move |_, window, cx| {
                    pages::people::menu(At::UnderRight(at.get()), window, cx);
                })
                .child(self.face.clone())
                .test_support(),
        )
    }

    fn window_buttons(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx);
        window_buttons(look.body, look.control, |window, _| crate::turn_full_screen(window), window, cx)
    }

    pub fn setup_bar(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx);
        div()
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .h(u(BAR))
            .flex()
            .items_center()
            .child(logo(Space::of(window).class, look, window))
            .child(moves_window(div().h_full().flex_1()))
            .child(self.window_buttons(window, cx))
    }

    pub fn bar(&self, top: Top, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let room = Space::of(window);
        let class = room.class;
        let yoru = nav::yoru(cx);
        let (count, back, ahead) = {
            let tabs = yoru.read(cx).tabs(self.id);
            let open = tabs.open();
            (tabs.list().len(), open.behind().next().is_some(), open.ahead().next().is_some())
        };
        let clear = top.stage && !top.scrolled && !look.plain;
        let small = class == Class::S || count > 1 || room.page < FIELD_FROM;
        let search = if small {
            icon_button("search", "search", "Search")
                .on_click(|_, window, cx| pages::search::open(window, cx))
                .into_any_element()
        } else {
            self.search_field(class, cx).into_any_element()
        };
        let tight = on_phone() && room.narrow();
        let slim = tight && room.page < SLIM;
        let close = !on_phone() && room.page < CLOSE;
        let steps = !tight && (on_phone() || room.page >= CLOSEST);
        let space = || moves_window(div().h_full().min_w(u(if slim || close { 0. } else { 40. })));
        div()
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .h(u(BAR))
            .track_focus(&self.bar_focus)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .flex()
            .items_center()
            .when(!clear, |bar| {
                bar.child(div().absolute().inset_0().left(u(rail())).bg(look.page).child(glow(&look, 1.)))
            })
            .child(
                logo(class, &look, window)
                    .id("yoru-home")
                    .role(Role::Link)
                    .aria_label("Yoru, home")
                    .cursor_pointer()
                    .occlude()
                    .on_click(|_, window, cx| {
                        nav::open(Place::Home, window, cx);
                    }),
            )
            .when(steps, |bar| {
                bar.child(
                    div()
                        .relative()
                        .flex()
                        .flex_none()
                        .pl(u(4.))
                        .occlude()
                        .child(self.step_button(false, back, cx))
                        .when(!room.narrow(), |steps| steps.child(self.step_button(true, ahead, cx))),
                )
            })
            .map(|bar| {
                if tight || small && count <= 1 {
                    bar.child(space().flex_1()).child(div().relative().child(search))
                } else if count > 1 {
                    bar.child(div().relative().flex_none().occlude().child(search))
                        .child(self.tab_row(class, close, window, cx))
                        .child(space().when(matches!(class, Class::S | Class::M), |space| space.flex_1()))
                } else if room.page >= CENTRED {
                    let middle = div().absolute().inset_0().flex().items_center().justify_center();
                    bar.child(space().flex_1()).child(middle.child(search))
                } else {
                    let search = div().relative().min_w(u(200.)).flex().flex_shrink(1.).child(search);
                    bar.child(space().flex_1()).child(search).child(space().flex_1())
                }
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(if slim { 0. } else { 4. }))
                    .pr(u(if slim { 4. } else { 8. }))
                    .child(self.attention.clone())
                    .child(self.moving.clone())
                    .child(self.bell.clone())
                    .child(self.person(cx)),
            )
            .child(div().relative().child(self.window_buttons(window, cx)))
    }
}
