use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, ElementId, KeyDownEvent, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::super::{TARGET, icon, ring, tip};
use super::choices::{self, Choice, Seat, Told};
use super::kept;
use crate::look::{self, Words, u};

#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    told: Told,
    icon: Option<&'static str>,
    round: bool,
    wide: bool,
    empty: SharedString,
    off: Option<SharedString>,
}

pub fn select(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    value: impl Into<SharedString>,
    items: impl Into<Rc<[Choice]>>,
) -> Select {
    let mut told = Told::new(name.into());
    told.items = items.into();
    told.picked = vec![value.into()];
    told.search_words = "Search…".into();
    Select { id: id.into(), told, icon: None, round: false, wide: false, empty: "Choose".into(), off: None }
}

impl Select {
    pub fn icon(self, icon: &'static str) -> Self {
        Self { icon: Some(icon), ..self }
    }

    pub fn round(self) -> Self {
        Self { round: true, ..self }
    }

    pub fn wide(self) -> Self {
        Self { wide: true, ..self }
    }

    pub fn empty(self, words: impl Into<SharedString>) -> Self {
        Self { empty: words.into(), ..self }
    }

    pub fn search_words(mut self, words: impl Into<SharedString>) -> Self {
        self.told.search_words = words.into();
        self
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        Self { off: why.into(), ..self }
    }

    pub fn on_change(mut self, change: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.told.change = Some(Rc::new(move |picked: Vec<SharedString>, window, cx| {
            if let Some(value) = picked.into_iter().next() {
                change(value, window, cx);
            }
        }));
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        let seat = kept(self.id.clone(), window, cx, |_, _| Seat::default());
        choices::refresh(&seat, &self.told, window, cx);
        let open = seat.read(cx).is_open();
        let measure = seat.read(cx).measure();
        let off = self.off.is_some();
        let value = self.told.picked.first();
        let chosen = value.and_then(|value| self.told.items.iter().find(|item| item.value == *value));
        let words = chosen.map_or(self.empty, |item| item.label.clone());
        let spoken = SharedString::from(format!("{}, {words}", self.told.title));
        let ring = ring(&look);
        let (ink, over) = (look.control_text, look.control_hover);
        let show = {
            let told = self.told;
            move |window: &mut Window, cx: &mut App| choices::open(&seat, told.clone(), 0., window, cx)
        };
        let by_key = show.clone();
        div()
            .id(self.id)
            .group("select")
            .role(Role::ComboBox)
            .aria_label(spoken)
            .aria_expanded(open)
            .tab_index(0)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .min_h(u(TARGET))
            .max_w_full()
            .when(self.wide, |all| all.w_full())
            .map(|all| if self.round { all.rounded_full() } else { all.rounded(u(12.)) })
            .focus_visible(move |all| all.shadow(ring))
            .when(off, |all| all.opacity(0.4).aria_disabled(true))
            .when_some(self.off.filter(|why| !why.is_empty()), |all, why| all.tooltip(tip(why)))
            .when(!off, |all| {
                all.cursor_pointer()
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        show(window, cx);
                    })
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "down" | "up")
                            && !event.keystroke.modifiers.modified()
                        {
                            cx.stop_propagation();
                            by_key(window, cx);
                        }
                    })
            })
            .child(
                div()
                    .h(u(if self.round { 36. } else { 40. }))
                    .w_full()
                    .min_w_0()
                    .pl(u(14.))
                    .pr(u(12.))
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .map(|face| if self.round { face.rounded_full() } else { face.rounded(u(10.)) })
                    .bg(if open { over } else { look.control })
                    .when(look.outline > 0., |face| face.border_1().border_color(look.text))
                    .when(!off, |face| face.group_hover("select", move |face| face.bg(over)))
                    .label_words()
                    .text_color(ink)
                    .children(self.icon.map(|name| icon(name).size(u(16.)).text_color(ink)))
                    .child(div().flex_1().min_w_0().truncate().child(words))
                    .child(icon("chevron-down").size(u(16.)).text_color(ink)),
            )
            .child(measure)
            .test_support()
    }
}
