use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, FocusHandle, Role, SharedString, Window, deferred, div, relative};
use gpui_kit::TestSupportExt as _;

use crate::look::{self, Class, Words, u};
use crate::parts::button::{button, spinner};
use crate::parts::caption::{moves_window, window_buttons};
use crate::parts::{BAR, Space, icon, layers, motion};
use crate::rules::activity::size;
use crate::server::system::{Update, UpdateStage};
use crate::state::fetching::UpdateNow;
use crate::state::restart::{self, Cause, Now, Step};
use crate::state::store::{Watch, watch};

const COMES: Duration = Duration::from_millis(200);
const ABOVE_ALL: usize = 300;

pub struct Cover {
    focus: FocusHandle,
    now: Option<Now>,
    update: Watch<UpdateNow>,
    restarts: bool,
    release: SharedString,
}

fn release_words(update: &Update) -> String {
    let named = update.latest.as_ref().map(|latest| latest.version.as_str()).unwrap_or_default();
    let version = if update.staged.is_empty() { named } else { &update.staged };
    let version = (!version.is_empty()).then(|| format!("Yoru {version}"));
    let bytes = update.bytes.max(update.total);
    let bytes = (bytes > 0).then(|| format!("{} downloaded", size(bytes)));
    version.into_iter().chain(bytes).collect::<Vec<_>>().join(" · ")
}

impl Cover {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let from = restart::here(cx);
        cx.observe_in(&from, window, |cover, from, window, cx| {
            let before = cover.now.is_some();
            cover.now = from.read(cx).now();
            if cover.now.is_some() && !before {
                layers::close_all(window, cx);
                cover.focus.focus(window, cx);
            } else if before && cover.now.is_none() {
                window.blur(cx);
            }
            cx.notify();
        })
        .detach();
        let update = watch(UpdateNow, cx);
        cx.observe(update.slot(), |cover, _, cx| {
            let told = cover.update.data(cx);
            if let Some(words) = told.as_deref().filter(|_| cover.now.is_none()).map(release_words) {
                cover.release = words.into();
            }
            let restarts = told.is_some_and(|update| update.stage == UpdateStage::Restarting);
            let before = std::mem::replace(&mut cover.restarts, restarts);
            let own = crate::state::store::here(cx).read(cx).yoru().is_here();
            if restarts && !before && own && cover.now.is_none() {
                cx.defer(|cx| restart::begin(Cause::Update, cx));
            }
        })
        .detach();
        let now = from.read(cx).now();
        Self { focus: cx.focus_handle(), now, update, restarts: false, release: SharedString::default() }
    }

    fn bar(now: Now, window: &mut Window, cx: &mut App) -> AnyElement {
        let share = now.step.share(now.cause, now.since.elapsed());
        if now.step != Step::Back && !cx.reduce_motion() {
            window.request_animation_frame();
        }
        let look = look::of(cx);
        div()
            .id("cover-bar")
            .role(Role::ProgressIndicator)
            .aria_label("Progress")
            .aria_numeric_value(f64::from(share * 100.).round())
            .w_full()
            .h(u(10.))
            .rounded_full()
            .overflow_hidden()
            .bg(look.control)
            .child(div().h_full().w(relative(share)).rounded_full().bg(look.accent))
            .into_any_element()
    }

    fn steps(now: Now, cx: &App) -> AnyElement {
        let look = look::of(cx);
        let at = now.step.of(now.cause);
        let steps = now.cause.steps().iter().enumerate().map(|(place, words)| {
            let (done, here) = (place < at, place == at);
            let mark = match (done, here) {
                (true, _) => icon("check").size(u(20.)).text_color(look.accent_text).into_any_element(),
                (_, true) => spinner("cover-step", 20., look.accent_text).into_any_element(),
                _ => div().size(u(8.)).rounded_full().bg(look.quiet).into_any_element(),
            };
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap(u(8.))
                .child(div().size(u(20.)).flex().items_center().justify_center().child(mark))
                .child(div().strong_words().text_color(if here || done { look.text } else { look.muted }).child(*words))
        });
        div().w_full().flex().children(steps).into_any_element()
    }
}

impl Render for Cover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(now) = self.now else { return div().id("no-cover").into_any_element() };
        let space = Space::of(window);
        let (title, about) = now.cause.words(now.late);
        let seen = motion::here("cover-comes", true, COMES, window, cx);
        let moving = (!now.late).then(|| {
            let bar = Self::bar(now, window, cx);
            div().w_full().pt(u(36.)).flex().flex_col().gap(u(20.)).child(bar).child(Self::steps(now, cx))
        });
        let look = look::of(cx);
        let release = Some(self.release.clone());
        let release = release.filter(|words| now.cause == Cause::Update && !now.late && !words.is_empty());
        let whole = div()
            .id("cover")
            .role(Role::Alert)
            .aria_label(format!("{title}. {about}"))
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .inset_0()
            .bg(look.page)
            .opacity(seen)
            .flex()
            .items_center()
            .justify_center()
            .p(u(space.class.side()))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(u(BAR))
                    .flex()
                    .child(moves_window(div().h_full().flex_1()))
                    .child(window_buttons(
                        look.body,
                        look.control,
                        |window, _| crate::turn_full_screen(window),
                        window,
                        cx,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .max_w(u(560.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .when(now.late, |all| {
                        all.child(div().pb(u(20.)).child(icon("circle-alert").size(u(56.)).text_color(look.wait)))
                    })
                    .child(div().show_words(space.class.max(Class::L)).text_color(look.text).child(title))
                    .children(release.map(|words| div().pt(u(12.)).strong_words().text_color(look.body).child(words)))
                    .children(moving)
                    .child(div().pt(u(28.)).body_words().text_color(look.muted).child(about))
                    .when(now.late, |all| {
                        let exit = button("cover-exit", "Exit Yoru").main().tall().on_click(|_, _, cx| cx.quit());
                        all.child(div().pt(u(24.)).child(exit))
                    }),
            )
            .test_support();
        deferred(whole).with_priority(ABOVE_ALL).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::system::Latest;

    #[test]
    fn the_update_says_what_was_downloaded() {
        let latest = Some(Latest { version: "2".into(), ..Latest::default() });
        let update = Update { latest, ..Update::default() };
        assert_eq!(release_words(&update), "Yoru 2");
        let ready = Update { staged: "3".into(), bytes: 41_000_000, total: 41_000_000, ..update };
        assert_eq!(release_words(&ready), format!("Yoru 3 · {} downloaded", size(41_000_000)));
        assert_eq!(release_words(&Update::default()), "");
    }
}
