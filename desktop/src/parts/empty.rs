use gpui::prelude::*;
use gpui::{AnyElement, App, Role, SharedString, Window, div};

use super::icon;
use crate::look::{self, Words, u};

pub const BROKEN: &str = "cloud-off";

#[derive(IntoElement)]
pub struct Empty {
    icon: &'static str,
    title: SharedString,
    line: Option<SharedString>,
    buttons: Vec<AnyElement>,
}

pub fn empty(icon: &'static str, title: impl Into<SharedString>) -> Empty {
    Empty { icon, title: title.into(), line: None, buttons: Vec::new() }
}

impl Empty {
    pub fn line(self, words: impl Into<SharedString>) -> Self {
        Self { line: Some(words.into()), ..self }
    }

    pub fn button(mut self, button: impl IntoElement) -> Self {
        self.buttons.push(button.into_any_element());
        self
    }
}

impl RenderOnce for Empty {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx);
        let spoken = match &self.line {
            Some(line) => format!("{}. {line}", self.title),
            None => self.title.to_string(),
        };
        div()
            .id("empty")
            .role(Role::Status)
            .aria_label(spoken)
            .pt(u(64.))
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .gap(u(8.))
            .child(icon(self.icon).size(u(40.)).text_color(look.muted))
            .child(div().pt(u(8.)).section_words().text_color(look.text).child(self.title))
            .children(self.line.map(|line| div().max_w(u(560.)).body_words().text_color(look.muted).child(line)))
            .when(!self.buttons.is_empty(), |all| {
                all.child(div().pt(u(8.)).flex().flex_wrap().justify_center().gap(u(8.)).children(self.buttons))
            })
    }
}
