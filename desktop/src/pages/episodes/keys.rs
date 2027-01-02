use gpui::{Bounds, Context, KeyDownEvent, Window};

use super::Episodes;
use crate::actions;
use crate::parts::layers::At;
use crate::parts::rows::Stop;
use crate::rules::keys::as_labelled_here;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Beside(isize),
    Lines(isize),
    Page(isize),
    First,
    Last,
}

fn step(key: &str) -> Option<Step> {
    Some(match key {
        "left" => Step::Beside(-1),
        "right" => Step::Beside(1),
        "up" => Step::Lines(-1),
        "down" => Step::Lines(1),
        "pageup" => Step::Page(-1),
        "pagedown" => Step::Page(1),
        "home" => Step::First,
        "end" => Step::Last,
        _ => return None,
    })
}

fn next_stop(stops: &[Stop], now: Option<Stop>, ahead: bool) -> Option<Stop> {
    let at = now.and_then(|now| stops.iter().position(|stop| *stop == now));
    match (at, ahead) {
        (None, true) => stops.first().copied(),
        (None, false) => None,
        (Some(at), true) => Some(stops[(at + 1).min(stops.len() - 1)]),
        (Some(at), false) => at.checked_sub(1).map(|at| stops[at]),
    }
}

impl Episodes {
    fn here_now(&self) -> Option<usize> {
        let kept = self.at.and_then(|number| self.index_of(number)).filter(|at| self.grid.place(*at).is_some());
        let next = || self.told.next.and_then(|number| self.index_of(number));
        kept.or_else(next).or_else(|| (self.grid.count > self.grid.first()).then(|| self.grid.first()))
    }

    fn target(&self, step: Step, window: &Window) -> Option<usize> {
        let at = self.here_now()?;
        if self.at.and_then(|number| self.index_of(number)).is_none() {
            return Some(at);
        }
        let (top, bottom) = self.sight(window);
        let line = self.grid.step() * self.scale(window);
        let page = ((f32::from(bottom - top) / line - 2.).floor() as isize).max(1);
        Some(match step {
            Step::Beside(by) => self.grid.beside(at, by),
            Step::Lines(by) => self.grid.lines_away(at, by),
            Step::Page(by) => self.grid.lines_away(at, by * page),
            Step::First => self.grid.first(),
            Step::Last => self.grid.count.saturating_sub(1),
        })
    }

    fn go(&mut self, step: Step, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(to) = self.target(step, window) else { return };
        let Some(&number) = self.told.numbers.get(to) else { return };
        if shift && !self.beside {
            if !self.picks.on {
                let from = self.at.filter(|at| self.is_out(*at));
                self.start(from, window, cx);
            }
            let (before, field) = (self.picks.picked.contains(&number), &self.told.field);
            if field.listed.contains(&number) {
                self.picks.tap(number, true, field);
                if before && !self.picks.picked.contains(&number) {
                    self.picks.tap(number, false, field);
                }
            }
        }
        (self.at, self.stop) = (Some(number), None);
        if let Some(at) = self.index_of(number) {
            self.reach_row(at, false, window, cx);
        }
        cx.notify();
    }

