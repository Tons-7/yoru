use gpui::{App, ClickEvent, Context, Focusable as _, KeyDownEvent, Window};

use super::board::{Body, Line};
use super::face::{self, Press};
use super::row::{lane_id, pick_keys, show_of};
use super::{Downloads, acts, log};
use crate::actions::{self, Action, Loaded, Thing};
use crate::nav;
use crate::pages::episodes::reveal;
use crate::parts::layers::At;
use crate::parts::{typing, walks_the_page};
use crate::rules::downloads::{Act, Moment, Place as Spot};
use crate::rules::keys::as_labelled_here;
use crate::server::downloads::{Later, Shift};
use crate::state::places::{Place, Watch};

const BAR_ROOM: f32 = 112.;
const ABOVE_PICK: f32 = 140.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    By(isize),
    Page(isize),
    First,
    Last,
}

fn ends(from: &[String], on: &[String], down: bool) -> Option<(String, String)> {
    let (from, on) = if down { (from.first(), on.last()) } else { (from.last(), on.first()) };
    on.map(|on| (from.unwrap_or(on).clone(), on.clone()))
}

pub fn step(key: &str) -> Option<Step> {
    Some(match key {
        "up" => Step::By(-1),
        "down" => Step::By(1),
        "pageup" => Step::Page(-1),
        "pagedown" => Step::Page(1),
        "home" => Step::First,
        "end" => Step::Last,
        _ => return None,
    })
}

pub fn stepped(at: Option<usize>, count: usize, step: Step, page: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(at) = at else { return Some(if step == Step::Last { last } else { 0 }) };
    let by = |by: isize| at.saturating_add_signed(by).min(last);
    Some(match step {
        Step::By(steps) => by(steps),
        Step::Page(pages) => by(pages * page.max(1) as isize),
        Step::First => 0,
        Step::Last => last,
    })
}

pub fn next_stop(now: Option<usize>, count: usize, ahead: bool) -> Option<usize> {
    match (now, ahead) {
        (_, _) if count == 0 => None,
        (None, true) => Some(0),
        (None, false) => None,
        (Some(at), true) => Some((at + 1).min(count - 1)),
        (Some(at), false) => at.checked_sub(1),
    }
}

pub fn with_plan(press: Press, later: &Later, at: At, window: &mut Window, cx: &mut App) {
    match press {
        Press::StartPlan => actions::start_plan(later, cx),
        Press::ChangePlan => actions::plan_panel(later.into(), at, None, window, cx),
        Press::DropPlan => actions::drop_plan(later, cx),
        _ => {}
    }
}

fn shift_of(key: &str) -> Option<Shift> {
    Some(match key {
        "up" => Shift::Up,
        "down" => Shift::Down,
        "home" => Shift::Top,
        "end" => Shift::Bottom,
        _ => return None,
    })
}

impl Downloads {
    fn stops(&self) -> Vec<String> {
        let lines = self.columns.iter().flat_map(|column| &column.lines);
        lines.filter(|line| line.stops()).map(|line| line.key.clone()).collect()
    }

    pub(super) fn first_stop(&self) -> Option<String> {
        self.stops().into_iter().next()
    }

    pub(super) fn pickable(&self) -> Vec<String> {
        let lines = self.columns.iter().flat_map(|column| &column.lines);
        let mut seen = std::collections::BTreeSet::new();
        lines.filter(|line| line.gone.is_empty()).flat_map(pick_keys).filter(|key| seen.insert(key.clone())).collect()
    }

    pub(super) fn line_at(&self, key: &str) -> Option<Line> {
        let (column, at) = self.find(key)?;
        self.columns[column].lines.get(at).cloned()
    }

