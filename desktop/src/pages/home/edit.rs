use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Bounds, ClickEvent, Context, FocusHandle, Focusable, Pixels, SharedString, Window, div};

use super::kept;
use super::order::{MoveTo, Rung, lets_go, stay, told};
use crate::look::{self, Words, u};
use crate::parts::button::{button, icon_button};
use crate::parts::controls::{skeleton, switch};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::rules::home::{Layout, Row};
use crate::state::fetching::PrefsOf;
use crate::state::store::{Look, Watch, watch};

const ABOUT: &str = "Turn rows on or off, and move them.";
const FOOT: &str = "Off hides a row on every device. Order and folds count in all your Yoru apps, not in browsers.";

pub struct EditSheet {
    prefs: Watch<PrefsOf>,
    grips: [FocusHandle; 8],
    focus: FocusHandle,
}

impl Focusable for EditSheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditSheet {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let grips = std::array::from_fn(|_| cx.focus_handle());
        Self { prefs: watch(PrefsOf(0), cx), grips, focus: cx.focus_handle() }
    }

    fn row(&self, row: Row, rung: Rung, layout: &Layout, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let (shown, folded) = (layout.shown(row), layout.folded(row));
        let grip = Row::ALL.iter().position(|known| *known == row).unwrap_or(0);
        let note = match layout.note(row) {
            Some(_) if !shown => "Off on every device",
            Some(_) => "Folded to its heading",
            None => "",
        };
        let title = rung.title.clone();
        let menu = {
            let (rung, title) = (rung.clone(), title.clone());
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                let mut items = rung.moves();
                items.push(Item::line());
                let words = if folded { "Unfold" } else { "Fold to its heading" };
                let fold = Item::run(words, move |_, cx| {
                    kept::change(|layout| layout.fold(row, !folded), cx);
                });
                items.push(fold.icon(if folded { "chevron-down" } else { "chevron-up" }));
                let place = Bounds::<Pixels> { origin: event.position(), ..Bounds::default() };
                layers::menu(title.clone(), items, At::UnderRight(place), window, cx);
            }
        };
        rung.row(SharedString::from(format!("edit-{}", row.id())), cx)
            .child(rung.grip(&self.grips[grip], cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .label_words()
                            .text_color(if shown { look.text } else { look.muted })
                            .truncate()
                            .child(title.clone()),
                    )
                    .when(!note.is_empty(), |it| it.child(div().small_words().text_color(look.muted).child(note))),
            )
            .child(icon_button("more", "ellipsis", format!("Move {title}")).on_click(menu))
            .child(switch("shown", format!("Show {title}"), shown).on_change(move |on, _, cx| {
                kept::change(|layout| layout.show(row, on), cx);
            }))
    }
}

impl Render for EditSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let told_now = self.prefs.look(cx);
        let body: Vec<gpui::AnyElement> = match (told_now.data(), &told_now) {
            (Some(prefs), _) => {
                let layout = kept::layout(Some(prefs), cx);
                let order: Rc<Vec<Row>> = Rc::new(layout.order.clone());
                let own = order.clone();
                let move_to: MoveTo = Rc::new(move |from, to, _, cx| {
                    if let Some(row) = own.get(from).copied() {
                        kept::change(|layout| _ = layout.move_to(row, to), cx);
                    }
                });
                let count = order.len();
                let rows = order.iter().enumerate().map(|(at, row)| {
                    let title = row.title().into();
                    let rung = Rung { list: "home", title, at, count, move_to: move_to.clone() };
                    self.row(*row, rung, &layout, cx).into_any_element()
                });
                rows.collect()
            }
            (None, Look::Loading) => vec![skeleton("waiting").rows(56., (24., 24.), 8).into_any_element()],
            _ => {
                let again = button("again", "Try again").on_click(cx.listener(|sheet, _, _, cx| sheet.prefs.again(cx)));
                vec![told("Couldn't load this.", Some(again.into_any_element()), cx).into_any_element()]
            }
        };
        let usual = told_now.data().is_none_or(|prefs| kept::layout(Some(prefs), cx).is_default_order());
        lets_go(div().id("edit-home"))
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(u(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(u(16.))
                    .child(div().flex_1().min_w_0().small_words().text_color(look.muted).child(ABOUT))
                    .child(
                        button("default-order", "Default order")
                            .icon("rotate-ccw")
                            .off(usual.then(|| SharedString::from("This is the default order")))
                            .on_click(cx.listener(|sheet, _, window, cx| {
                                kept::change(Layout::reset_order, cx);
                                stay(&sheet.focus, window, cx);
                            })),
                    ),
            )
            .child(div().flex().flex_col().gap(u(8.)).children(body))
            .child(div().small_words().text_color(look.muted).child(FOOT))
    }
}
