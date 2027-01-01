use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, Role, SharedString, Task, WeakEntity, Window, div, white,
};
use gpui_kit::TestSupportExt as _;

use super::Player;
use super::bits::{control, glass};
use super::errands::away;
use crate::look::{self, Words, u};
use crate::parts::button::{button, spinner};
use crate::parts::controls::slider;
use crate::parts::{TARGET, icon, layers, ring_inside};
use crate::rules::library::clock_time;
use crate::rules::watching::By;
use crate::server::Fault;
#[cfg(target_os = "macos")]
use crate::server::tv::AIRPLAY;
use crate::server::tv::{Phase, Tv, Tvs};
use crate::state::fetching::AccessNow;
use crate::state::store::{Change, Watch, here, watch};

pub const NAME: &str = if cfg!(target_os = "macos") { "Cast or AirPlay" } else { "Cast to a TV" };

const WIDE: f32 = 460.;
const LOOKS_AGAIN: Duration = Duration::from_secs(2);
const JUMP: f64 = 10.;
const ROOMY: f32 = 560.;
const ORIGINAL: &str = "This TV gets the original file. Choose subtitles with its own remote.";

pub struct Televisions {
    focus: FocusHandle,
    player: WeakEntity<Player>,
    told: Option<Result<Tvs, SharedString>>,
    opens: bool,
    access: Watch<AccessNow>,
    #[cfg(target_os = "macos")]
    closed: u32,
    _looks: Task<()>,
}