    pub(super) fn thing_at(&self, key: &str, cx: &mut Context<Self>) -> Option<Thing> {
        let (column, at) = self.find(key)?;
        let own = &self.columns[column];
        let (line, face) = (own.lines.get(at)?, own.faces.get(at)?);
        let mut thing = face::thing(line, &face.card)?;
        if let Thing::Download(it) = &mut thing {
            let (picks, page) = (pick_keys(line), cx.weak_entity());
            if !picks.is_empty() {
                it.select = Some(std::rc::Rc::new(move |_, cx| {
                    let picks = picks.clone();
                    page.update(cx, |page, cx| page.start_picking(&picks, cx)).ok();
                }));
            }
            if self.side.is_some() {
                let (page, rows, title) = (cx.weak_entity(), it.rows(), it.show().title);
                it.other = Some(std::rc::Rc::new(move |act, _, cx| {
                    let run = |page: &mut Self, cx: &mut Context<Self>| match act {
                        Act::SaveHere => page.save_rows(&rows, &title, cx),
                        _ => page.turn_to(true, cx),
                    };
                    page.update(cx, run).ok();
                }));
            }
            let (page, show, number) = (cx.weak_entity(), show_of(line), it.episode());
            let number = it.card.look.as_ref().map(|look| look.number).or(number);
            if let Some(number) = number {
                it.reveal = Some(std::rc::Rc::new(move |on, _, cx| {
                    reveal(show, number, on, cx);
                    page.update(cx, |page, cx| page.rebuild(cx)).ok();
                }));
            }
        }
        Some(thing)
    }

    fn page_size(&self) -> usize {
        self.space.map_or(5, |(space, _)| (((space.height - 260.) / 96.).floor() as usize).max(1))
    }

    fn reach(&self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((column, at)) = self.find(key) else { return };
        let own = &self.columns[column];
        let Some((top, bottom)) = own.edges(at) else { return };
        let (from, tall) = (own.scrolled(), f32::from(own.scroll.base_handle().bounds().size.height));
        let above = if at <= 2 { 0. } else { (top - 48.).max(0.) };
        let covered = self.below * f32::from(window.rem_size()) / 16.;
        let under = if self.picked.on { BAR_ROOM } else { 24. + covered };
        if top - 48. < from {
            own.glide.go(-above, cx.entity_id(), window, cx);
        } else if bottom + under > from + tall && tall > 0. {
            own.glide.go(-(bottom + under - tall), cx.entity_id(), window, cx);
        }
    }

    fn to_first_pick(&self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.columns.iter().find_map(|own| {
            let at = own.lines.iter().position(|line| line.gone.is_empty() && !pick_keys(line).is_empty())?;
            Some((own, own.edges(at)?))
        });
        let Some((own, (top, bottom))) = first else { return };
        let (from, tall) = (own.scrolled(), f32::from(own.scroll.base_handle().bounds().size.height));
        if top < from || bottom + BAR_ROOM > from + tall {
            own.glide.go(-(top - ABOVE_PICK).max(0.), cx.entity_id(), window, cx);
        }
    }