    fn asked_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(asked) = &mut self.asked else { return false };
        match key {
            "left" => asked.yes_first = false,
            "right" => asked.yes_first = true,
            "enter" | "space" if asked.yes_first => self.yes(window, cx),
            "enter" | "space" => self.asked = None,
            _ => return false,
        }
        true
    }

    fn enter(&mut self, number: i64, window: &mut Window, cx: &mut Context<Self>) {
        match self.stop {
            Some(Stop::Unveil) => self.unveil(number, cx),
            Some(Stop::Tick) => self.tick(number, window, cx),
            Some(Stop::Download) => self.get(number, cx),
            Some(Stop::More) => self.open_menu(number, window, cx),
            None if self.picks.on => self.tap(number, false, window, cx),
            None if self.is_out(number) => self.start_playing(number, window, cx),
            None => {}
        }
    }

    fn open_menu(&mut self, number: i64, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = self.row_bounds(number, window).unwrap_or_else(Bounds::default);
        self.menu(number, At::UnderRight(bounds), window, cx);
    }

    pub(super) fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (as_labelled_here(&event.keystroke.key), event.keystroke.modifiers);
        let main = held.secondary(cx) && !held.alt;
        if main && key == "f" {
            cx.stop_propagation();
            return self.find(window, cx);
        }
        let typing = self.search.read(cx).presentation().focus_handle().is_focused(window);
        if typing && key == "down" && !held.modified() && self.grid.count > 0 {
            cx.stop_propagation();
            self.search_now(window, cx);
            self.at = self.told.sought.or_else(|| self.told.numbers.get(self.grid.first()).copied());
            self.focus.focus(window, cx);
            return cx.notify();
        }
        if !self.focus.is_focused(window) || held.alt || self.grid.count == 0 {
            return;
        }
        let bare = !main && !held.control && !held.platform;
        if bare && self.asked_key(key, window, cx) {
            cx.stop_propagation();
            return cx.notify();
        }
        let Some(number) = self.here_now().and_then(|at| self.told.numbers.get(at).copied()) else { return };
        let picking = self.picks.on;
        let buttons = self.grid.columns == 1 && !picking && !held.shift;
        match key {
            "a" if main && !self.beside => self.pick_all(window, cx),
            "left" | "right" if bare && buttons => {
                self.at = Some(number);
                self.stop = next_stop(&self.stops_of(number, cx), self.stop, key == "right");
            }
            _ if bare && step(key).is_some() => {
                if let Some(step) = step(key) {
                    self.go(step, held.shift, window, cx);
                }
            }
            "enter" if bare => self.enter(number, window, cx),
            "space" if bare && !picking && self.stop.is_some() => self.enter(number, window, cx),
            "space" if bare && !self.beside => self.tap(number, false, window, cx),
            "w" if bare && !held.shift && picking => self.mark_picked(window, cx),
            "u" if bare && !held.shift && picking => self.line_up_picked(window, cx),
            "d" if bare && held.shift && picking => self.get_picked(window, cx),
            "w" if bare && !held.shift => self.tick(number, window, cx),
            "u" if bare && !held.shift => self.turn_line_up(number, cx),
            "d" if bare && held.shift => self.get(number, cx),
            "menu" => self.open_menu(number, window, cx),
            "f10" if held.shift => self.open_menu(number, window, cx),
            "i" if bare && !held.shift && !self.beside && !picking => {
                let Some(thing) = self.thing(number, cx) else { return };
                let at = self.row_bounds(number, window).map(At::UnderRight);
                actions::info_card(&thing, at, window, cx);
            }
            "k" | "c" | "delete" if !self.beside && !picking => {
                let thing = self.thing(number, cx);
                if !thing.is_some_and(|thing| actions::key(&thing, &event.keystroke, window, cx)) {
                    return;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn turn_line_up(&mut self, number: i64, cx: &mut Context<Self>) {
        use crate::rules::episodes::Act;
        let wanted = self.row_of(number, cx, |row, _| {
            let choice = row.choices.iter().find(|choice| matches!(choice.act, Act::LineUp(_)) && choice.enabled);
            choice.map(|choice| choice.act == Act::LineUp(true))
        });
        match wanted.flatten() {
            Some(true) => self.line_up(number, cx),
            Some(false) => super::doing::take_out(self.show, number, cx),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_walks_the_buttons_of_a_row_and_left_comes_back() {
        let stops = [Stop::Tick, Stop::Download, Stop::More];
        assert_eq!(next_stop(&stops, None, true), Some(Stop::Tick));
        assert_eq!(next_stop(&stops, Some(Stop::Download), true), Some(Stop::More));
        assert_eq!(next_stop(&stops, Some(Stop::More), true), Some(Stop::More));
        assert_eq!(next_stop(&stops, Some(Stop::Tick), false), None);
        assert_eq!(next_stop(&[], None, true), None);
        assert_eq!(next_stop(&[Stop::Tick], Some(Stop::Download), true), Some(Stop::Tick));
    }

    #[test]
    fn letters_are_not_steps() {
        assert_eq!((step("down"), step("end"), step("w")), (Some(Step::Lines(1)), Some(Step::Last), None));
    }
}