#[cfg(target_os = "macos")]
fn apples_button() -> impl IntoElement {
    gpui::canvas(
        |bounds, window, cx| {
            let dot = |side: gpui::Pixels| (f32::from(side) * window.scale_factor()).round() as i32;
            let area = (dot(bounds.origin.x), dot(bounds.origin.y), dot(bounds.size.width), dot(bounds.size.height));
            super::airplay::lay(area, window, cx);
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

pub fn open(player: WeakEntity<Player>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| Televisions::new(player, cx));
    layers::dialog(NAME, view, WIDE, window, cx);
}

pub fn about(tv: &Tv) -> String {
    match tv.phase.lives() {
        true if tv.title.is_empty() => "Playing now".into(),
        true => format!("Playing {} · Episode {}", tv.title, tv.episode),
        false if tv.original => format!("{}plays the original file", lead(&tv.model)),
        false => tv.model.clone(),
    }
}

fn lead(model: &str) -> String {
    if model.is_empty() { String::new() } else { format!("{model}, ") }
}

pub fn headline(tv: &Tv) -> String {
    match tv.phase {
        Phase::Connecting => format!("Opening on {}", tv.name),
        Phase::Ended => format!("Finished on {}", tv.name),
        Phase::Left => format!("Stopped on {}", tv.name),
        Phase::Failed => format!("Couldn't play on {}", tv.name),
        _ => format!("Playing on {}", tv.name),
    }
}

impl Televisions {
    fn new(player: WeakEntity<Player>, cx: &mut Context<Self>) -> Self {
        let yoru = here(cx).read(cx).yoru().clone();
        let looks = cx.spawn(async move |view, cx| {
            loop {
                let yoru = yoru.clone();
                let Ok(told) = away("looking for TVs", move || yoru.tvs()).await else { return };
                let told = told.map_err(|fault: Fault| fault.words.into());
                let shown = view.update(cx, |view: &mut Self, cx| {
                    let worse = told.is_err() && matches!(view.told, Some(Ok(_)));
                    if !worse {
                        view.told = Some(told);
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(LOOKS_AGAIN).await;
            }
        });
        let access = watch(AccessNow, cx);
        #[cfg(target_os = "macos")]
        cx.on_release(|_, cx| super::airplay::hide(cx)).detach();
        Self {
            focus: cx.focus_handle(),
            player,
            told: None,
            opens: false,
            access,
            #[cfg(target_os = "macos")]
            closed: super::airplay::closed(cx),
            _looks: looks,
        }
    }

    #[cfg(target_os = "macos")]
    fn airplay(&self, cx: &Context<Self>) -> AnyElement {
        let look = look::of(cx);
        let (ring, over) = (ring_inside(look), look.hover_row);
        let asked = super::airplay::closed(cx) != self.closed;
        let row = div()
            .id("airplay")
            .role(Role::Button)
            .aria_label("AirPlay")
            .tab_index(0)
            .min_h(u(TARGET + 16.))
            .px(u(12.))
            .py(u(8.))
            .flex()
            .items_center()
            .gap(u(14.))
            .rounded(u(10.))
            .cursor_pointer()
            .hover(move |it| it.bg(over))
            .focus_visible(move |it| it.shadow(ring))
            .on_click(|_, window, cx| super::airplay::open_list(window, cx))
            .child(icon("tv").size(u(24.)).flex_none().text_color(look.text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().strong_words().text_color(look.text).child("AirPlay"))
                    .child(div().small_words().text_color(look.muted).child("Apple TV and TVs with AirPlay")),
            )
            .child(div().relative().size(u(TARGET)).flex_none().child(apples_button()))
            .test_support();
        let plays =
            div().pt(u(8.)).flex().child(button("play-airplay", "Play on the chosen TV").main().tall().on_click(
                cx.listener(|view, _, window, cx| {
                    layers::close(window, cx);
                    let tv = Tv { id: AIRPLAY.into(), name: "your TV".into(), volume: -1., ..Tv::default() };
                    view.player.update(cx, |player, cx| player.cast_to(&tv, window, cx)).ok();
                }),
            ));
        div().flex().flex_col().child(row).when(asked, |it| it.child(plays)).into_any_element()
    }

    fn lets_in(&mut self, cx: &mut Context<Self>) {
        self.opens = true;
        let (done, failed) = (cx.weak_entity(), cx.weak_entity());
        Change::new(|yoru| yoru.set_reachable(true))
            .then(move |_, cx| {
                let _ = done.update(cx, |view, cx| {
                    view.access.again(cx);
                    (view.opens, view.told) = (false, None);
                    cx.notify();
                });
            })
            .otherwise(move |fault, cx| {
                let words = fault.words.clone();
                crate::state::undo::warn(words, None, cx);
                let _ = failed.update(cx, |view, cx| {
                    view.opens = false;
                    cx.notify();
                });
            })
            .send(cx);
        cx.notify();
    }

    fn row(&self, at: usize, tv: &Tv, cx: &Context<Self>) -> AnyElement {
        let look = look::of(cx);
        let about = about(tv);
        let name = if about.is_empty() { tv.name.clone() } else { format!("{}, {about}", tv.name) };
        let ring = ring_inside(look);
        let over = look.hover_row;
        let chosen = tv.clone();
        div()
            .id(("tv", at))
            .role(Role::Button)
            .aria_label(name)
            .tab_index(0)
            .min_h(u(TARGET + 16.))
            .px(u(12.))
            .py(u(8.))
            .flex()
            .items_center()
            .gap(u(14.))
            .rounded(u(10.))
            .cursor_pointer()
            .hover(move |it| it.bg(over))
            .focus_visible(move |it| it.shadow(ring))
            .on_click(cx.listener(move |view, _, window, cx| {
                layers::close(window, cx);
                let tv = chosen.clone();
                view.player.update(cx, |player, cx| player.cast_to(&tv, window, cx)).ok();
            }))
            .child(icon("tv").size(u(24.)).flex_none().text_color(look.text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().strong_words().text_color(look.text).truncate().child(tv.name.clone()))
                    .when(!about.is_empty(), |it| {
                        it.child(div().small_words().text_color(look.muted).truncate().child(about))
                    }),
            )
            .child(icon("chevron-right").size(u(18.)).flex_none().text_color(look.muted))
            .test_support()
            .into_any_element()
    }

    fn looking(words: &'static str, cx: &App) -> AnyElement {
        let look = look::of(cx);
        div()
            .id("looking-for-tvs")
            .role(Role::Status)
            .aria_label(words)
            .min_h(u(TARGET))
            .flex()
            .items_center()
            .gap(u(14.))
            .child(spinner("tvs-busy", 20., look.accent_text))
            .child(div().body_words().text_color(look.body).child(words))
            .into_any_element()
    }

    fn message(words: impl Into<SharedString>, cx: &App) -> AnyElement {
        div().body_words().text_color(look::of(cx).body).child(words.into()).into_any_element()
    }
}

impl Focusable for Televisions {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Televisions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        let airplay = self.told.as_ref().is_some_and(|told| told.as_ref().is_ok_and(|told| told.reachable));
        let body: Vec<AnyElement> = match &self.told {
            None => vec![Self::looking("Looking for TVs", cx)],
            Some(Err(words)) => vec![Self::message(words.clone(), cx)],
            Some(Ok(told)) if !told.reachable => vec![
                Self::message(
                    "Your TV plays straight from Yoru, so Yoru has to let other devices at home reach it. \
                     Nobody gets in without your OK.",
                    cx,
                ),
                div()
                    .pt(u(4.))
                    .flex()
                    .child(
                        button("let-tvs-in", if self.opens { "Turning on" } else { "Turn it on" })
                            .main()
                            .tall()
                            .off(self.opens.then(|| SharedString::from("One moment")))
                            .on_click(cx.listener(|view, _, _, cx| view.lets_in(cx))),
                    )
                    .into_any_element(),
            ],
            Some(Ok(told)) if told.tvs.is_empty() => vec![
                Self::looking("No TV found yet. Still looking.", cx),
                Self::message(
                    "Turn the TV on and connect it to the same Wi-Fi as Yoru. Chromecast, Google TV and many Samsung, \
                     LG and Sony TVs work.",
                    cx,
                ),
            ],
            Some(Ok(told)) => told.tvs.iter().enumerate().map(|(at, tv)| self.row(at, tv, cx)).collect(),
        };
        let list = div().id("tvs").track_focus(&self.focus).flex().flex_col().gap(u(8.)).children(body);
        #[cfg(target_os = "macos")]
        let list = list.children(airplay.then(|| self.airplay(cx)));
        list
    }
}

impl Player {
    pub fn cast_to(&mut self, tv: &Tv, window: &mut Window, cx: &mut Context<Self>) {
        if self.cannot_cast(cx).is_some() {
            return;
        }
        self.core.update(cx, |core, cx| core.cast_to(tv, cx));
        self.focus.focus(window, cx);
        self.wake(cx);
    }

    fn on_core(
        &self,
        act: impl Fn(&mut super::core::Core, &mut Context<super::core::Core>) + 'static,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let core = self.core.downgrade();
        move |_, _, cx| {
            core.update(cx, |core, cx| act(core, cx)).ok();
        }
    }

    fn tv_keys(&self, tv: &Tv, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let core = self.core.read(cx);
        let facts = core.facts().clone();
        let plays = tv.phase != Phase::Paused;
        let (sign, words) = if plays { ("pause", "Pause") } else { ("play", "Play") };
        let ring = crate::parts::ring(&look);
        let main = div()
            .id("tv-play")
            .role(Role::Button)
            .aria_label(words)
            .track_focus(&self.keep.clone().tab_stop(true))
            .size(u(72.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(look.accent)
            .cursor_pointer()
            .hover(|it| it.bg(look.accent_hover))
            .focus_visible(move |it| it.shadow(ring))
            .on_click(cx.listener(|player, _, _, cx| player.play_pause(cx)))
            .child(icon(sign).size(u(32.)).text_color(look.on_accent))
            .test_support();
        let back = control("tv-back", "rotate-ccw", "Back 10 seconds")
            .inside("10")
            .on_click(cx.listener(|player, _, _, cx| player.step(-JUMP, cx)));
        let ahead = control("tv-ahead", "rotate-cw", "Forward 10 seconds")
            .inside("10")
            .on_click(cx.listener(|player, _, _, cx| player.step(JUMP, cx)));
        let previous = facts.previous.is_some().then(|| {
            control("tv-previous", "skip-back", "Previous episode")
                .on_click(cx.listener(|player, _, _, cx| player.previous(cx)))
        });
        let next = facts.next.is_some().then(|| {
            control("tv-next", "skip-forward", "Next episode")
                .on_click(cx.listener(|player, _, _, cx| player.next(By::Button, cx)))
        });
        let slot = |one: Option<AnyElement>| div().size(u(48.)).flex().items_center().justify_center().children(one);
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(u(8.))
            .child(slot(previous.map(IntoElement::into_any_element)))
            .child(slot(Some(back.into_any_element())))
            .child(main)
            .child(slot(Some(ahead.into_any_element())))
            .child(slot(next.map(IntoElement::into_any_element)))
            .into_any_element()
    }

    fn tv_time(&self, length: f64, seconds: f64, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        let time = |at: f64| div().flex_none().small_words().text_color(glass(0.8)).child(clock_time(at));
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(u(12.))
            .child(time(seconds))
            .child(
                div().flex_1().min_w_0().child(
                    slider("tv-time", "Time", seconds as f32, 0. ..=length as f32)
                        .step(1.)
                        .bare()
                        .over_picture()
                        .words(|at| clock_time(f64::from(at)).into())
                        .on_done(move |at, _, cx| {
                            view.update(cx, |player, cx| player.seek_to(f64::from(at), cx)).ok();
                        }),
                ),
            )
            .child(time(length))
            .into_any_element()
    }

    fn tv_sound(&self, volume: f64, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        div()
            .w_full()
            .max_w(u(260.))
            .flex()
            .items_center()
            .gap(u(12.))
            .child(icon("volume-2").size(u(20.)).flex_none().text_color(glass(0.8)))
            .child(
                div().flex_1().min_w_0().child(
                    slider("tv-volume", "TV volume", (volume * 100.) as f32, 0. ..=100.)
                        .step(2.)
                        .bare()
                        .over_picture()
                        .words(|value| format!("{}%", value.round()).into())
                        .on_done(move |value, _, cx| {
                            view.update(cx, |player, cx| player.set_volume(value / 100., false, cx)).ok();
                        }),
                ),
            )
            .into_any_element()
    }

    fn tv_buttons(&self, tv: &Tv, cx: &mut Context<Self>) -> AnyElement {
        let has_next = self.core.read(cx).facts().next.is_some();
        let here = button("play-here", "Play here instead")
            .tall()
            .on_click(self.on_core(|core, cx| core.play_here_from_tv(cx)));
        let row = div().pt(u(8.)).flex().flex_wrap().justify_center().gap(u(8.));
        let again = |words: String| button("tv-again", words).tall().main().focus(&self.keep);
        match tv.phase {
            Phase::Ended if has_next => row
                .child(
                    button("tv-next-up", "Next episode")
                        .tall()
                        .main()
                        .focus(&self.keep)
                        .on_click(cx.listener(|player, _, _, cx| player.next(By::Card, cx))),
                )
                .child(here),
            Phase::Ended | Phase::Left => row
                .child(
                    again(format!("Play on {} again", tv.name)).on_click(self.on_core(|core, cx| core.again_on_tv(cx))),
                )
                .child(here),
            Phase::Failed => {
                row.child(again("Try again".into()).on_click(self.on_core(|core, cx| core.again_on_tv(cx)))).child(here)
            }
            _ => row
                .child(here)
                .child(button("stop-tv", "Stop").tall().on_click(self.on_core(|core, cx| core.stop_tv(cx)))),
        }
        .into_any_element()
    }

    pub fn on_tv(&self, tv: &Tv, tall: f32, cx: &mut Context<Self>) -> AnyElement {
        let short = tall < ROOMY;
        let core = self.core.read(cx);
        let status = core.status();
        let facts = core.facts().clone();
        let words: SharedString = headline(tv).into();
        let (opens, over) = (tv.phase.opens(), tv.phase.over());
        let drives = !over && status.length > 0.;
        let line = match tv.phase {
            Phase::Failed if !tv.problem.is_empty() => Some(tv.problem.clone()),
            Phase::Left => Some("Your place is saved.".into()),
            _ if tv.original && !over => Some(ORIGINAL.into()),
            _ => None,
        };
        let mark = match opens {
            true => Some(spinner("tv-busy", 40., white()).into_any_element()),
            false => (!short).then(|| icon("tv").size(u(40.)).text_color(white()).into_any_element()),
        };
        self.card("on-tv", words.clone())
            .w(u(560.))
            .max_w_full()
            .gap(u(if short { 8. } else { 16. }))
            .children(mark)
            .child(
                div()
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(u(4.))
                    .child(div().section_words().child(words))
                    .when(!short, |it| {
                        it.child(div().strong_words().text_color(glass(0.9)).child(facts.title.clone()))
                            .child(div().body_words().text_color(glass(0.75)).child(facts.line.clone()))
                    }),
            )
            .children(line.map(|line| div().body_words().text_color(glass(0.75)).child(line)))
            .children(drives.then(|| self.tv_time(status.length, status.seconds, cx)))
            .children(drives.then(|| self.tv_keys(tv, cx)))
            .children((drives && tv.volume >= 0.).then(|| self.tv_sound(tv.volume, cx)))
            .child(self.tv_buttons(tv, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tv(phase: Phase) -> Tv {
        Tv { name: "Living room".into(), model: "Chromecast".into(), phase, ..Tv::default() }
    }

    #[test]
    fn the_list_says_what_a_tv_is_doing() {
        assert_eq!(about(&tv(Phase::Other)), "Chromecast");
        let busy = Tv { title: "Show".into(), episode: 3, ..tv(Phase::Playing) };
        assert_eq!(about(&busy), "Playing Show · Episode 3");
        assert_eq!(about(&Tv { original: true, ..tv(Phase::Other) }), "Chromecast, plays the original file");
        assert_eq!(about(&Tv { original: true, model: String::new(), ..tv(Phase::Other) }), "plays the original file");
    }

    #[test]
    fn the_card_names_the_tv_and_what_happens() {
        assert_eq!(headline(&tv(Phase::Connecting)), "Opening on Living room");
        assert_eq!(headline(&tv(Phase::Paused)), "Playing on Living room");
        assert_eq!(headline(&tv(Phase::Failed)), "Couldn't play on Living room");
    }
}
