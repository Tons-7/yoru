use gpui::{Context, Focusable as _, KeyDownEvent, Window};

use super::moves::{self, Step, Stop};
use super::sift::Line;
use super::{HEADING, Library, PICKING};
use crate::actions::{self, Show, Thing};
use crate::parts::{typing, walks_the_page};
use crate::server::library::Shelf;
use crate::server::shows::ListStatus;

impl Library {
    pub(super) fn first_stop(&self) -> Option<Stop> {
        let from = self.roll.at(self.roll.scrolled() + if self.roll.scrolled() > 1. { HEADING } else { 0. })?;
        let below = moves::first(&self.roll.lines[from..]);
        let place = below.map(|place| moves::Place { line: place.line + from, ..place });
        let place = place.or_else(|| moves::first(&self.roll.lines))?;
        moves::stop_at(&self.roll.lines, &self.ids, place)
    }

    fn page_lines(&self) -> usize {
        let line = if self.grid { self.tall(&Line::Covers { from: 0, to: 1 }) } else { super::ROW };
        ((self.roll.room() / line).floor() as usize).saturating_sub(usize::from(!self.grid)).max(1)
    }

    pub(super) fn bring(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.at.and_then(|at| moves::place_of(&self.roll.lines, &self.ids, at)) else { return };
        let head = if self.sectioned() && matches!(self.at, Some(Stop::Show(_))) { HEADING } else { 0. };
        let foot = self.below + if self.picked.on { PICKING } else { 0. };
        self.roll.bring(place.line, head, foot, cx.entity_id(), window, cx);
    }

    fn go(&mut self, step: Step, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.at.and_then(|at| moves::place_of(&self.roll.lines, &self.ids, at)) else {
            self.at = self.first_stop();
            return self.bring(window, cx);
        };
        let from = self.at;
        let to = moves::moved(&self.roll.lines, at, self.lane, step, self.page_lines());
        self.at = moves::stop_at(&self.roll.lines, &self.ids, to);
        if matches!(step, Step::Beside(_) | Step::First | Step::Last) {
            self.lane = to.lane;
        }
        if let (true, Some(Stop::Show(from)), Some(Stop::Show(to))) = (shift, from, self.at) {
            self.picked.stepped(&from, &to, &self.ids);
            self.rebuild(cx);
        }
        self.bring(window, cx);
    }

    fn at_head(&mut self, status: ListStatus, key: &str, cx: &mut Context<Self>) -> bool {
        let folded = self.folds.contains(&status);
        match key {
            "enter" | "space" => {}
            "left" if !folded => {}
            "right" if folded => {}
            _ => return false,
        }
        self.fold(status, cx);
        true
    }

    pub(super) fn clear_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.write_text("", window, cx);
        self.take(Shelf { text: String::new(), ..self.place.shelf.clone() }, cx);
        self.write_place(window, cx);
    }

    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.query.focus_handle(cx).is_focused(window);
        if cx.has_active_drag() {
            cx.stop_active_drag(window);
        } else if self.drop_pull(cx) {
        } else if self.picked.on {
            self.stop_picking(cx);
        } else if !self.place.shelf.text.is_empty() {
            self.clear_words(window, cx);
        } else if typing {
            self.focus.focus(window, cx);
        } else {
            return cx.propagate();
        }
        cx.notify();
    }

    pub(super) fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let main = held.secondary(cx) && !held.alt;
        if main && !held.shift && key == "f" {
            cx.stop_propagation();
            return self.query.update(cx, |query, cx| query.focus(window, cx));
        }
        if self.query.focus_handle(cx).is_focused(window) {
            if key == "down" && !held.modified() && !self.ids.is_empty() {
                cx.stop_propagation();
                self.focus.focus(window, cx);
                self.at = self.first_stop();
                cx.notify();
            }
            return;
        }
        let all = main && !held.shift && key == "a" && !self.ids.is_empty();
        if all || walks_the_page(&event.keystroke) && !typing(window) {
            self.focus.focus(window, cx);
        } else if !self.focus.is_focused(window) {
            return;
        }
        if self.at.is_none() {
            self.at = self.first_stop();
        }
        if let Some(Stop::Head(status)) = self.at
            && !held.modified()
            && self.at_head(status, key, cx)
        {
            return cx.stop_propagation();
        }
        let id = match self.at {
            Some(Stop::Show(id)) => Some(id),
            _ => None,
        };
        if self.picked.key(&event.keystroke, id.as_ref(), &self.ids) {
            self.rebuild(cx);
            return cx.stop_propagation();
        }
        let bare = !held.control && !held.platform && !held.alt;
        if let Some(step) = moves::step_of(key).filter(|_| bare) {
            self.go(step, held.shift, window, cx);
            cx.notify();
            return cx.stop_propagation();
        }
        let thing = match id.and_then(|id| self.show(id)) {
            _ if self.picked.on && !self.picked.keys.is_empty() => Thing::Shows(self.picked_shows()),
            Some(show) => Thing::Show(Show::from(show).spot("library")),
            None => return,
        };
        if actions::key(&thing, &event.keystroke, window, cx) {
            cx.stop_propagation();
            cx.notify();
        }
    }
}
