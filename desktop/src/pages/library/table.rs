use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, DragMoveEvent, Empty, MouseButton, Role, SharedString, Window, div, relative,
};
use gpui_kit::TestSupportExt as _;

use super::columns::{Col, GAP};
use super::moves::Stop;
use super::{COLUMNS, Library, sift};
use crate::actions::{self, Action, Focus, Show, Thing, about, list_panel};
use crate::look::{self, Class, Look, Words, u};
use crate::parts::button::{Button, button};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::rows::{Press, table_row};
use crate::parts::{TARGET, icon, ring_inside, tip};
use crate::rules::library::{Progress, SEASONS, format_name, progress, score_text, season_of, status_label};
use crate::rules::schedule::Clock;
use crate::server::library::{Shelf, Shelved};
use crate::state::store::Look as Seen;

pub const HEADER: f32 = 40.;
const COVER: f32 = 32.;
const TICK: f32 = 24.;
const PLUS: f32 = 52.;
const WIDE_FROM: f32 = 1500.;
const NONE: &str = "·";

#[derive(Clone)]
pub struct Moving(pub Col);

#[derive(Clone)]
pub struct Sizing(pub Col);

struct Carried(Col);

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        div()
            .h(u(HEADER))
            .px(u(14.))
            .flex()
            .items_center()
            .rounded(u(10.))
            .bg(look.float)
            .border_1()
            .border_color(look.accent_text)
            .shadow(look.floating())
            .text_face()
            .label_words()
            .text_color(look.text)
            .child(self.0.name())
    }
}

fn season_words(season: Option<&str>) -> &'static str {
    SEASONS.iter().find(|(value, _)| Some(*value) == season).map_or(NONE, |(_, words)| words)
}

fn plus_one(show: &Shelved, told: &Progress, cx: &Context<Library>) -> Option<Button> {
    let (page, thing) = (cx.weak_entity(), Thing::Show(Show::from(show)));
    told.plus_one_hint().map(|hint| {
        let off = told.next.is_none().then(|| SharedString::from(hint.clone()));
        button("plus-one", "+1").plain().name(format!("{hint}, {}", show.title)).tip(hint).off(off).on_click(
            move |_, window, cx| {
                cx.stop_propagation();
                page.update(cx, |page, cx| page.hold_order(cx)).ok();
                actions::run(Action::Watched, &thing, window, cx);
            },
        )
    })
}

