use std::collections::BTreeSet;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, Subscription, Window, div};

use super::act;
use super::bits::{Below, answer, ear, gone, item, silent, small, stack, told};
use super::facts::Ground;
use super::own;
use crate::actions::{Choose, Show, choose_release};
use crate::look::u;
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::settle::{Beneath as _, under};
use crate::rules::activity::size;
use crate::server::downloads::{TakeRelease, Taken};
use crate::server::library::Pick;
use crate::server::live::Stale;
use crate::server::schedule::Preview;
use crate::server::settings::Prefs;
use crate::state::store::Change;

const ID: &str = "auto-download-preview";
const RULES: [&str; 3] = ["quality.", "release.", "autodownload."];

type Rules = Vec<(String, String)>;

fn preview_words(row: &Preview) -> String {
    let Preview { release, reason, .. } = row;
    match row.state.as_str() {
        "download" => format!("Would download {release} · {}", size(row.size)),
        "wait" => format!("Would hold it: {reason}. Best so far: {release}"),
        "blocked" => format!("Left for you to choose: {reason}"),
        "none" => format!("Nothing to take: {reason}"),
        "have" => "Already downloaded".into(),
        "queued" => "In the download queue".into(),
        "taken" => "Found before but not downloaded, and auto-download takes an episode once. \
             Choose a release to get it."
            .into(),
        "skipped" => "Skipped: filler or a recap".into(),
        _ => "Up to date: nothing new has aired".into(),
    }
}

fn can_choose(row: &Preview) -> bool {
    row.episode != 0 && !matches!(row.state.as_str(), "have" | "current")
}

fn title_words(row: &Preview) -> String {
    if row.episode == 0 { row.title.clone() } else { format!("{} · Episode {}", row.title, row.episode) }
}

fn rules_of(prefs: Option<&Prefs>) -> Rules {
    let all = prefs.into_iter().flat_map(|prefs| &prefs.effective);
    let ours = all.filter(|(key, _)| RULES.iter().any(|start| key.starts_with(start)));
    ours.map(|(key, value)| (key.clone(), value.clone())).collect()
}

pub struct Trial {
    ground: Entity<Ground>,
    rows: Option<Vec<Preview>>,
    asked: Rules,
    queued: BTreeSet<(i64, i64)>,
    _ear: Subscription,
}

impl Trial {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        let _ear = ear(ground, cx);
        Self { ground: ground.clone(), rows: None, asked: Vec::new(), queued: BTreeSet::new(), _ear }
    }

    fn rules(&self, cx: &App) -> Rules {
        rules_of(self.ground.read(cx).prefs.data(cx).as_deref())
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        self.asked = self.rules(cx);
        let view = cx.weak_entity();
        let took = move |got: &Vec<Preview>, cx: &mut App| {
            let got = got.clone();
            let _ = view.update(cx, |trial, cx| {
                trial.rows = Some(got);
                trial.queued.clear();
                cx.notify();
            });
        };
        act::ask_yoru(ID, |yoru| yoru.preview_downloads(), took, cx);
    }

    pub fn run_button(trial: &Entity<Self>, cx: &App) -> AnyElement {
        let busy = own::busy(ID, cx);
        let words = match (busy, &trial.read(cx).rows) {
            (true, _) => "Searching…",
            (_, Some(_)) => "Preview again",
            _ => "Preview",
        };
        let trial = trial.clone();
        let run = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| trial.update(cx, |trial, cx| trial.ask(cx));
        button("preview-run", words).busy(busy).off(gone(cx)).on_click(run).into_any_element()
    }

    fn choose(&self, row: &Preview, window: &mut Window, cx: &mut Context<Self>) {
        let (show, episode) = (row.anime_id, row.episode);
        let whole = Show { id: show, title: row.title.clone(), ..Show::default() };
        let view = cx.weak_entity();
        let took = move |hash: &str, title: &str, _: &mut Window, cx: &mut App| {
            let take = TakeRelease::of(Pick { anime_id: show, episode }, hash, title);
            let change = Change::new(move |yoru| yoru.download_release(&take));
            let view = view.clone();
            let done = move |_: &Taken, cx: &mut App| {
                let _ = view.update(cx, |trial, cx| {
                    trial.queued.insert((show, episode));
                    cx.notify();
                });
            };
            act::send(ID, change.makes_old(Stale::after_download_change()), done, cx);
        };
        choose_release(Choose::download(&whole, episode, 0).on_pick(took), window, cx);
    }
}

impl Below for Trial {
    fn empty(&self, cx: &App) -> bool {
        self.rows.is_none() && silent(ID, cx)
    }
}

impl Render for Trial {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (busy, off) = (own::busy(ID, cx), gone(cx));
        let rows = self.rows.as_deref().unwrap_or_default();
        let old = self.rows.is_some() && !busy && self.asked != self.rules(cx);
        let nothing = self.rows.as_ref().is_some_and(Vec::is_empty);
        let made: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let queued = self.queued.contains(&(row.anime_id, row.episode));
                let chosen = row.clone();
                item(("preview", at), title_words(row), preview_words(row), cx)
                    .when(queued, |all| all.child(small("Queued", cx)))
                    .when(can_choose(row) && !queued, |all| {
                        all.child(
                            button(("choose-release", at), "Choose release")
                                .name(format!("Choose release for {}", title_words(row)))
                                .off(off.clone())
                                .on_click(cx.listener(move |trial, _, window, cx| trial.choose(&chosen, window, cx))),
                        )
                    })
            })
            .collect();
        let changed = "The rules changed since this preview. Preview again to see what they do.";
        let above = if old || nothing { 8. } else { 0. };
        stack()
            .when(old, |all| all.child(told("preview-old", Tone::Wait, changed, cx)))
            .when(nothing, |all| all.child(small("No show has auto-download on.", cx)))
            .beneath(under("answer", above, answer(ID, cx)))
            .when(!made.is_empty(), |all| all.child(div().w_full().pt(u(above)).children(made)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: &str, episode: i64) -> Preview {
        Preview {
            title: "Frieren".into(),
            episode,
            state: state.into(),
            release: "[Group] Frieren - 12".into(),
            reason: "too large".into(),
            size: 1 << 30,
            ..Preview::default()
        }
    }

    #[test]
    fn every_state_is_said() {
        assert_eq!(preview_words(&row("download", 12)), "Would download [Group] Frieren - 12 · 1.0 GB");
        assert_eq!(preview_words(&row("wait", 12)), "Would hold it: too large. Best so far: [Group] Frieren - 12");
        assert_eq!(preview_words(&row("blocked", 12)), "Left for you to choose: too large");
        assert_eq!(preview_words(&row("something new", 12)), "Up to date: nothing new has aired");
    }

    #[test]
    fn a_release_is_chosen_only_for_an_episode_that_is_missing() {
        assert!(can_choose(&row("blocked", 12)) && can_choose(&row("taken", 12)));
        assert!(!can_choose(&row("have", 12)) && !can_choose(&row("current", 12)) && !can_choose(&row("none", 0)));
        assert_eq!(title_words(&row("have", 12)), "Frieren · Episode 12");
        assert_eq!(title_words(&row("current", 0)), "Frieren");
    }

    #[test]
    fn only_the_rules_of_picking_make_a_preview_old() {
        let set = [("quality.prefer", "1080p"), ("display.theme", "moon"), ("autodownload.wait_hours", "0")];
        let effective = set.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect();
        let prefs = Prefs { effective, ..Prefs::default() };
        let keys: Vec<_> = rules_of(Some(&prefs)).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["autodownload.wait_hours", "quality.prefer"]);
    }
}
