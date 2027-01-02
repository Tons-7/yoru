use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Bounds, Keystroke, Pixels, Role, SharedString, Window, canvas, div, px};
use gpui_kit::TestSupportExt as _;

use super::things::{Act, Thing};
use super::{Action, many, offer, order, run_at, table};
use crate::look::{self, Class, Words, u};
use crate::parts::Space;
use crate::parts::button::{button, icon_button};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::toast;
use crate::rules::library::grouped;

pub const HEIGHT: f32 = 64.;
pub const ROOM: f32 = 80.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked<K: Ord> {
    pub on: bool,
    pub keys: BTreeSet<K>,
    last: Option<K>,
}

impl<K: Ord> Default for Picked<K> {
    fn default() -> Self {
        Self { on: false, keys: BTreeSet::new(), last: None }
    }
}

impl<K: Ord + Clone> Picked<K> {
    pub fn start(&mut self, first: Option<K>) {
        self.on = true;
        self.keys.extend(first.clone());
        self.last = first.or(self.last.take());
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn has(&self, key: &K) -> bool {
        self.keys.contains(key)
    }

    pub fn hidden(&self, shown: &[K]) -> usize {
        self.keys.iter().filter(|key| !shown.contains(key)).count()
    }

    pub fn has_all(&self, shown: &[K]) -> bool {
        !shown.is_empty() && shown.iter().all(|key| self.keys.contains(key))
    }

    pub fn toggle(&mut self, key: &K) {
        self.on = true;
        if self.keys.remove(key) {
            self.last = None;
        } else {
            self.keys.insert(key.clone());
            self.last = Some(key.clone());
        }
    }

    pub fn reach(&mut self, to: &K, shown: &[K]) {
        self.on = true;
        let place = |key: &K| shown.iter().position(|own| own == key);
        let (Some(from), Some(end)) = (self.last.as_ref().and_then(place), place(to)) else {
            self.keys.insert(to.clone());
            self.last = Some(to.clone());
            return;
        };
        self.keys.extend(shown[from.min(end)..=from.max(end)].iter().cloned());
        self.last = Some(to.clone());
    }

    pub fn click(&mut self, key: &K, ctrl: bool, shift: bool, shown: &[K]) -> bool {
        if !self.on && !ctrl && !shift {
            return false;
        }
        if shift {
            self.reach(key, shown)
        } else {
            self.toggle(key)
        }
        true
    }

    pub fn all(&mut self, shown: &[K]) {
        self.on = true;
        self.keys.extend(shown.iter().cloned());
    }

    pub fn clear(&mut self) {
        self.keys.clear();
        self.last = None;
    }

    pub fn keep_only(&mut self, there: impl Fn(&K) -> bool) {
        self.keys.retain(|key| there(key));
        self.last = self.last.take().filter(|key| self.keys.contains(key));
    }

    pub fn key(&mut self, press: &Keystroke, at: Option<&K>, shown: &[K]) -> bool {
        let held = &press.modifiers;
        let ctrl = held.control || held.platform;
        match press.key.as_str() {
            "space" if !held.modified() => {
                let Some(at) = at else { return false };
                self.toggle(at);
            }
            "enter" if self.on && !held.modified() => {
                let Some(at) = at else { return false };
                self.toggle(at);
            }
            "a" if ctrl && !held.shift && !held.alt && !shown.is_empty() => self.all(shown),
            "escape" if self.on => self.stop(),
            _ => return false,
        }
        true
    }

    pub fn stepped(&mut self, from: &K, to: &K, shown: &[K]) {
        if self.last.is_none() || !self.on {
            self.start(Some(from.clone()));
        }
        self.reach(to, shown);
    }
}

pub fn words(count: usize, hidden: usize) -> String {
    let missing = if hidden > 0 { format!(" · {} not shown", grouped(hidden as i64)) } else { String::new() };
    format!("{} selected{missing}", grouped(count as i64))
}

fn idle_words(action: Action, thing: &Thing) -> &'static str {
    match (action, thing) {
        (Action::Status, Thing::Shows(_)) => "Move to",
        (Action::UpNext, Thing::Shows(_)) => "Add next episodes to Up next",
        (Action::Remove, Thing::Shows(_)) => "Remove from list",
        _ => table::line_of(action).name,
    }
}