fn short_note(season: &str, count: &str, score: i64) -> String {
    let score = if score > 0 { format!("★ {}", score_text(score)) } else { String::new() };
    [season, count, &score].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn or_none(words: String) -> String {
    if words.is_empty() { NONE.into() } else { words }
}

impl Library {
    pub(super) fn shown_columns(&self) -> Vec<(Col, f32)> {
        let Some((space, _)) = self.space else { return Vec::new() };
        let ends = if self.picked.on { TICK + GAP } else { TARGET + GAP };
        let room = space.content - 16. - COVER - GAP - ends;
        self.own_columns().fit(room, matches!(space.class, Class::S | Class::M))
    }

    pub(super) fn own_columns(&self) -> super::Columns {
        let wide = self.space.is_some_and(|(space, _)| space.content >= WIDE_FROM);
        if self.usual_columns && wide && self.sizing.is_none() { super::Columns::wide() } else { self.columns.clone() }
    }

    pub(super) fn sort_by(&mut self, col: Col, window: &mut Window, cx: &mut Context<Self>) {
        let (key, back) = sift::read_sort(&self.place.shelf.sort);
        let back = key == col.sort() && !back;
        self.sort_to(col, back, window, cx);
    }

    pub(super) fn sort_to(&mut self, col: Col, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sort = sift::write_sort(col.sort(), back);
        self.turn(Shelf { sort, ..self.place.shelf.clone() }, window, cx);
    }

    pub(super) fn keep_columns(&mut self, change: impl FnOnce(&mut super::Columns), cx: &mut Context<Self>) {
        let mut columns = self.own_columns();
        change(&mut columns);
        self.keep_own(COLUMNS, &columns.write(), cx);
    }

    fn sized(&mut self, event: &DragMoveEvent<Sizing>, window: &Window, cx: &mut Context<Self>) {
        let col = event.drag(cx).0;
        let x = f32::from(event.event.position.x) / (f32::from(window.rem_size()) / 16.);
        let (_, from, width) = match self.sizing {
            Some(own) if own.0 == col => own,
            _ => {
                self.columns = self.own_columns();
                (col, x, self.columns.width(col))
            }
        };
        self.sizing = Some((col, from, width));
        self.columns.size(col, width + from - x);
        cx.notify();
    }

    pub(super) fn end_sizing(&mut self, cx: &mut Context<Self>) {
        if self.sizing.is_some() && !cx.has_active_drag() {
            self.sizing = None;
            let text = self.columns.write();
            let page = cx.weak_entity();
            cx.defer(move |cx| {
                page.update(cx, |page, cx| page.keep_own(COLUMNS, &text, cx)).ok();
            });
        }
    }

    pub(super) fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let columns = self.shown_columns();
        let picking = self.picked.on;
        let title = self.head_cell(Col::Title, None, &look, cx);
        let cells: Vec<_> =
            columns.into_iter().map(|(col, width)| self.head_cell(col, Some(width), &look, cx)).collect();
        div()
            .id("columns")
            .role(Role::Row)
            .aria_label("Columns")
            .h(u(HEADER))
            .w(u(self.room()))
            .flex_none()
            .px(u(8.))
            .flex()
            .items_center()
            .gap(u(GAP))
            .on_drag_move::<Sizing>(cx.listener(|page, event, window, cx| page.sized(event, window, cx)))
            .when(picking, |row| row.child(div().flex_none().w(u(TICK))))
            .child(title)
            .children(cells)
            .when(!picking, |row| row.child(div().flex_none().w(u(TARGET))))
            .test_support()
    }

    fn head_cell(&self, col: Col, width: Option<f32>, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let (key, back) = sift::read_sort(&self.place.shelf.sort);
        let sorted = key == col.sort();
        let up = col.upward(back);
        let spoken = match (sorted, up) {
            (true, true) => format!("{}, sorted upward", col.name()),
            (true, false) => format!("{}, sorted downward", col.name()),
            _ => format!("Sort by {}", col.name()),
        };
        let ink = if sorted { look.text } else { look.muted };
        let (over, line) = (look.control, look.accent);
        let (page, columns) = (cx.weak_entity(), self.own_columns());
        let grip = width.is_some().then(|| {
            div()
                .id("width")
                .absolute()
                .left(u(-GAP / 2. - 5.))
                .top_0()
                .h_full()
                .w(u(10.))
                .flex()
                .justify_center()
                .items_center()
                .cursor_col_resize()
                .on_drag(Sizing(col), |_, _, _, cx| cx.new(|_| Empty))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(div().w(u(1.)).h(u(18.)).bg(look.line))
                .test_support()
        });
        div()
            .id(("column", col as usize))
            .role(Role::ColumnHeader)
            .aria_label(SharedString::from(spoken))
            .relative()
            .h(u(HEADER))
            .map(|cell| match width {
                Some(width) => cell.flex_none().w(u(width)),
                None => cell.flex_1().min_w_0(),
            })
            .child(
                div()
                    .id("sort")
                    .h_full()
                    .ml(u(-6.))
                    .px(u(6.))
                    .flex()
                    .items_center()
                    .gap(u(4.))
                    .rounded(u(8.))
                    .cursor_pointer()
                    .hover(move |cell| cell.bg(over))
                    .label_words()
                    .text_color(ink)
                    .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| page.sort_by(col, window, cx)))
                    .when(width.is_some(), |cell| {
                        cell.on_drag(Moving(col), |moving, _, _, cx| cx.new(|_| Carried(moving.0)))
                    })
                    .child(div().min_w_0().truncate().child(col.name()))
                    .when(sorted, |cell| {
                        cell.child(icon(if up { "arrow-up" } else { "arrow-down" }).size(u(14.)).text_color(ink))
                    }),
            )
            .children(grip)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |page, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let items = page.column_items(col, cx);
                    layers::menu(col.name(), items, At::Point(event.position), window, cx);
                }),
            )
            .drag_over::<Moving>(move |cell, moving, _, _| match moving.0 {
                own if own == col => cell,
                own if columns.lands_after(own, col) => cell.border_r_2().border_color(line),
                _ => cell.border_l_2().border_color(line),
            })
            .on_drop(move |moving: &Moving, _, cx| {
                page.update(cx, |page, cx| page.keep_columns(|own| own.put(moving.0, col), cx)).ok();
            })
            .test_support()
            .into_any_element()
    }

    pub(super) fn column_items(&self, col: Col, cx: &mut Context<Self>) -> Vec<Item> {
        let (key, back) = sift::read_sort(&self.place.shelf.sort);
        let sorted = (key == col.sort()).then(|| col.upward(back));
        let sort = |words: &'static str, sign: &'static str, up: bool| {
            let page = cx.weak_entity();
            Item::run(words, move |window, cx| {
                let back = col.upward(false) != up;
                page.update(cx, |page, cx| page.sort_to(col, back, window, cx)).ok();
            })
            .icon(sign)
            .ticked(sorted == Some(up))
        };
        let mut items = vec![sort("Sort up", "arrow-up", true), sort("Sort down", "arrow-down", false)];
        if col != Col::Title {
            items.push(Item::line());
            items.extend(self.place_items(col, cx));
        }
        items.push(Item::line());
        items.push(Item::more("Columns", self.columns_items(cx)).icon("table"));
        items
    }

    fn place_items(&self, col: Col, cx: &mut Context<Self>) -> Vec<Item> {
        type Edit = fn(&mut super::Columns, Col);
        let edit = |words: &'static str, sign: &'static str, change: Edit| {
            let page = cx.weak_entity();
            Item::run(words, move |_, cx| {
                page.update(cx, |page, cx| page.keep_columns(|own| change(own, col), cx)).ok();
            })
            .icon(sign)
        };
        vec![
            edit("Move left", "chevron-left", |own, col| own.shift(col, -1)),
            edit("Move right", "chevron-right", |own, col| own.shift(col, 1)),
            edit("Wider", "plus", |own, col| own.grow(col, 1.)),
            edit("Narrower", "minus", |own, col| own.grow(col, -1.)),
            edit("Hide column", "eye-off", |own, col| own.turn(col)),
        ]
    }

    pub(super) fn columns_items(&self, cx: &mut Context<Self>) -> Vec<Item> {
        let shown = self.shown_columns();
        let own = self.own_columns();
        let mut items: Vec<Item> = Col::others()
            .map(|col| {
                let page = cx.weak_entity();
                let on = own.has(col);
                let fits = !on || shown.iter().any(|(own, _)| *own == col);
                Item::run(col.name(), move |_, cx| {
                    page.update(cx, |page, cx| page.keep_columns(|own| own.turn(col), cx)).ok();
                })
                .ticked(on)
                .note(if fits { "" } else { "Needs a wider window" })
            })
            .collect();
        let page = cx.weak_entity();
        items.push(Item::line());
        items.push(
            Item::run("As they were at first", move |_, cx| {
                page.update(cx, |page, cx| page.keep_own(COLUMNS, "", cx)).ok();
            })
            .icon("rotate-ccw"),
        );
        items
    }

    pub(super) fn all_columns_items(&self, cx: &mut Context<Self>) -> Vec<Item> {
        let mut items = self.columns_items(cx);
        items.push(Item::line());
        let own: Vec<Col> =
            std::iter::once(Col::Title).chain(self.own_columns().0.iter().map(|(col, _)| *col)).collect();
        for col in own {
            let mut each = self.column_items(col, cx);
            each.truncate(each.len() - 2);
            items.push(Item::more(format!("{} column", col.name()), each));
        }
        items
    }

    fn cell(&self, col: Col, show: &Shelved, told: &Progress, clock: &Clock, cx: &Context<Self>) -> AnyElement {
        let id = show.id;
        let extra = self.told.extras.as_ref().and_then(|extras| extras.get(&id));
        let waits = self.extras.as_ref().is_some_and(|extras| matches!(extras.look(cx), Seen::Loading));
        let late = |words: String| if waits { "…".to_string() } else { or_none(words) };
        let words = match col {
            Col::Title => String::new(),
            Col::Progress => return self.progress_cell(show, told, cx),
            Col::Score => {
                let words = if show.score > 0 { score_text(show.score) } else { NONE.into() };
                return panel_cell("score", format!("Your score of {}", show.title), words, show, Focus::Score, cx);
            }
            Col::Status => {
                let words = show.status.map_or("Not in a list", |status| status_label(Some(status)));
                let name = format!("Status of {}", show.title);
                return panel_cell("status", name, words.into(), show, Focus::Status, cx);
            }
            Col::Watched => told.last_watched(show, clock),
            Col::Format => or_none(show.format.as_deref().map(|own| format_name(Some(own))).unwrap_or_default()),
            Col::Season => late(match extra {
                Some(extra) if extra.season.is_some() => season_words(extra.season.as_deref()).to_string(),
                _ => String::new(),
            }),
            Col::Year => {
                or_none(show.season_year.filter(|year| *year > 0).map(|year| year.to_string()).unwrap_or_default())
            }
            Col::Added => late(
                extra.filter(|own| own.added > 0).and_then(|own| clock.last_watched(own.added)).unwrap_or_default(),
            ),
            Col::Genres => late(extra.map(|own| own.genres.join(", ")).unwrap_or_default()),
            Col::Pc => late(
                extra
                    .filter(|own| own.on_pc > 0)
                    .map(|own| crate::rules::library::count_of(own.on_pc, "ep"))
                    .unwrap_or_default(),
            ),
        };
        let words = SharedString::from(words);
        let cell = div().id(col.key()).truncate().child(words.clone());
        if col == Col::Genres { cell.tooltip(tip(words)).into_any_element() } else { cell.into_any_element() }
    }

    fn progress_cell(&self, show: &Shelved, told: &Progress, cx: &Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let ink = if told.done { look.good_mark } else { look.accent };
        let share = (told.percent / 100.).clamp(0., 1.) as f32;
        let plus = plus_one(show, told, cx);
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(u(10.))
            .child(
                div()
                    .flex_1()
                    .min_w(u(32.))
                    .h(u(4.))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(look.control)
                    .child(div().h_full().w(relative(share)).bg(ink)),
            )
            .child(div().flex_none().w(u(72.)).text_color(look.text).child(told.count(show)))
            .child(div().flex_none().w(u(52.)).flex().justify_center().children(plus))
            .into_any_element()
    }

    pub(super) fn row(&self, at: usize, clock: &Clock, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = *self.ids.get(at)?;
        let show = self.show(id)?;
        let told = progress(show, clock);
        let name = season_of(&show.title, show.format.as_deref());
        let thing = Thing::Show(Show::from(show).spot("library"));
        let menu = thing.clone();
        let picked = self.picked.on.then(|| self.picked.has(&id));
        let page = cx.weak_entity();
        let columns = self.shown_columns();
        let season = name.season.unwrap_or_default();
        let note = match columns.is_empty() {
            true => short_note(&season, &told.count(show), show.score),
            false => season.to_string(),
        };
        let mut row = table_row(("show", id as u64), name.name, move |press, window, cx| match press {
            Press::Row(held) => {
                page.update(cx, |page, cx| page.press(id, held, window, cx)).ok();
            }
            Press::More(at) => {
                let mut items = actions::menu_for(&menu, window, cx);
                items.extend(page.update(cx, |page, cx| page.select_item(id, cx)).ok());
                layers::menu(menu.title(), items, at, window, cx);
            }
            _ => {}
        })
        .note(note)
        .cover(show.cover.clone().map(SharedString::from))
        .picked(picked);
        let here = self.at == Some(Stop::Show(id)) && self.by_keys;
        let ring = here.then(|| div().absolute().inset_0().rounded(u(10.)).shadow(ring_inside(look::of(cx))));
        if let Some(plus) = plus_one(show, &told, cx).filter(|_| columns.is_empty()) {
            row = row.cell_with(PLUS, plus.into_any_element());
        }
        for (col, width) in columns {
            row = row.cell_with(width, self.cell(col, show, &told, clock, cx));
        }
        let aside = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
            if event.is_middle_click() {
                let place = crate::state::places::Place::Show(id);
                crate::nav::open_as(place, crate::nav::how(event, cx), window, cx);
            }
        };
        let whole = div()
            .id(("line", id as u64))
            .relative()
            .w(u(self.room()))
            .on_aux_click(aside)
            .when(here, |line| {
                let name = SharedString::from(show.title.clone());
                line.role(Role::Row).aria_label(name).aria_active_descendant()
            })
            .child(if self.picked.on { row.into_any_element() } else { about(thing, row).into_any_element() })
            .children(ring);
        Some(whole.into_any_element())
    }
}

fn panel_cell(id: &'static str, name: String, words: String, show: &Shelved, focus: Focus, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let over = look.control;
    let show = Show::from(show);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(SharedString::from(format!("{name}, {words}")))
        .h(u(TARGET))
        .ml(u(-8.))
        .px(u(8.))
        .flex()
        .items_center()
        .rounded(u(8.))
        .cursor_pointer()
        .hover(move |cell| cell.bg(over))
        .text_color(if words == NONE { look.muted } else { look.text })
        .on_click(move |event: &ClickEvent, window, cx| {
            cx.stop_propagation();
            list_panel(&show, At::Point(event.position()), focus, window, cx);
        })
        .child(div().truncate().child(SharedString::from(words)))
        .test_support()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_known_is_one_dot() {
        assert_eq!((season_words(Some("FALL")), season_words(None)), ("Fall", NONE));
        assert_eq!((or_none(String::new()), or_none("TV".into())), (NONE.into(), "TV".into()));
    }
}
