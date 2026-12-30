use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, Role, Window, div};
use gpui_kit::TestSupportExt as _;

use crate::look::{self, Words, u};
use crate::parts::button::{button, spinner};
use crate::parts::{Space, icon};
use crate::server::system::UpdateStage;
use crate::state::fetching::UpdateNow;
use crate::state::restart::{self, Cause};
use crate::state::store::{Watch, watch};

pub struct Cover {
    focus: FocusHandle,
    now: Option<(Cause, bool)>,
    update: Watch<UpdateNow>,
    restarts: bool,
}

impl Cover {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let from = restart::here(cx);
        cx.observe_in(&from, window, |cover, from, window, cx| {
            let before = cover.now.is_some();
            cover.now = from.read(cx).now();
            if cover.now.is_some() && !before {
                cover.focus.focus(window, cx);
            } else if before && cover.now.is_none() {
                window.blur(cx);
            }
            cx.notify();
        })
        .detach();
        let update = watch(UpdateNow, cx);
        cx.observe(update.slot(), |cover, _, cx| {
            let restarts = cover.update.data(cx).is_some_and(|update| update.stage == UpdateStage::Restarting);
            let before = std::mem::replace(&mut cover.restarts, restarts);
            if restarts && !before && cover.now.is_none() {
                cx.defer(|cx| restart::begin(Cause::Update, cx));
            }
        })
        .detach();
        let now = from.read(cx).now();
        Self { focus: cx.focus_handle(), now, update, restarts: false }
    }

    fn mark(late: bool, cx: &App) -> gpui::AnyElement {
        let look = look::of(cx);
        if late {
            icon("circle-alert").size(u(40.)).text_color(look.wait).into_any_element()
        } else {
            spinner("cover-busy", 40., look.accent_text).into_any_element()
        }
    }
}

impl Render for Cover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((cause, late)) = self.now else { return div().id("no-cover").into_any_element() };
        let look = look::of(cx);
        let space = Space::of(window);
        let (title, about) = cause.words(late);
        div()
            .id("cover")
            .role(Role::Alert)
            .aria_label(format!("{title}. {about}"))
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .inset_0()
            .bg(look.page)
            .flex()
            .flex_col()
            .justify_center()
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .child(
                div()
                    .w_full()
                    .max_w(u(420.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(u(12.))
                    .child(Self::mark(late, cx))
                    .child(div().title_words().text_color(look.text).child(title))
                    .child(div().body_words().text_color(look.body).child(about))
                    .when(late, |all| {
                        all.child(button("cover-exit", "Exit Yoru").main().on_click(|_, _, cx| cx.quit()))
                    }),
            )
            .test_support()
            .into_any_element()
    }
}
