use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, ElementId, MouseButton, Pixels, Role, SharedString, Window, canvas, div,
};
use gpui_kit::TestSupportExt as _;

use super::episode::{On, Press, tick_box};
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::parts::button::icon_button;
use crate::parts::layers::At;
use crate::parts::ring_inside;

pub const HEIGHT: f32 = 56.;

#[derive(IntoElement)]
pub struct TableRow {
    id: ElementId,
    title: SharedString,
    note: SharedString,
    cover: Option<Option<SharedString>>,
    cells: Vec<(f32, AnyElement)>,
    picked: Option<bool>,
    at: bool,
    more: bool,
    on: On,
}

pub fn table_row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    on: impl Fn(Press, &mut Window, &mut App) + 'static,
) -> TableRow {
    TableRow {
        id: id.into(),
        title: title.into(),
        note: SharedString::default(),
        cover: None,
        cells: Vec::new(),
        picked: None,
        at: false,
        more: true,
        on: Rc::new(on),
    }
}

impl TableRow {
    pub fn cover(self, cover: impl Into<Option<SharedString>>) -> Self {
        Self { cover: Some(cover.into()), ..self }
    }

    pub fn note(self, note: impl Into<SharedString>) -> Self {
        Self { note: note.into(), ..self }
    }

    pub fn cell(self, width: f32, words: impl Into<SharedString>) -> Self {
        self.cell_with(width, div().truncate().child(words.into()))
    }

    pub fn cell_with(mut self, width: f32, cell: impl IntoElement) -> Self {
        self.cells.push((width, cell.into_any_element()));
        self
    }

    pub fn picked(self, picked: Option<bool>) -> Self {
        Self { picked, ..self }
    }

    pub fn at(self, at: bool) -> Self {
        Self { at, ..self }
    }

    pub fn no_menu(self) -> Self {
        Self { more: false, ..self }
    }
}

impl RenderOnce for TableRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        let chosen = self.picked == Some(true);
        let ground = if chosen { look.float.blend(look.tint_strong) } else { look.float };
        let over = if chosen { ground } else { look.hover_row };
        let place = Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let measured = place.clone();
        let (press, menu, more) = (self.on.clone(), self.on.clone(), self.on);
        let has_menu = self.more && self.picked.is_none();
        let spoken = match self.note.is_empty() {
            true => self.title.clone(),
            false => format!("{}, {}", self.title, self.note).into(),
        };
        let cells = self.cells.into_iter().map(|(width, cell)| {
            div().flex_none().w(u(width)).min_w_0().small_words().text_color(look.muted).child(cell)
        });
        div()
            .id(self.id)
            .role(Role::Row)
            .aria_label(spoken)
            .when(self.at, |row| row.aria_active_descendant().shadow(ring_inside(&look)))
            .when_some(self.picked, |row, on| row.aria_selected(on))
            .relative()
            .w_full()
            .h(u(HEIGHT))
            .px(u(8.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(10.))
            .bg(ground)
            .hover(move |row| row.bg(over))
            .cursor_pointer()
            .on_click(move |event: &ClickEvent, window, cx| press(Press::Row(event.modifiers()), window, cx))
            .when(has_menu, |row| {
                row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    menu(Press::More(At::Point(event.position)), window, cx);
                })
            })
            .child(canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().inset_0())
            .children(self.picked.map(|on| tick_box(on, &look)))
            .children(
                self.cover.map(|cover| picture(cover).flex_none().w(u(32.)).h(u(48.)).rounded(u(6.)).bg(look.control)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().label_words().text_color(look.text).truncate().child(self.title.clone()))
                    .when(!self.note.is_empty(), |all| {
                        all.child(div().small_words().text_color(look.muted).truncate().child(self.note))
                    }),
            )
            .children(cells.collect::<Vec<_>>())
            .when(has_menu, |row| {
                let name = format!("More for {}", self.title);
                row.child(icon_button("more", "ellipsis", name).on_click(move |_, window, cx| {
                    more(Press::More(At::UnderRight(place.get())), window, cx);
                }))
            })
            .when(look.outline > 0., |row| row.border_1().border_color(look.line))
            .test_support()
    }
}
