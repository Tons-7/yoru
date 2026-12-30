use gpui::prelude::*;
use gpui::{App, ElementId, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::super::button::Button;
use super::super::card::Tone;
use super::super::icon;
use crate::look::{self, Words, u};

#[derive(IntoElement)]
pub struct Notice {
    id: ElementId,
    tone: Tone,
    icon: &'static str,
    words: SharedString,
    buttons: Vec<Button>,
}

pub fn notice(id: impl Into<ElementId>, tone: Tone, words: impl Into<SharedString>) -> Notice {
    let icon = match tone {
        Tone::Good => "circle-check",
        Tone::Wait => "triangle-alert",
        Tone::Bad => "circle-alert",
        Tone::Plain | Tone::Accent | Tone::Air => "info",
    };
    Notice { id: id.into(), tone, icon, words: words.into(), buttons: Vec::new() }
}

impl Notice {
    pub fn icon(self, icon: &'static str) -> Self {
        Self { icon, ..self }
    }

    pub fn button(mut self, button: Button) -> Self {
        self.buttons.push(button);
        self
    }
}

impl RenderOnce for Notice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx);
        let ink = if self.tone == Tone::Plain { look.muted } else { self.tone.colour(cx) };
        div()
            .id(self.id)
            .role(if self.tone == Tone::Bad { Role::Alert } else { Role::Status })
            .aria_label(self.words.clone())
            .w_full()
            .min_h(u(48.))
            .pl(u(16.))
            .pr(u(if self.buttons.is_empty() { 16. } else { 4. }))
            .py(u(2.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(12.))
            .bg(look.card)
            .when(look.outline > 0., |all| all.border_1().border_color(look.line))
            .child(icon(self.icon).size(u(20.)).text_color(ink))
            .child(div().flex_1().min_w_0().py(u(8.)).body_words().text_color(look.text).child(self.words))
            .children(self.buttons.into_iter().map(Button::plain))
            .test_support()
    }
}