type Did = Rc<dyn Fn(Action, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Bar {
    thing: Thing,
    count: usize,
    hidden: usize,
    words: Option<SharedString>,
    all: Option<Act>,
    clear: Option<Act>,
    done: Option<Act>,
    did: Option<Did>,
    more: Vec<Item>,
    before: Option<AnyElement>,
}

pub fn bar(thing: impl Into<Thing>, hidden: usize) -> Bar {
    let thing = thing.into();
    let count = match &thing {
        Thing::Shows(shows) => shows.len(),
        Thing::Episodes(some) => some.numbers.len(),
        Thing::Downloads(rows) => crate::rules::downloads::episodes_in(rows),
        _ => 1,
    };
    let (words, all, clear, done, did, before) = Default::default();
    Bar { thing, count, hidden, words, all, clear, done, did, more: Vec::new(), before }
}

impl Bar {
    pub fn words(self, words: impl Into<SharedString>) -> Self {
        Self { words: Some(words.into()), ..self }
    }

    pub fn on_all(self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { all: Some(Rc::new(run)), ..self }
    }

    pub fn on_clear(self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { clear: Some(Rc::new(run)), ..self }
    }

    pub fn on_done(self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { done: Some(Rc::new(run)), ..self }
    }

    pub fn on_run(self, run: impl Fn(Action, &mut Window, &mut App) + 'static) -> Self {
        Self { did: Some(Rc::new(run)), ..self }
    }

    pub fn more(self, more: Vec<Item>) -> Self {
        Self { more, ..self }
    }

    pub fn before(self, before: impl IntoElement) -> Self {
        Self { before: Some(before.into_any_element()), ..self }
    }
}

pub(super) type Spot = Rc<Cell<Bounds<Pixels>>>;

pub(super) fn measured(spot: &Spot, child: impl IntoElement) -> AnyElement {
    let spot = spot.clone();
    let child = child.into_any_element();
    let see = canvas(move |bounds, _, _| spot.set(bounds), |_, (), _, _| {});
    div().relative().flex_none().child(child).child(see.absolute().inset_0()).into_any_element()
}

impl RenderOnce for Bar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tall = window.use_keyed_state("bar-tall", cx, |_, _| Rc::new(Cell::new(HEIGHT))).read(cx).clone();
        toast::raise(tall.get() + 28., cx);
        let view = window.current_view();
        let measure = canvas(
            move |bounds, window, _| {
                let now = f32::from(bounds.size.height) * 16. / f32::from(window.rem_size());
                if (now - tall.get()).abs() > 1. {
                    tall.set(now);
                    window.on_next_frame(move |_, cx| cx.notify(view));
                }
            },
            |_, (), _, _| {},
        );
        let look = look::of(cx).clone();
        let space = Space::of(window);
        let small = matches!(space.class, Class::S | Class::M);
        let none = self.count == 0;
        let why = SharedString::from("Select something first");
        let shown = words(self.count, self.hidden);
        let said = self.words.unwrap_or_else(|| shown.into());
        let mut actions = Vec::new();
        for action in order(&self.thing).iter().flat_map(|group| group.iter().copied()) {
            let offered = offer(action, &self.thing, cx).filter(super::Offer::works);
            let offer = match offered {
                Some(offer) => offer,
                None if none && !matches!(action, Action::Play | Action::Watched) => {
                    super::Offer { words: idle_words(action, &self.thing).into(), ..super::Offer::default() }
                }
                None => continue,
            };
            let spot: Spot = window
                .use_keyed_state(("bar-spot", action as usize), cx, |_, _| Rc::new(Cell::new(Bounds::default())))
                .read(cx)
                .clone();
            let sign = table::sign(action, &offer);
            let id = SharedString::from(table::line_of(action).id);
            let one = if small {
                icon_button(id, sign, offer.words.clone())
            } else {
                button(id, offer.words.clone()).plain().icon(sign)
            };
            let one = if action == Action::Remove { one.red() } else { one };
            let one = one.off(none.then(|| why.clone()));
            let (thing, did, place, hidden) = (self.thing.clone(), self.did.clone(), spot.clone(), self.hidden);
            let run = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                match &thing {
                    Thing::Downloads(rows) if action == Action::Remove => many::remove(rows, hidden, window, cx),
                    _ => run_at(action, &thing, Some(At::Above(place.get())), window, cx),
                }
                if let Some(did) = &did {
                    did(action, window, cx);
                }
            };
            actions.push(measured(&spot, one.on_click(run)));
        }
        let more = (!self.more.is_empty()).then(|| {
            let spot: Spot =
                window.use_keyed_state("bar-more", cx, |_, _| Rc::new(Cell::new(Bounds::default()))).read(cx).clone();
            let (items, place, title) = (self.more.clone(), spot.clone(), said.clone());
            let open = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                layers::menu(title.clone(), items.clone(), At::Above(place.get()), window, cx);
            };
            measured(&spot, icon_button("bar-more", "ellipsis", "More").opens(false).on_click(open))
        });
        let line = || div().flex_none().w(px(1.)).h(u(28.)).mx(u(6.)).bg(look.line);
        let small_button = |id: &'static str, words: &'static str, act: Act| {
            button(id, words).plain().on_click(move |_, window, cx| act(window, cx))
        };
        let clear = self.clear.filter(|_| !none);
        div().absolute().left_0().right_0().bottom(u(16.)).px(u(16.)).flex().justify_center().child(
            div()
                .id("selection")
                .role(Role::Toolbar)
                .aria_label(said.clone())
                .occlude()
                .min_h(u(HEIGHT))
                .max_w_full()
                .pl(u(20.))
                .pr(u(10.))
                .py(u(8.))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap_x(u(4.))
                .rounded(u(16.))
                .bg(look.float)
                .border_1()
                .border_color(look.line)
                .shadow(look.lifted())
                .text_color(look.text)
                .child(measure.absolute().inset_0())
                .child(
                    div()
                        .id("selected")
                        .role(Role::Status)
                        .aria_label(said.clone())
                        .label_words()
                        .whitespace_nowrap()
                        .pr(u(8.))
                        .child(said),
                )
                .children(self.before)
                .children(self.all.map(|act| small_button("select-all", "Select all", act)))
                .children(clear.map(|act| small_button("clear-selection", "Clear", act)))
                .child(line())
                .children(actions)
                .children(more)
                .children(self.done.map(|act| {
                    div()
                        .pl(u(6.))
                        .child(button("done-selecting", "Done").on_click(move |_, window, cx| act(window, cx)))
                }))
                .test_support(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(text: &'static str) -> Keystroke {
        Keystroke::parse(text).unwrap()
    }

    fn keys(picked: &Picked<i64>) -> Vec<i64> {
        picked.keys.iter().copied().collect()
    }

    #[test]
    fn a_plain_click_opens_until_selecting_has_begun() {
        let shown = [5, 3, 9, 1];
        let mut picked = Picked::default();
        assert!(!picked.click(&3, false, false, &shown));
        assert!(picked.click(&3, true, false, &shown));
        assert!(picked.click(&1, false, true, &shown));
        assert_eq!(keys(&picked), [1, 3, 9]);
        assert!(picked.click(&9, false, false, &shown));
        assert_eq!(keys(&picked), [1, 3]);
        assert_eq!((picked.hidden(&[1]), picked.has_all(&[1, 3]), picked.has_all(&[])), (1, true, false));
    }

    #[test]
    fn the_keyboard_ticks_reaches_takes_all_and_leaves() {
        let shown = [1, 2, 3, 4];
        let mut picked = Picked::default();
        assert!(!picked.key(&press("escape"), Some(&1), &shown));
        assert!(!picked.key(&press("enter"), Some(&1), &shown));
        assert!(picked.key(&press("space"), Some(&2), &shown));
        picked.stepped(&2, &3, &shown);
        picked.stepped(&3, &4, &shown);
        assert_eq!(keys(&picked), [2, 3, 4]);
        assert!(picked.key(&press("ctrl-a"), None, &shown));
        assert_eq!(keys(&picked), [1, 2, 3, 4]);
        assert!(picked.key(&press("escape"), None, &shown));
        assert_eq!(picked, Picked::default());
    }

    #[test]
    fn what_left_the_page_leaves_the_selection() {
        let mut picked = Picked::default();
        picked.all(&[1, 2, 3]);
        picked.keep_only(|key| *key != 2);
        assert_eq!(keys(&picked), [1, 3]);
        assert_eq!(words(1204, 3), "1,204 selected · 3 not shown");
        assert_eq!(words(2, 0), "2 selected");
    }
}
