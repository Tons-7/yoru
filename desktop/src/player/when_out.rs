use gpui::prelude::*;
use gpui::{AnyElement, Context, Role, SharedString, div};
use gpui_kit::TestSupportExt as _;

use super::Player;
use super::bits::glass;
use super::ending::Sent;
use crate::actions::remember_alert;
use crate::look::{Words, u};
use crate::nav;
use crate::parts::button::button;
use crate::server::live::{Stale, Topic};
use crate::server::shows::ListStatus;
use crate::state::fetching::ShowPage;
use crate::state::places::{Place, Settings, Tab};
use crate::state::store::{self, Change};

const DROPPED: &str =
    "This show is on your Dropped list, so Yoru doesn't download it by itself. Move it to another list first.";
const ALERTS_ON: &str = "Alerts are on for this show.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Waiting {
    pub episode: i64,
    pub alerting: bool,
    pub wanted: bool,
    pub instead: i64,
    pub alerts_off: bool,
    pub dropped: bool,
    pub told: bool,
}

impl Waiting {
    pub fn done(&self) -> Option<String> {
        if !self.wanted {
            return self.told.then(|| "You get an alert when it is out.".into());
        }
        let instead = if self.instead > 0 { format!(" instead of episode {}", self.instead) } else { String::new() };
        let alert = if self.alerts_off || !self.alerting { "" } else { ", and you get an alert" };
        Some(format!("Episode {} downloads when it is out{instead}{alert}.", self.episode))
    }
}

impl Player {
    fn not_out_yet(&self, cx: &Context<Self>) -> Option<(i64, Waiting)> {
        let core = self.core.read(cx);
        let place = core.place().filter(|place| place.show > 0)?;
        let page = store::known(&ShowPage(place.show), cx);
        let follow = page.as_ref().map(|page| page.notify.clone()).unwrap_or_default();
        let told = self.answers.alert == Sent::Done;
        let waiting = Waiting {
            episode: place.episode,
            alerting: follow.on || core.facts().alerting || told,
            wanted: self.answers.want == Sent::Done || follow.wanted == place.episode,
            instead: self.answers.instead,
            alerts_off: core.prefs(cx).is_some_and(|prefs| prefs.word("notify.enabled") == "false"),
            dropped: page.is_some_and(|page| page.list_status == Some(ListStatus::Dropped)),
            told,
        };
        Some((place.show, waiting))
    }

    pub fn asks_when_out(&self, cx: &Context<Self>) -> bool {
        self.not_out_yet(cx)
            .is_some_and(|(_, waiting)| waiting.done().is_none() && !(waiting.alerts_off && waiting.dropped))
    }

    pub fn when_out(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (show, waiting) = self.not_out_yet(cx)?;
        let line = |words: SharedString| div().body_words().text_color(glass(0.8)).child(words);
        if let Some(words) = waiting.done() {
            let words = SharedString::from(words);
            return Some(
                line(words.clone())
                    .id("when-out")
                    .role(Role::Status)
                    .aria_label(words)
                    .test_support()
                    .into_any_element(),
            );
        }
        let busy = self.answers.alert == Sent::Going || self.answers.want == Sent::Going;
        let quiet_alert = waiting.alerting && !waiting.alerts_off;
        let leads = quiet_alert || waiting.alerts_off;
        let tell = if waiting.alerts_off {
            button("alerts-off", "Alerts are off: turn them on").tall().on_click(|_, window, cx| {
                let settings = Settings { tab: Some(Tab::Notifications), ..Settings::default() };
                nav::open(Place::Settings(settings), window, cx);
            })
        } else {
            button("tell-me", "Tell me when it's out")
                .icon("bell")
                .main()
                .tall()
                .focus(&self.keep)
                .busy(self.answers.alert == Sent::Going)
                .off(busy.then(SharedString::default))
                .on_click(cx.listener(move |player, _, _, cx| player.alert(show, cx)))
        };
        let want = button("want", "Download it when it's out")
            .icon("download")
            .tall()
            .busy(self.answers.want == Sent::Going)
            .off(busy.then(SharedString::default))
            .on_click(cx.listener(move |player, _, _, cx| player.want(show, waiting.episode, cx)));
        let want = if leads { want.main().focus(&self.keep) } else { want };
        let refused = self.answers.words.clone().filter(|words| !waiting.dropped || words != DROPPED);
        Some(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(u(8.))
                .when(quiet_alert, |all| all.child(line(ALERTS_ON.into())))
                .when(waiting.dropped, |all| all.child(line(DROPPED.into())))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(u(8.))
                        .children((!quiet_alert).then_some(tell))
                        .children((!waiting.dropped).then_some(want)),
                )
                .children(refused.map(line))
                .into_any_element(),
        )
    }

    fn want(&mut self, show: i64, episode: i64, cx: &mut Context<Self>) {
        self.answer(|answers| (answers.want, answers.words) = (Sent::Going, None), cx);
        crate::actions::keep_listed(show, cx);
        let (good, bad) = (cx.weak_entity(), cx.weak_entity());
        Change::new(move |yoru| yoru.want_episode(show, episode))
            .makes_old(Stale::show(show, &[Topic::Show, Topic::Alert]))
            .then(move |follow, cx| {
                remember_alert(show, Some(follow), cx);
                let (taken, instead) = (follow.wanted == episode, follow.instead);
                let keep = |player: &mut Self, cx: &mut Context<Self>| {
                    player.answer(
                        |answers| {
                            answers.want = if taken { Sent::Done } else { Sent::No };
                            answers.instead = instead;
                            answers.words = (!taken).then(|| DROPPED.into());
                        },
                        cx,
                    );
                };
                good.update(cx, keep).ok();
            })
            .otherwise(move |fault, cx| {
                let words = fault.words.clone().into();
                let back = |answers: &mut super::ending::Answers| {
                    (answers.want, answers.words) = (Sent::No, Some(words));
                };
                bad.update(cx, |player, cx| player.answer(back, cx)).ok();
            })
            .send(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_what_happens_when_the_episode_is_out() {
        let nothing = Waiting { episode: 8, alerting: true, ..Waiting::default() };
        assert_eq!(nothing.done(), None);
        let told = Waiting { told: true, ..nothing };
        assert_eq!(told.done().unwrap(), "You get an alert when it is out.");
        let wanted = Waiting { wanted: true, ..told };
        assert_eq!(wanted.done().unwrap(), "Episode 8 downloads when it is out, and you get an alert.");
        let silent = Waiting { alerts_off: true, instead: 7, ..wanted };
        assert_eq!(silent.done().unwrap(), "Episode 8 downloads when it is out instead of episode 7.");
        assert_eq!(Waiting { alerting: false, ..wanted }.done().unwrap(), "Episode 8 downloads when it is out.");
    }
}
