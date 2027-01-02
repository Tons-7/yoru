use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ClipboardItem, Context, Role, SharedString, Window, black, div,
    relative, white,
};
use gpui_kit::TestSupportExt as _;

use super::Player;
use super::bars::Room;
use super::bits::{glass, quiet};
use super::core::Step;
use super::wires::HOST_CHANGES;
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::{button, spinner};
use crate::parts::{icon, motion, on_phone};
use crate::rules::library::clock_time;
use crate::rules::skipping::{button_words, can_be_wrong, skipped_words, time_left};
use crate::rules::watching::{Button, Starting};
use crate::rules::watching::{
    By, DOWNLOAD_INSTEAD, DOWNLOAD_QUEUED, LOOKS_AGAIN, RAW_ANYWAY, RAW_NOTE, SLEPT, STARTING_STEPS,
};
use crate::state::places::{Downloads, Place, Settings, Tab};
use crate::video::NO_PLAYER;

const NEEDS_PLAYER: &str = "Yoru's player has to be downloaded once before anything can play.";
const STEPS_AFTER: i64 = 1000;
const CLOCK_AFTER: i64 = 10;
const CREEP: std::time::Duration = std::time::Duration::from_millis(1600);
const JUMP_FADE: std::time::Duration = std::time::Duration::from_millis(140);
const JUMP_EDGE: f32 = 48.;
const SHOOT: std::time::Duration = std::time::Duration::from_millis(450);
const SHOOTS: f32 = 22.;
const SIGN: f32 = 28.;

fn column() -> gpui::Div {
    div().flex().flex_col().items_center()
}

fn lined(scale: f32, draw: impl Fn(gpui::Hsla) -> AnyElement) -> gpui::Div {
    let edge = [(-1., 0.), (1., 0.), (0., -1.), (0., 1.5)].map(|(along, down)| {
        div().absolute().left(u(along * scale)).top(u(down * scale)).child(draw(black().opacity(0.45)))
    });
    div().relative().flex_none().children(edge).child(draw(white()))
}

