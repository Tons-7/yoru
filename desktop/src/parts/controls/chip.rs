use gpui::prelude::*;
use gpui::{AnyElement, App, ClickEvent, ElementId, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::super::{TARGET, icon, ring};
use crate::look::{self, Words, u};

pub fn chip(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let look = look::of(cx).clone();
    let words = words.into();
    let ring = ring(&look);
    let over = look.accent.opacity(0.28);
    let ink = if look.plain { look.on_accent } else { look.accent_text };
    div()
        .id(id)
        .group("chip")
        .role(Role::Button)
        .aria_label(SharedString::from(format!("Remove {words}")))
        .tab_index(0)
        .h(u(TARGET))
        .flex()
        .items_center()
        .rounded_full()
        .cursor_pointer()
        .focus_visible(move |it| it.shadow(ring))
        .on_click(remove)
        .child(
            div()
                .h(u(36.))
                .pl(u(14.))
                .pr(u(10.))
                .flex()
                .items_center()
                .gap(u(8.))
                .rounded_full()
                .bg(if look.plain { look.accent } else { look.tint_strong })
                .when(!look.plain, |it| it.group_hover("chip", move |it| it.bg(over)))
                .label_words()
                .text_color(ink)
                .child(words)
                .child(icon("x").size(u(16.)).text_color(ink)),
        )
        .test_support()
        .into_any_element()
}
