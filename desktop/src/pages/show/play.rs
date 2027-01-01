use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, Role, SharedString, Window, div, relative};

use super::acts;
use super::lead::{Main, Play};
use super::plan;
use super::whole::Whole;
use crate::actions::Action;
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::{Button, button};
use crate::parts::settle::widens;
use crate::parts::{Space, icon, ring};
use crate::state::places::Watch;

pub const LEAST: f32 = 200.;
const SLIM: f32 = 760.;
const CAUGHT_UP: &str = "You're caught up.";
const NOT_CERTAIN: &str = "Yoru is still looking which episode is next";

pub struct PlayButton {
    whole: Entity<Whole>,
    focus: FocusHandle,
    least: f32,
}

impl Focusable for PlayButton {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn press(whole: &Entity<Whole>, window: &mut Window, cx: &mut App) {
    match whole.read(cx).main(cx) {
        Main::Play(play) | Main::Next(play, _) => nav::play(Watch::new(play.show, play.episode), window, cx),
        Main::Again(again) => acts::start_again(whole, again, window, cx),
        Main::Wait { unseen: true, .. } => acts::run(Action::Alert, whole, window, cx),
        Main::Wait { .. } | Main::Unsure => {}
    }
}

fn alerted(whole: &Entity<Whole>, cx: &App) -> bool {
    let page = whole.read(cx).page(cx);
    page.is_some_and(|page| acts::show_of(&page).now(cx).alert == Some(true))
}

fn alert(whole: &Entity<Whole>, cx: &App) -> Button {
    let own = whole.clone();
    let on = alerted(whole, cx);
    let (words, sign) = if on { ("Alert on", "bell-ring") } else { ("Alert me", "bell") };
    let button = button("play", words).icon(sign);
    let button = if on { button } else { button.main() };
    button.on_click(move |_, window, cx| acts::run(Action::Alert, &own, window, cx))
}

fn start(whole: &Entity<Whole>, words: impl Into<SharedString>, sign: &'static str) -> Button {
    let own = whole.clone();
    button("play", words).main().icon(sign).on_click(move |_, window, cx| press(&own, window, cx))
}

fn waiting(label: &str, note: &str, cx: &App) -> Div {
    let look = look::of(cx);
    div().flex().flex_none().items_center().gap(u(10.)).child(icon("clock").size(u(20.)).text_color(look.text)).child(
        div()
            .child(div().strong_words().whitespace_nowrap().text_color(look.text).child(label.to_string()))
            .when(!note.is_empty(), |words| {
                words.child(div().small_words().whitespace_nowrap().text_color(look.body).child(CAUGHT_UP))
            }),
    )
}

fn place(done: f64, cx: &App) -> Div {
    let look = look::of(cx);
    div()
        .absolute()
        .left(u(20.))
        .right(u(20.))
        .bottom(u(5.))
        .h(u(3.))
        .rounded_full()
        .bg(look.on_accent.opacity(0.35))
        .child(div().h_full().rounded_full().w(relative(done.clamp(0.02, 1.) as f32)).bg(look.on_accent))
}

fn without_time(label: &str) -> SharedString {
    SharedString::from(label.split(" · ").next().unwrap_or_default().to_string())
}

pub fn short(main: &Main) -> SharedString {
    match main {
        Main::Play(play) | Main::Next(play, _) => without_time(&play.label),
        Main::Again(again) => again.label.into(),
        Main::Wait { label, .. } => label.clone().into(),
        Main::Unsure => "Play".into(),
    }
}

pub fn small(whole: &Entity<Whole>, cx: &App) -> AnyElement {
    let main = whole.read(cx).main(cx);
    let words = short(&main);
    match main {
        Main::Unsure => {
            button("play", words).main().icon("play").off(SharedString::from(NOT_CERTAIN)).into_any_element()
        }
        Main::Play(_) | Main::Next(..) => start(whole, words, "play").into_any_element(),
        Main::Again(_) => start(whole, words, "rotate-ccw").busy(whole.read(cx).starting()).into_any_element(),
        Main::Wait { unseen: true, .. } => alert(whole, cx).into_any_element(),
        Main::Wait { .. } => div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(6.))
            .label_words()
            .whitespace_nowrap()
            .text_color(look::of(cx).body)
            .child(icon("clock").size(u(16.)).text_color(look::of(cx).body))
            .child(words)
            .into_any_element(),
    }
}

impl PlayButton {
    pub fn new(whole: Entity<Whole>, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        Self { whole, focus: cx.focus_handle(), least: LEAST }
    }

    fn wide(&self, button: Button) -> Div {
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .min_w(u(self.least))
            .child(button.tall().wide().focus(&self.focus))
    }

    fn playing(&self, play: &Play, slim: bool) -> Div {
        let whole = SharedString::from(play.label.clone());
        let words = if slim { without_time(&play.label) } else { whole.clone() };
        let cut = words != whole;
        let button = start(&self.whole, words, "play").name(whole.clone());
        let button = match (play.hint.is_empty(), cut) {
            (false, _) => button.tip(play.hint.clone()),
            (true, true) => button.tip(whole),
            _ => button,
        };
        self.wide(button)
    }
}

impl Render for PlayButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = self.whole.read(cx).main(cx);
        let space = Space::of(window);
        let slim = space.content < SLIM;
        self.least = if plan::under(space) { space.content } else { LEAST };
        let line = |words: &str, own: AnyElement| {
            div().flex().flex_none().items_center().child(widens("play-wide", words, own))
        };
        match main {
            Main::Unsure => {
                let play = button("play", "Play").main().icon("play").off(SharedString::from(NOT_CERTAIN));
                line("Play", self.wide(play).into_any_element())
            }
            Main::Play(play) => {
                let bar = play.done.filter(|done| *done > 0.).map(|done| place(done, cx));
                line(&play.label, self.playing(&play, slim).children(bar).into_any_element())
            }
            Main::Next(play, _) => line(&play.label, self.playing(&play, slim).into_any_element()),
            Main::Again(again) => {
                let busy = self.whole.read(cx).starting();
                let again_button = start(&self.whole, again.label, "rotate-ccw").busy(busy);
                line(again.label, self.wide(again_button).into_any_element())
            }
            Main::Wait { label, unseen: true, .. } => {
                line("Alert", self.wide(alert(&self.whole, cx).tip(label)).into_any_element())
            }
            Main::Wait { label, note, .. } => {
                let ring = ring(look::of(cx));
                let spoken = if note.is_empty() { label.clone() } else { format!("{label}. {CAUGHT_UP}") };
                line(
                    &spoken.clone(),
                    div()
                        .id("waiting")
                        .role(Role::Status)
                        .aria_label(SharedString::from(spoken))
                        .track_focus(&self.focus)
                        .h(u(48.))
                        .min_w(u(self.least))
                        .pr(u(16.))
                        .flex()
                        .items_center()
                        .rounded(u(10.))
                        .focus_visible(move |it| it.shadow(ring))
                        .child(waiting(&label, note, cx))
                        .into_any_element(),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::lead::Again;
    use super::*;

    #[test]
    fn the_small_button_drops_the_time_left() {
        let play = Play { label: "Resume Ep 12 · 18 min left".into(), ..Play::default() };
        assert_eq!(short(&Main::Play(play)), "Resume Ep 12");
        assert_eq!(short(&Main::Again(Again { label: "Watch again", yes: "Start again" })), "Watch again");
        assert_eq!(short(&Main::Unsure), "Play");
    }
}