    pub(super) fn keep_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.seek) {
            self.to_first_pick(window, cx);
        }
        let Some(key) = self.at.clone() else { return };
        let stops = self.stops();
        match stops.iter().position(|own| *own == key) {
            Some(at) => self.at_place = at,
            None => {
                self.at_place = self.at_place.min(stops.len().saturating_sub(1));
                self.at = stops.get(self.at_place).cloned();
                self.stop = None;
            }
        }
        if std::mem::take(&mut self.follow)
            && let Some(key) = self.at.clone()
        {
            self.reach(&key, window, cx);
        }
    }

    fn go(&mut self, step: Step, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        let stops = self.stops();
        let now = self.at.as_ref().and_then(|key| stops.iter().position(|own| own == key));
        let Some(to) = stepped(now, stops.len(), step, self.page_size()) else { return };
        let picks = |page: &Self, key: &str| page.line_at(key).map(|line| pick_keys(&line)).unwrap_or_default();
        if shift && let Some(from) = now {
            let shown = self.pickable();
            if let Some((from, on)) = ends(&picks(self, &stops[from]), &picks(self, &stops[to]), to >= from) {
                let was = self.picked.on;
                self.picked.stepped(&from, &on, &shown);
                if !was {
                    self.rebuild(cx);
                }
            }
        }
        (self.at, self.at_place, self.stop) = (Some(stops[to].clone()), to, None);
        self.reach(&stops[to], window, cx);
    }

    fn walk(&mut self, ahead: bool, cx: &mut Context<Self>) {
        let Some((column, at)) = self.at.as_ref().and_then(|key| self.find(key)) else { return };
        let own = &self.columns[column];
        let count = match (own.lines.get(at), own.faces.get(at)) {
            (Some(line), Some(face)) => face::taps(line, &face.card, self.list_width(column), cx).len(),
            _ => 0,
        };
        self.stop = next_stop(self.stop, count, ahead);
    }

    pub(super) fn say(&mut self, moment: Moment, dragged: &str, over: &str, cx: &mut Context<Self>) {
        self.spoken = self.lane.spoken(moment, dragged, over).into();
        cx.notify();
    }

    pub(super) fn dropped(&mut self, dragged: &str, over: &str, cx: &mut Context<Self>) {
        self.over = None;
        let Some(drop) = self.lane.drop(dragged, over) else {
            return self.say(Moment::Cancelled, dragged, dragged, cx);
        };
        self.say(Moment::PutDown, dragged, over, cx);
        acts::arrange(&drop.from, drop.shift, Some(drop.target), drop.order, cx);
        self.rebuild(cx);
    }

    fn move_line(&mut self, key: &str, shift: Shift, cx: &mut Context<Self>) -> bool {
        let Some(line) = self.line_at(key) else { return false };
        if lane_id(&line).is_none() || matches!(line.body, Body::Run(..)) {
            return false;
        }
        let Some(wish) = line.item().and_then(|item| item.wish()).cloned() else { return false };
        if shift != Shift::Top && !self.words.trim().is_empty() && shift != Shift::Bottom {
            return true;
        }
        let from = Spot { anime_id: wish.anime_id, ep_key: wish.ep_key.clone() };
        let order = match shift {
            Shift::Top => {
                let ids: Vec<String> = self.line.iter().filter_map(|item| item.line_id()).collect();
                let own = crate::rules::downloads::line_id(&wish);
                let rest = ids.iter().filter(|id| **id != own).cloned();
                (ids.first() != Some(&own)).then(|| std::iter::once(own.clone()).chain(rest).collect())
            }
            _ => self.lane.step(wish.anime_id, &wish.ep_key, shift),
        };
        let Some(order) = order else { return true };
        let own = crate::rules::downloads::line_id(&wish);
        let place = order.iter().position(|id| *id == own).map_or(0, |at| at + 1);
        self.spoken = format!(
            "{} episode {}, now {} in line.",
            wish.title,
            wish.episode,
            crate::rules::activity::place_word(place)
        )
        .into();
        acts::arrange(&from, shift, None, order, cx);
        self.follow = true;
        self.rebuild(cx);
        true
    }

    pub(super) fn start_picking(&mut self, keys: &[String], cx: &mut Context<Self>) {
        self.picked.start(None);
        for key in keys {
            if !self.picked.has(key) {
                self.picked.toggle(key);
            }
        }
        self.stop = None;
        self.seek = keys.is_empty();
        self.rebuild(cx);
    }

    pub(super) fn stop_picking(&mut self, cx: &mut Context<Self>) {
        self.picked.stop();
        self.rebuild(cx);
    }

    fn pick(&mut self, keys: &[String], cx: &mut Context<Self>) {
        let all = self.picked.has_all(keys);
        self.picked.start(None);
        for key in keys {
            if self.picked.has(key) == all {
                self.picked.toggle(key);
            }
        }
        self.rebuild(cx);
    }

    pub(super) fn clicked(&mut self, key: &str, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = self.line_at(key) else { return };
        (self.at, self.stop) = (Some(key.to_string()), None);
        self.focus.focus(window, cx);
        let (held, picks) = (event.modifiers(), pick_keys(&line));
        if !picks.is_empty() && (self.picked.on || held.shift || held.secondary(cx)) {
            match picks.as_slice() {
                [only] if held.shift => {
                    let shown = self.pickable();
                    self.picked.reach(only, &shown);
                    self.rebuild(cx);
                }
                _ => self.pick(&picks, cx),
            }
        } else if matches!(line.body, Body::Show(..) | Body::Run(..) | Body::More(..)) && !self.picked.on {
            self.fold(&line, cx);
        }
        cx.notify();
    }

    pub(super) fn fold(&mut self, line: &Line, cx: &mut Context<Self>) {
        self.pressed = self.find(&line.key).and_then(|(column, at)| {
            let above = usize::from(matches!(line.body, Body::More(..)));
            self.columns[column].lines.get(at.checked_sub(above)?).map(|line| line.key.clone())
        });
        match &line.body {
            Body::Run(run, _) => self.folds.toggle(run, &self.blocks),
            Body::More(run, _) => self.folds.show_more(run),
            Body::Show(show, _) => {
                let key = show.key();
                if !self.open.remove(&key) {
                    self.open.insert(key);
                }
                let open: Vec<&str> = self.open.iter().map(String::as_str).collect();
                self.spot.keep("open", &open.join(" "), cx);
            }
            _ => {}
        }
        self.rebuild(cx);
    }

    pub(super) fn press(&mut self, key: &str, press: Press, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = self.line_at(key) else { return };
        if !window.last_input_was_keyboard() {
            (self.at, self.stop) = (Some(key.to_string()), None);
        }
        self.focus.focus(window, cx);
        match press {
            Press::Do(action) => {
                if let Some(thing) = self.thing_at(key, cx) {
                    actions::run(action, &thing, window, cx);
                }
                self.rebuild(cx);
            }
            Press::Menu => self.row_menu(key, None, window, cx),
            Press::Fold | Press::More => self.fold(&line, cx),
            Press::Play => {
                if let Body::Done(one) = &line.body
                    && let Ok(episode) = one.ep_key.parse()
                {
                    nav::play(Watch::new(one.anime_id, episode), window, cx);
                }
            }
            Press::Dismiss => {
                if let Body::Done(one) = &line.body {
                    log::log(cx).update(cx, |log, cx| {
                        log.dismiss(&one.key);
                        cx.notify();
                    });
                }
                self.rebuild(cx);
            }
            Press::FreeSpace => super::free::open(window, cx),
            Press::StartPlan | Press::ChangePlan | Press::DropPlan => {
                if let Body::Later(later) = &line.body {
                    let own = self.places.borrow().get(key).copied();
                    with_plan(press, later, At::UnderRight(own.unwrap_or_default()), window, cx);
                }
                self.rebuild(cx);
            }
        }
    }

    fn enter(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((column, at)) = self.find(key) else { return };
        let own = &self.columns[column];
        let (Some(line), Some(face)) = (own.lines.get(at).cloned(), own.faces.get(at).cloned()) else { return };
        let picks = pick_keys(&line);
        if self.picked.on && !picks.is_empty() {
            return self.pick(&picks, cx);
        }
        if let Some(tap) =
            self.stop.and_then(|stop| face::taps(&line, &face.card, self.list_width(column), cx).into_iter().nth(stop))
        {
            if !tap.off {
                self.press(key, tap.press, window, cx);
            }
            return;
        }
        match &line.body {
            Body::Show(..) | Body::Run(..) | Body::More(..) => self.fold(&line, cx),
            Body::Done(_) => self.press(key, Press::Play, window, cx),
            Body::Later(_) => self.press(key, Press::ChangePlan, window, cx),
            _ if face.card.play.is_some() => self.press(key, Press::Do(Action::Play), window, cx),
            _ if show_of(&line) != 0 => {
                nav::open(Place::Show(show_of(&line)), window, cx);
            }
            _ => {}
        }
    }

    pub(super) fn find_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = true;
        let query = self.query.clone();
        window.defer(cx, move |window, cx| {
            query.update(cx, |query, cx| query.focus(window, cx));
        });
        cx.notify();
    }

    pub(super) fn clear_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = false;
        self.query.update(cx, |query, cx| query.set_value("", window, cx));
        self.words.clear();
        self.focus.focus(window, cx);
        self.rebuild(cx);
    }

    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.query.focus_handle(cx).is_focused(window);
        if cx.has_active_drag() {
            cx.stop_active_drag(window);
            self.over = None;
            self.spoken = "Not moved.".into();
        } else if self.picked.on {
            self.stop_picking(cx);
        } else if typing || !self.words.is_empty() {
            self.clear_words(window, cx);
        } else if self.stop.is_some() {
            self.stop = None;
        } else {
            return cx.propagate();
        }
        cx.notify();
    }

    pub(super) fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (as_labelled_here(&event.keystroke.key), event.keystroke.modifiers);
        let main = held.secondary(cx) && !held.alt;
        if main && !held.shift && key == "f" {
            cx.stop_propagation();
            return self.find_words(window, cx);
        }
        if self.query.focus_handle(cx).is_focused(window) {
            if key == "down" && !held.modified() {
                cx.stop_propagation();
                self.focus.focus(window, cx);
                self.go(Step::First, false, window, cx);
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
        let bare = !main && !held.control && !held.platform && !held.alt;
        let at = self.at.clone();
        let done = match (key, &at) {
            ("a", _) if main && !held.shift => {
                let shown = self.pickable();
                if !shown.is_empty() {
                    self.picked.all(&shown);
                    self.rebuild(cx);
                }
                true
            }
            ("left" | "right", Some(_)) if bare && !held.shift && !self.picked.on => {
                self.walk(key == "right", cx);
                true
            }
            (_, _) if bare && step(key).is_some() => {
                if let Some(step) = step(key) {
                    self.go(step, held.shift, window, cx);
                }
                true
            }
            (_, Some(at)) if held.alt && !main && shift_of(key).is_some() => {
                shift_of(key).is_some_and(|shift| self.move_line(at, shift, cx))
            }
            ("enter", Some(at)) if bare && !held.shift => {
                self.enter(at, window, cx);
                true
            }
            ("space", Some(at)) if bare && !held.shift => {
                let picks = self.line_at(at).map(|line| pick_keys(&line)).unwrap_or_default();
                if self.stop.is_some() || picks.is_empty() {
                    self.enter(at, window, cx);
                } else {
                    self.pick(&picks, cx);
                }
                true
            }
            ("delete", Some(at))
                if bare && self.line_at(at).is_some_and(|line| matches!(line.body, Body::Later(_))) =>
            {
                self.press(at, Press::DropPlan, window, cx);
                true
            }
            (_, Some(at)) if actions::opens_menu(&event.keystroke) => {
                self.row_menu(at, None, window, cx);
                true
            }
            ("k" | "delete", _) if bare && self.picked.on => {
                let rows = self.picked_rows();
                let action = if key == "k" { Action::Keep } else { Action::Remove };
                self.do_with_picked(action, rows, window, cx);
                true
            }
            (_, Some(at)) => {
                let thing = self.thing_at(at, cx).filter(|thing| self.heard_here(thing, event));
                let ran = thing.is_some_and(|thing| actions::key(&thing, &event.keystroke, window, cx));
                if ran {
                    self.rebuild(cx);
                }
                ran
            }
            _ => false,
        };
        if done {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn heard_here(&self, thing: &Thing, event: &KeyDownEvent) -> bool {
        let whole = matches!(thing, Thing::Download(it) if matches!(it.what, Loaded::Run(_)));
        !(whole && event.keystroke.modifiers.alt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stay_inside_the_list() {
        assert_eq!(stepped(None, 3, Step::By(1), 5), Some(0));
        assert_eq!(stepped(None, 3, Step::Last, 5), Some(2));
        assert_eq!(stepped(Some(0), 3, Step::By(-1), 5), Some(0));
        assert_eq!(stepped(Some(1), 3, Step::Page(1), 5), Some(2));
        assert_eq!(stepped(Some(9), 3, Step::By(0), 5), Some(2));
        assert_eq!(stepped(None, 0, Step::First, 5), None);
    }

    #[test]
    fn selecting_by_steps_takes_whole_shows_both_ways() {
        let keys = |all: &[&str]| all.iter().map(|key| key.to_string()).collect::<Vec<_>>();
        let (one, show, none) = (keys(&["a"]), keys(&["b", "c", "d"]), keys(&[]));
        assert_eq!(ends(&one, &show, true), Some(("a".into(), "d".into())));
        assert_eq!(ends(&one, &show, false), Some(("a".into(), "b".into())));
        assert_eq!(ends(&show, &one, true), Some(("b".into(), "a".into())));
        assert_eq!(ends(&show, &one, false), Some(("d".into(), "a".into())));
        assert_eq!(ends(&none, &one, true), Some(("a".into(), "a".into())));
        assert_eq!(ends(&one, &none, true), None);
    }

    #[test]
    fn right_walks_the_buttons_and_left_comes_back() {
        assert_eq!(next_stop(None, 3, true), Some(0));
        assert_eq!(next_stop(Some(2), 3, true), Some(2));
        assert_eq!(next_stop(Some(0), 3, false), None);
        assert_eq!(next_stop(Some(1), 0, true), None);
        assert_eq!((step("down"), step("k")), (Some(Step::By(1)), None));
    }
}