pub fn failed_details(words: &str, cause: &str, release: &str) -> String {
    [words, cause, release].into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

fn shown_clock(starting: &Starting, seconds: i64) -> Option<String> {
    starting.clock.clone().or_else(|| (seconds >= CLOCK_AFTER).then(|| clock_time(seconds as f64)))
}

impl Player {
    pub fn poster(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let still = self.core.read(cx).facts().still.clone();
        let art = (!still.is_empty()).then(|| picture(still).size_full());
        Some(
            div()
                .absolute()
                .inset_0()
                .bg(black())
                .children(art)
                .child(div().absolute().inset_0().bg(black().opacity(0.72)))
                .into_any_element(),
        )
    }

    pub fn shows_steps(&self, cx: &Context<Self>) -> bool {
        let core = self.core.read(cx);
        core.starting(cx).is_some() && core.waited_here() >= STEPS_AFTER && !core.keeps_last()
    }

    pub fn starts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shows_steps(cx) {
            return None;
        }
        let core = self.core.read(cx);
        let starting = core.starting(cx)?;
        let look = look::of(cx).clone();
        let still = cx.reduce_motion();
        let line = |on: bool, at: usize| {
            let moving = div().absolute().top_0().bottom_0().w(relative(0.4)).rounded_full().bg(look.accent_text);
            let moving = match (on, still) {
                (false, _) => None,
                (true, true) => Some(moving.left_0().w_full().into_any_element()),
                (true, false) => Some(
                    moving
                        .with_animation(("creep", at), Animation::new(CREEP).repeat(), |it, part| {
                            it.left(relative(part * 1.4 - 0.4))
                        })
                        .into_any_element(),
                ),
            };
            div().relative().overflow_hidden().w_full().h(u(3.)).rounded_full().bg(glass(0.2)).children(moving)
        };
        let steps = STARTING_STEPS.iter().enumerate().map(|(at, name)| {
            let (done, on) = (at < starting.step, at == starting.step);
            let ink = if on || done { white() } else { glass(0.6) };
            div()
                .w(u(140.))
                .min_w_0()
                .flex_shrink(1.)
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(line(on, at).when(done, |it| it.bg(look.accent)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(u(6.))
                        .label_words()
                        .whitespace_nowrap()
                        .text_color(ink)
                        .when(done, |it| it.child(icon("check").size(u(14.)).text_color(white())))
                        .child(*name),
                )
        });
        let clock = shown_clock(&starting, core.waited_here() / 1000);
        let instead = core.offers_download();
        let queued = core.download_queued();
        let gone = core.yoru_gone();
        let stuck = starting.stuck.clone().filter(|_| !gone);
        let again = stuck.is_some().then(|| {
            button("search-again", "Try again")
                .main()
                .on_click(cx.listener(|player, _, _, cx| player.core.update(cx, |core, cx| core.try_again(cx))))
        });
        let words = match gone {
            true => "Can't reach Yoru. It starts by itself once Yoru answers.".into(),
            false => starting.words,
        };
        let download = self.download_button(queued, cx);
        Some(
            column()
                .id("starting")
                .role(Role::Status)
                .aria_label("Starting the episode")
                .gap(u(20.))
                .max_w(u(560.))
                .px(u(12.))
                .child(div().w_full().flex().justify_center().gap(u(12.)).children(steps))
                .child(
                    column()
                        .gap(u(4.))
                        .text_center()
                        .children(stuck.map(|stuck| div().section_words().text_color(white()).child(stuck)))
                        .child(div().body_words().text_color(white()).child(words))
                        .children(clock.map(|clock| div().small_words().text_color(glass(0.7)).child(clock))),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(u(8.))
                        .children(again)
                        .children(self.can_choose_release(cx).then(|| self.release_button("Choose release", cx)))
                        .children((instead || queued).then_some(download))
                        .child(
                            button("cancel", "Cancel")
                                .on_click(cx.listener(|player, _, window, cx| player.stop(window, cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn download_button(&self, queued: bool, cx: &Context<Self>) -> crate::parts::button::Button {
        if queued {
            return button("queued", DOWNLOAD_QUEUED).on_click(|_, window, cx| {
                nav::open(Place::Downloads(Downloads::default()), window, cx);
            });
        }
        button("download-instead", DOWNLOAD_INSTEAD).icon("download").on_click(cx.listener(|player, _, _, cx| {
            player.core.update(cx, |core, cx| core.download_instead(cx));
        }))
    }

    fn release_button(&self, words: &'static str, cx: &mut Context<Self>) -> crate::parts::button::Button {
        button("choose-release", words).on_click(cx.listener(|player, _, window, cx| player.choose_release(window, cx)))
    }

    pub fn card(&self, id: &'static str, name: SharedString) -> gpui::Stateful<gpui::Div> {
        quiet(id)
            .role(Role::Alert)
            .aria_label(name)
            .flex()
            .flex_col()
            .items_center()
            .gap(u(12.))
            .max_w(u(560.))
            .px(u(24.))
            .text_center()
            .text_color(white())
    }

    pub fn troubled(&self, tall: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let core = self.core.read(cx);
        match core.step().clone() {
            Step::Refused(_) => self.refused(cx),
            Step::Outside(told) => Some(self.outside(told, cx)),
            Step::Tv(tv) => Some(self.on_tv(&tv, tall, cx)),
            Step::Broken { words, cause } => Some(self.broken(words, cause, cx)),
            _ => None,
        }
    }

    fn refused(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let refused = self.core.read(cx).refused()?;
        let look = look::of(cx).clone();
        let waits = refused.not_out && self.asks_when_out(cx);
        let buttons = refused.buttons.iter().enumerate().filter_map(|(at, kind)| {
            let kind = *kind;
            if kind == Button::AnotherRelease && !self.can_choose_release(cx) {
                return None;
            }
            let aside = matches!(kind, Button::OtherEpisodes | Button::QualitySettings);
            let made = button(("refused", at), kind.words()).name(kind.words());
            let made = match at {
                0 if !waits => made.tall().main().focus(&self.keep),
                _ if aside => made.plain(),
                _ => made.tall(),
            };
            Some((aside, made.on_click(cx.listener(move |player, _, window, cx| player.press(kind, window, cx)))))
        });
        let (aside, buttons): (Vec<_>, Vec<_>) = buttons.partition(|(aside, _)| *aside);
        let row = |all: Vec<(bool, crate::parts::button::Button)>| {
            let all = all.into_iter().map(|(_, button)| button);
            div().flex().flex_wrap().justify_center().gap(u(8.)).children(all)
        };
        let raw = refused.raw.map(|title| {
            column()
                .pt(u(8.))
                .gap(u(8.))
                .child(div().body_words().text_color(look.wait).child(RAW_NOTE))
                .when(!title.is_empty(), |it| {
                    it.child(div().max_w_full().small_words().text_color(glass(0.65)).truncate().child(title))
                })
                .child(button("raw", RAW_ANYWAY).on_click(cx.listener(|player, _, _, cx| {
                    player.core.update(cx, |core, cx| core.watch_raw(cx));
                })))
        });
        Some(
            self.card("refused", refused.words.clone().into())
                .child(div().section_words().child(refused.words))
                .children(refused.elsewhere.map(|words| div().body_words().text_color(glass(0.8)).child(words)))
                .children(refused.not_out.then(|| self.when_out(cx)).flatten())
                .when(refused.not_out, |it| it.child(div().small_words().text_color(glass(0.8)).child(LOOKS_AGAIN)))
                .child(row(buttons).pt(u(8.)))
                .when(!aside.is_empty(), |it| it.child(row(aside)))
                .children(raw)
                .into_any_element(),
        )
    }

    fn press(&mut self, kind: Button, window: &mut Window, cx: &mut Context<Self>) {
        let settings = |tab| Place::Settings(Settings { tab: Some(tab), ..Settings::default() });
        match kind {
            Button::Play | Button::TryAgain => self.core.update(cx, |core, cx| core.try_again(cx)),
            Button::PlayHere => self.core.update(cx, |core, cx| core.play_here(cx)),
            Button::AnotherRelease => self.choose_release(window, cx),
            Button::OtherEpisodes => self.to_show(window, cx),
            Button::ChangePlayer => super::bars::outside_settings(window, cx),
            Button::QualitySettings | Button::AddSite => {
                nav::open(settings(Tab::Quality), window, cx);
            }
        }
    }

    fn broken(&self, words: SharedString, cause: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let core = self.core.read(cx);
        let release = core.session().map(|session| session.title.clone()).unwrap_or_default();
        let copied = failed_details(&words, &cause, &release);
        let live = core.place().is_some();
        let lost = cause.contains(NO_PLAYER);
        let choose = live && !lost && self.can_choose_release(cx);
        let (get, getting) = if lost { Some(self.get_player(cx)).unzip() } else { (None, None) };
        let cause = if lost { NEEDS_PLAYER.into() } else { cause };
        let again = button("try-again", "Try again").tall().focus(&self.keep);
        let again = if lost { again } else { again.main() };
        self.card("broken", words.clone())
            .child(div().section_words().child(words))
            .child(div().body_words().text_color(glass(0.75)).line_clamp(3).text_ellipsis().child(cause))
            .when(!release.is_empty(), |it| {
                it.child(div().max_w_full().small_words().text_color(glass(0.6)).truncate().child(release))
            })
            .child(
                div()
                    .pt(u(8.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(u(8.))
                    .children(get)
                    .child(again.on_click(
                        cx.listener(|player, _, _, cx| player.core.update(cx, |core, cx| core.try_again(cx))),
                    ))
                    .children(choose.then(|| self.release_button("Try another release", cx).tall())),
            )
            .children(getting.flatten())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(u(8.))
                    .when(live, |it| {
                        it.child(
                            button("other-episodes", "Other episodes")
                                .plain()
                                .on_click(cx.listener(|player, _, window, cx| player.to_show(window, cx))),
                        )
                    })
                    .child(button("copy-details", "Copy details").plain().icon("copy").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                        crate::state::undo::copied("Copied", cx);
                    })),
            )
            .into_any_element()
    }

    fn outside(&self, told: crate::server::watching::Outside, cx: &mut Context<Self>) -> AnyElement {
        let core = self.core.read(cx);
        let player = core.session().map(|session| session.player.clone()).unwrap_or_default();
        let name = if player == "vlc" { "VLC" } else { "mpv" };
        let open = told.running || told.next;
        let words: SharedString = match (&told.failed, told.running) {
            (failed, _) if !failed.is_empty() => failed.clone().into(),
            (_, true) => format!("Playing in {name}").into(),
            _ if told.next => "Opening the next episode".into(),
            _ => format!("{name} was closed").into(),
        };
        let episode = super::facts::outside_line(&told, core.facts());
        let line = if open { "Your place is saved while it plays." } else { "Your place is saved." };
        self.card("outside", words.clone())
            .child(icon("monitor").size(u(40.)).text_color(white()))
            .child(div().section_words().child(words))
            .child(div().strong_words().child(episode))
            .child(div().body_words().text_color(glass(0.75)).child(line))
            .child(
                div()
                    .pt(u(8.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(u(8.))
                    .child(button("play-here", "Play here instead").main().tall().focus(&self.keep).on_click(
                        cx.listener(|player, _, _, cx| player.core.update(cx, |core, cx| core.play_here(cx))),
                    ))
                    .when(open, |it| {
                        it.child(button("stop-outside", format!("Stop {name}")).tall().on_click(
                            cx.listener(|player, _, _, cx| player.core.update(cx, |core, cx| core.stop_outside(cx))),
                        ))
                    })
                    .when(!open, |it| {
                        it.child(button("open-again", format!("Open in {name} again")).tall().on_click(
                            cx.listener(|player, _, _, cx| player.core.update(cx, |core, cx| core.try_again(cx))),
                        ))
                    })
                    .child(
                        button("change-player", "Change player")
                            .tall()
                            .plain()
                            .on_click(|_, window, cx| super::bars::outside_settings(window, cx)),
                    ),
            )
            .into_any_element()
    }

    pub fn big_play(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let ring = crate::parts::ring(&look);
        div()
            .id("big-play")
            .role(Role::Button)
            .aria_label("Play")
            .track_focus(&self.keep.clone().tab_stop(true))
            .size(u(88.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(look.accent)
            .cursor_pointer()
            .hover(|it| it.bg(look.accent_hover))
            .focus_visible(move |it| it.shadow(ring))
            .on_click(cx.listener(|player, _, window, cx| {
                cx.stop_propagation();
                player.focus.focus(window, cx);
                player.play_pause(cx);
            }))
            .child(icon("play").size(u(38.)).text_color(look.on_accent))
            .test_support()
            .into_any_element()
    }

    pub fn waiting(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let core = self.core.read(cx);
        let switching = || core.keeps_last().then(|| (core.waited_here(), None));
        let (passed, words) = core.waits(cx).or_else(switching)?;
        if passed < super::core::RING_AFTER {
            return None;
        }
        let instead = core.offers_download().then(|| self.download_button(core.download_queued(), cx));
        Some(
            column()
                .id("waiting")
                .role(Role::Status)
                .aria_label("Loading")
                .gap(u(14.))
                .child(spinner("waiting-ring", 48., white()))
                .children(words.map(|words| {
                    div()
                        .px(u(14.))
                        .py(u(8.))
                        .rounded(u(10.))
                        .bg(black().opacity(0.7))
                        .body_words()
                        .text_color(white())
                        .child(words)
                }))
                .children(instead)
                .into_any_element(),
        )
    }

    fn float(&self, id: &'static str, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let look = look::of(cx);
        quiet(id)
            .relative()
            .flex()
            .items_center()
            .h(u(48.))
            .rounded(u(12.))
            .overflow_hidden()
            .bg(if look.plain { look.float } else { look.float.opacity(0.92) })
            .border_1()
            .border_color(look.line)
            .text_color(look.text)
    }

    fn float_button(
        &self,
        id: &'static str,
        words: impl Into<SharedString>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let look = look::of(cx);
        let words = words.into();
        let ring = crate::parts::ring_inside(look);
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(words.clone())
            .tab_index(0)
            .h_full()
            .min_w(u(44.))
            .px(u(18.))
            .flex()
            .items_center()
            .gap(u(10.))
            .cursor_pointer()
            .strong_words()
            .hover(|it| it.bg(look.control))
            .focus_visible(move |it| it.shadow(ring))
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
            .child(words)
    }

    pub fn corner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sharing = self.core.read(cx).shares_skips(cx);
        let offered = self.core.read(cx).skip_offered(cx);
        let look = look::of(cx).clone();
        if let Some(skip) = offered {
            let core = self.core.read(cx);
            let status = core.status();
            let left = time_left(&skip, status.seconds) as f32;
            let key = crate::player::panels::keymap(cx).hint(crate::rules::keys::Action::Skip);
            let ending = matches!(skip.kind.as_str(), "ed" | "mixed-ed");
            let after = status.length - skip.end;
            let more = ending && after > 15.;
            let next = ending && !more && !core.room().guest() && !core.facts().next_words.is_empty();
            let next = next && core.next_is_here(cx);
            let skip = self
                .float("skip-box", cx)
                .child(
                    self.float_button("skip", button_words(&skip), cx)
                        .when(!on_phone(), |it| it.child(div().small_words().text_color(look.muted).child(key)))
                        .on_click(cx.listener(|player, _, _, cx| {
                            player.skip(cx);
                        }))
                        .test_support(),
                )
                .child(div().absolute().left_0().bottom_0().h(u(2.)).w(relative(left)).bg(look.accent_text));
            let next = next.then(|| {
                self.float("next-box", cx).child(
                    self.float_button("next-now", "Next episode", cx)
                        .on_click(cx.listener(|player, _, _, cx| {
                            player.core.update(cx, |core, cx| core.end_and_next(cx));
                        }))
                        .test_support(),
                )
            });
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(u(6.))
                    .child(div().flex().gap(u(8.)).children(next).child(skip))
                    .when(more, |it| {
                        it.child(div().small_words().text_color(glass(0.8)).child("More after the ending"))
                    })
                    .into_any_element(),
            );
        }
        let skipped = self.core.update(cx, |core, _| core.skipped())?;
        let wrong = can_be_wrong(&skipped, sharing);
        let undo = |id: &'static str, words: &'static str, wrong: bool, player: &Self, cx: &mut Context<Self>| {
            player
                .float_button(id, words, cx)
                .on_click(cx.listener(move |player, _, _, cx| {
                    player.core.update(cx, |core, cx| core.undo_skip(wrong, cx));
                }))
                .test_support()
        };
        Some(
            self.float("skipped", cx)
                .role(Role::Status)
                .child(div().pl(u(18.)).pr(u(6.)).body_words().text_color(look.body).child(skipped_words(&skipped)))
                .child(undo("undo-skip", "Undo", false, self, cx))
                .children(wrong.then(|| undo("wrong-skip", "Wrong skip", true, self, cx)))
                .into_any_element(),
        )
    }

    pub fn resumed_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.core.read(cx).resumed()?;
        let look = look::of(cx).clone();
        Some(
            self.float("resumed", cx)
                .role(Role::Status)
                .child(
                    div()
                        .pl(u(18.))
                        .pr(u(6.))
                        .body_words()
                        .text_color(look.body)
                        .child(format!("Resumed at {}", clock_time(at))),
                )
                .child(
                    self.float_button("start-over", "Start over", cx)
                        .on_click(cx.listener(|player, _, _, cx| player.seek_to(0., cx)))
                        .test_support(),
                )
                .into_any_element(),
        )
    }

    pub fn jumped_line(&self, room: Room, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = motion::here("jumped", self.jumping && self.hands.aside, JUMP_FADE, window, cx);
        if shown <= 0. {
            return None;
        }
        let steps = self.hands.steps;
        let (back, count) = (steps.back(), SharedString::from(steps.count()));
        let scale = room.scale().max(1.);
        let since = self.hands.stepped.map_or(SHOOT, |at| at.elapsed());
        let part = if cx.reduce_motion() { 1. } else { (since.as_secs_f32() / SHOOT.as_secs_f32()).min(1.) };
        if part < 1. {
            window.request_animation_frame();
        }
        let gone = 1. - (1. - part).powi(3);
        let arrow = SIGN * scale;
        let way = if back { "chevron-left" } else { "chevron-right" };
        let sign = move |along: f32, seen: f32| {
            lined(scale, move |colour| icon(way).size(u(arrow)).text_color(colour.opacity(seen)).into_any_element())
                .absolute()
                .top_0()
                .map(|it| if back { it.right(u(along)) } else { it.left(u(along)) })
        };
        let signs = div()
            .relative()
            .flex_none()
            .w(u(arrow + SHOOTS * scale))
            .h(u(arrow))
            .child(sign(0., 1.))
            .when(part < 1., |it| it.child(sign(SHOOTS * scale * gone, 1. - part)));
        let number = lined(scale, move |colour| div().text_color(colour).child(count.clone()).into_any_element());
        let told = div()
            .id("jumped")
            .role(Role::Status)
            .aria_label(steps.words())
            .flex()
            .map(|it| if back { it.flex_row_reverse() } else { it })
            .items_center()
            .gap(u(6. * scale))
            .title_words()
            .font_weight(gpui::FontWeight::BOLD)
            .text_size(u(26. * scale))
            .line_height(u(32. * scale))
            .whitespace_nowrap()
            .child(number)
            .child(signs)
            .test_support();
        let aside = u(JUMP_EDGE * scale);
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .map(|it| if back { it.left(aside) } else { it.right(aside) })
                .flex()
                .items_center()
                .opacity(shown)
                .child(told)
                .into_any_element(),
        )
    }

    pub fn notice_line(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let words = self.said_words(cx)?;
        let look = look::of(cx);
        Some(
            div()
                .id("notice")
                .role(Role::Status)
                .aria_label(words.clone())
                .px(u(16.))
                .py(u(8.))
                .rounded_full()
                .bg(if look.plain { look.float } else { black().opacity(0.7) })
                .label_words()
                .text_color(white())
                .child(words)
                .into_any_element(),
        )
    }

    pub fn told_words(&self, cx: &App) -> Option<SharedString> {
        let jumped = self.jumping.then(|| self.hands.steps.words().into());
        jumped.or_else(|| self.said_words(cx))
    }

    fn said_words(&self, cx: &App) -> Option<SharedString> {
        self.notice.clone().or_else(|| self.core.read(cx).slept().then(|| SLEPT.into()))
    }

    pub fn skip(&mut self, cx: &mut Context<Self>) -> bool {
        self.core.update(cx, |core, cx| core.skip(cx))
    }

    pub fn next(&mut self, by: By, cx: &mut Context<Self>) {
        if self.core.read(cx).room().guest() {
            return self.say(HOST_CHANGES, cx);
        }
        if !self.core.update(cx, |core, cx| core.next(by, cx)) {
            self.say(self.no_next(cx), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_to_copy_leave_out_what_is_unknown() {
        assert_eq!(failed_details("a", "", "c"), "a\nc");
        assert_eq!(failed_details("a", "b", ""), "a\nb");
    }

    #[test]
    fn the_clock_shows_after_ten_seconds() {
        let starting = Starting { step: 0, words: String::new(), clock: None, stuck: None };
        assert_eq!(shown_clock(&starting, 9), None);
        assert_eq!(shown_clock(&starting, 12).as_deref(), Some("0:12"));
        let later = Starting { clock: Some("1:05".into()), ..starting };
        assert_eq!(shown_clock(&later, 65).as_deref(), Some("1:05"));
    }
}
