use gpui::{App, Context, Focusable as _, KeyDownEvent, Window};

use super::History;
use super::lay::{Group, Line, Stop, episodes_of};
use crate::actions::{self, Episode, Thing};
use crate::nav;
use crate::parts::layers::{self, Question};
use crate::parts::{typing, walks_the_page};
use crate::server::library::{Forget, Page as Paged, Watched};
use crate::server::live::{Stale, Topic};
use crate::state::fetching::HistoryPage;
use crate::state::places::{Place, Watch};
use crate::state::store::Change;

pub fn thing_of(entry: &Watched) -> Thing {
    let watched = entry.progress >= entry.episode;
    Thing::from(Episode { watched, ..Episode::seen(entry) })
}

fn clear(cx: &mut App) {
    let old = [Topic::History, Topic::Stats, Topic::Continue, Topic::UpNext, Topic::Episodes, Topic::Show];
    Change::new(|yoru| yoru.forget_history(Forget::Everything))
        .show::<HistoryPage>(|_, page: &mut Paged<Watched>| *page = Paged::default())
        .makes_old(Stale::of(&old))
        .makes_old(Stale::after_list_change())
        .failing("Couldn't clear it")
        .send(cx);
}

pub fn ask_to_clear(total: i64, window: &mut Window, cx: &mut App) {
    let question = Question {
        title: "Clear all watch history?".into(),
        words: format!(
            "{} will be removed from History, with the place you stopped in each.\n\n\
             Your list progress here, on AniList and on MyAnimeList stays, and so does your watch time.\n\n\
             Finished episodes, genres, studios and seasons in Statistics start over.",
            episodes_of(total)
        )
        .into(),
        yes: "Clear history".into(),
        no: "Keep history".into(),
        red: true,
    };
    layers::ask(question, |_, cx| clear(cx), window, cx);
}

impl History {
    fn stops(&self) -> Vec<usize> {
        let lines = self.roll.lines.iter().enumerate();
        lines.filter(|(_, line)| line.stop().is_some()).map(|(at, _)| at).collect()
    }

    pub(super) fn first_stop(&self) -> Option<Stop> {
        let from = self.roll.at(self.roll.scrolled())?;
        self.roll.lines[from..].iter().find_map(Line::stop)
    }

    fn go(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let stops = self.stops();
        let Some(last) = stops.len().checked_sub(1) else { return false };
        let now = self.at.as_ref().and_then(|at| self.place_of(at));
        let now = now.and_then(|line| stops.iter().position(|stop| *stop == line)).unwrap_or(0);
        let page = ((self.roll.room() / super::lay::SHOW).floor() as usize).max(2) - 1;
        let to = match key {
            "up" => now.saturating_sub(1),
            "down" => (now + 1).min(last),
            "pageup" => now.saturating_sub(page),
            "pagedown" => (now + page).min(last),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        let line = stops[to];
        self.at = self.roll.lines[line].stop();
        let head = if to == 0 { super::lay::HEAD } else { 0. };
        self.roll.bring(line, head, self.below, cx.entity_id(), window, cx);
        true
    }

    fn here(&self) -> Option<&Line> {
        self.roll.lines.get(self.place_of(self.at.as_ref()?)?)
    }

    pub(super) fn play(&self, group: &Group, window: &mut Window, cx: &mut Context<Self>) {
        let episode = group.play.as_ref().map_or(group.latest.episode, |(episode, _)| *episode);
        nav::play(Watch::new(group.latest.anime_id, episode), window, cx);
    }

    fn enter(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.here().cloned() {
            Some(Line::Show(group)) => match key {
                "enter" | "space" if group.opens() => self.turn_open(&group.key, cx),
                "enter" | "space" => {
                    nav::open(Place::Show(group.latest.anime_id), window, cx);
                }
                "right" if group.opens() && !group.open => self.turn_open(&group.key, cx),
                "left" if group.open => self.turn_open(&group.key, cx),
                "p" => self.play(&group, window, cx),
                _ => return false,
            },
            Some(Line::Episode { of, .. }) if key == "left" => self.at = Some(Stop::Show(of)),
            _ => return false,
        }
        true
    }

    pub(super) fn clear_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.write_text("", window, cx);
        self.typed(window, cx);
    }

    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.text.is_empty() {
            self.clear_words(window, cx);
        } else if self.query.focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
        } else {
            return cx.propagate();
        }
        cx.notify();
    }

    pub(super) fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        if held.secondary(cx) && !held.alt && !held.shift && key == "f" {
            cx.stop_propagation();
            return self.query.update(cx, |query, cx| query.focus(window, cx));
        }
        if self.query.focus_handle(cx).is_focused(window) {
            if key == "down" && !held.modified() && !self.roll.lines.is_empty() {
                cx.stop_propagation();
                self.focus.focus(window, cx);
                self.at = self.first_stop();
                cx.notify();
            }
            return;
        }
        if !self.focus.is_focused(window) {
            if !walks_the_page(&event.keystroke) || typing(window) {
                return;
            }
            self.focus.focus(window, cx);
        }
        if self.at.is_none() {
            self.at = self.first_stop();
        }
        if !held.modified() && (self.enter(key, window, cx) || self.go(key, window, cx)) {
            cx.stop_propagation();
            return cx.notify();
        }
        let thing = match self.here() {
            Some(Line::Show(group)) => thing_of(&group.latest),
            Some(Line::Episode { own, .. }) => thing_of(own),
            _ => return,
        };
        if actions::key(&thing, &event.keystroke, window, cx) {
            cx.stop_propagation();
            cx.notify();
        }
    }
}
