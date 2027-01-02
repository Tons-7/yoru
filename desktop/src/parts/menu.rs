use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, FocusHandle, KeyDownEvent, Role, ScrollHandle, SharedString, Window, div, point, px,
};
use gpui_kit::TestSupportExt as _;

use super::{icon, layers, motion};
use crate::look::{self, Words, u};
use crate::rules::keys::as_written_here;

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
enum What {
    Do(Run),
    More(Vec<Item>),
    Line,
}

#[derive(Clone)]
pub struct Item {
    words: SharedString,
    note: SharedString,
    icon: Option<&'static str>,
    keys: SharedString,
    red: bool,
    ticked: Option<bool>,
    off: Option<SharedString>,
    what: What,
}

impl Item {
    fn new(words: SharedString, what: What) -> Self {
        Self {
            words,
            note: SharedString::default(),
            icon: None,
            keys: SharedString::default(),
            red: false,
            ticked: None,
            off: None,
            what,
        }
    }

    pub fn run(words: impl Into<SharedString>, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self::new(words.into(), What::Do(Rc::new(run)))
    }

    pub fn more(words: impl Into<SharedString>, items: Vec<Self>) -> Self {
        Self::new(words.into(), What::More(items))
    }

    pub fn line() -> Self {
        Self::new(SharedString::default(), What::Line)
    }

    pub fn icon(self, icon: &'static str) -> Self {
        Self { icon: Some(icon), ..self }
    }

    pub fn note(self, note: impl Into<SharedString>) -> Self {
        Self { note: note.into(), ..self }
    }

    pub fn keys(self, keys: impl Into<SharedString>) -> Self {
        Self { keys: as_written_here(&keys.into()).into(), ..self }
    }

    pub fn red(self) -> Self {
        Self { red: true, ..self }
    }

    pub fn ticked(self, ticked: bool) -> Self {
        Self { ticked: Some(ticked), ..self }
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        Self { off: why.into(), ..self }
    }

    pub fn words(&self) -> &SharedString {
        &self.words
    }

    fn usable(&self) -> bool {
        !matches!(self.what, What::Line) && self.off.is_none()
    }
}

struct Level {
    title: SharedString,
    items: Vec<Item>,
    at: Option<usize>,
}

pub struct Menu {
    levels: Vec<Level>,
    turned: usize,
    ahead: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

fn place_in_list(items: &[Item], at: usize, heads: usize) -> usize {
    if moved(items, None, 1) == Some(at) { 0 } else { at + heads }
}

fn tidy(items: Vec<Item>) -> Vec<Item> {
    let mut kept: Vec<Item> = Vec::new();
    for item in items {
        let line = matches!(item.what, What::Line);
        if !line || kept.last().is_some_and(|last| !matches!(last.what, What::Line)) {
            kept.push(item);
        }
    }
    if kept.last().is_some_and(|last| matches!(last.what, What::Line)) {
        kept.pop();
    }
    kept
}

fn moved(items: &[Item], at: Option<usize>, by: isize) -> Option<usize> {
    let count = items.len() as isize;
    let start = at.map_or(if by > 0 { -1 } else { count }, |at| at as isize);
    (1..=count).map(|step| (start + step * by).rem_euclid(count) as usize).find(|at| items[*at].usable())
}

fn starting_with(items: &[Item], at: Option<usize>, letter: &str) -> Option<usize> {
    let from = at.map_or(0, |at| at + 1);
    let fits = |at: &usize| items[*at].usable() && items[*at].words.to_lowercase().starts_with(&letter.to_lowercase());
    (from..items.len()).chain(0..from.min(items.len())).find(fits)
}

impl Menu {
    pub fn new(title: SharedString, items: Vec<Item>, cx: &mut Context<Self>) -> Self {
        let levels = vec![Level { title, items: tidy(items), at: None }];
        Self { levels, turned: 0, ahead: true, focus: cx.focus_handle(), scroll: ScrollHandle::new() }
    }

    fn turn(&mut self, ahead: bool, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.turned += 1;
        self.ahead = ahead;
        cx.notify();
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    fn level(&mut self) -> &mut Level {
        self.levels.last_mut().expect("a menu always has one level")
    }

    fn can_light(&mut self, at: usize) -> bool {
        let level = self.level();
        level.at != Some(at) && level.items.get(at).is_some_and(Item::usable)
    }

    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.level().items.get(at).filter(|item| item.usable()).cloned() else { return };
        self.level().at = Some(at);
        match item.what {
            What::Do(run) => window.defer(cx, move |window, cx| {
                layers::close(window, cx);
                run(window, cx);
            }),
            What::More(items) => {
                let items = tidy(items);
                let first = window.last_input_was_keyboard().then(|| moved(&items, None, 1)).flatten();
                self.levels.push(Level { title: item.words, items, at: first });
                self.turn(true, cx);
            }
            What::Line => {}
        }
    }

    fn up(&mut self, cx: &mut Context<Self>) -> bool {
        let deeper = self.levels.len() > 1;
        if deeper {
            self.levels.pop();
            self.turn(false, cx);
        }
        deeper
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let level = self.level();
        let at = level.at;
        let to = match event.keystroke.key.as_str() {
            "down" => moved(&level.items, at, 1),
            "up" => moved(&level.items, at, -1),
            "home" => moved(&level.items, None, 1),
            "end" => moved(&level.items, None, -1),
            "enter" | "space" => {
                if let Some(at) = at {
                    self.choose(at, window, cx);
                }
                at
            }
            "right" => {
                let opens = at.filter(|at| matches!(level.items[*at].what, What::More(_)));
                if let Some(at) = opens {
                    self.choose(at, window, cx);
                }
                None
            }
            "left" => {
                self.up(cx);
                None
            }
            letter if letter.chars().count() == 1 => starting_with(&level.items, at, letter),
            _ => return,
        };
        cx.stop_propagation();
        if to.is_some() && !matches!(event.keystroke.key.as_str(), "enter" | "space") {
            self.level().at = to;
            if let Some(at) = to {
                let heads = usize::from(self.levels.len() > 1 || !self.level().title.is_empty());
                let place = place_in_list(&self.level().items, at, heads);
                self.scroll.scroll_to_item(place);
            }
            cx.notify();
        }
    }

    fn row(&self, at: usize, item: &Item, cx: &mut Context<Self>) -> gpui::AnyElement {
        let look = look::of(cx);
        if matches!(item.what, What::Line) {
            return div().my(u(4.)).h(px(1.)).flex_none().w_full().bg(look.line).into_any_element();
        }
        let chosen = self.levels.last().is_some_and(|level| level.at == Some(at));
        let (ink, quiet) = match chosen && look.plain {
            true => (look.on_accent, look.on_accent),
            false => (if item.red { look.bad } else { look.text }, look.muted),
        };
        let (turned, off) = (self.turned, item.off.is_some());
        let note = item.off.clone().filter(|why| !why.is_empty()).unwrap_or_else(|| item.note.clone());
        let sign = if item.ticked == Some(true) { Some("check") } else { item.icon };
        let deeper = matches!(item.what, What::More(_));
        div()
            .id(("item", at))
            .role(if item.ticked.is_some() { Role::MenuItemCheckBox } else { Role::MenuItem })
            .aria_label(item.words.clone())
            .when(!note.is_empty(), |row| row.aria_description(note.clone()))
            .when_some(item.ticked, |row, on| row.aria_toggled(on.into()))
            .when(chosen, |row| row.aria_active_descendant())
            .min_h(u(44.))
            .flex_none()
            .px(u(12.))
            .py(u(6.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(8.))
            .text_color(ink)
            .when(chosen, |row| row.bg(if look.plain { look.accent } else { look.control }))
            .when(off, |row| row.opacity(0.5).aria_disabled(true))
            .when(!off, |row| row.cursor_pointer())
            .on_mouse_move(cx.listener(move |menu, _, _, cx| {
                if menu.turned == turned && menu.can_light(at) {
                    menu.level().at = Some(at);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |menu, event: &ClickEvent, window, cx| {
                if menu.turned == turned && event.click_count() < 2 {
                    menu.choose(at, window, cx);
                }
            }))
            .child(div().size(u(16.)).flex_none().children(sign.map(|name| icon(name).size(u(16.)).text_color(ink))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().label_words().child(item.words.clone()))
                    .when(!note.is_empty(), |both| both.child(div().tiny_words().text_color(quiet).child(note))),
            )
            .when(!item.keys.is_empty() && !super::on_phone(), |row| {
                row.child(div().flex_none().tiny_words().text_color(quiet).child(item.keys.clone()))
            })
            .when(deeper, |row| row.child(icon("chevron-right").size(u(16.)).text_color(quiet)))
            .test_support()
            .into_any_element()
    }
}

impl Render for Menu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let deeper = self.levels.len() > 1;
        let turned = self.turned;
        let come = match turned {
            0 => 1.,
            turned => motion::here(("level", turned), true, motion::QUICK, window, cx),
        };
        let from = if self.ahead { 20. } else { -20. };
        let level = self.levels.last().expect("a menu always has one level");
        let rows: Vec<_> = level.items.iter().enumerate().map(|(at, item)| self.row(at, item, cx)).collect();
        let title = level.title.clone();
        div()
            .id("menu")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|menu, event, window, cx| menu.key(event, window, cx)))
            .p(u(6.))
            .max_h(layers::tallest_menu(window))
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .relative()
            .left(u(from * (1. - come)))
            .opacity(come)
            .when(deeper, |all| {
                all.child(
                    div()
                        .id("up")
                        .role(Role::MenuItem)
                        .aria_label("Back")
                        .h(u(44.))
                        .flex_none()
                        .px(u(12.))
                        .flex()
                        .items_center()
                        .gap(u(12.))
                        .rounded(u(8.))
                        .cursor_pointer()
                        .hover(|row| row.bg(look.control))
                        .on_click(cx.listener(|menu, _, _, cx| {
                            menu.up(cx);
                        }))
                        .child(icon("chevron-left").size(u(16.)).text_color(look.muted))
                        .child(div().strong_words().truncate().child(title.clone())),
                )
            })
            .when(!deeper && !title.is_empty(), |all| {
                all.child(
                    div()
                        .flex_none()
                        .px(u(12.))
                        .pt(u(8.))
                        .pb(u(6.))
                        .small_words()
                        .text_color(look.muted)
                        .truncate()
                        .child(title),
                )
            })
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(words: &'static str) -> Item {
        Item::run(words, |_, _| {})
    }

    #[test]
    fn arrows_skip_lines_and_what_is_off_and_go_round() {
        let items = [item("Play"), Item::line(), item("Keep").off(SharedString::from("Not here")), item("Remove")];
        assert_eq!(moved(&items, None, 1), Some(0));
        assert_eq!(moved(&items, Some(0), 1), Some(3));
        assert_eq!(moved(&items, Some(3), 1), Some(0));
        assert_eq!(moved(&items, None, -1), Some(3));
        assert_eq!(moved(&[Item::line()], None, 1), None);
        assert_eq!(moved(&[], None, 1), None);
    }

    #[test]
    fn the_first_item_brings_the_title_back_and_others_count_it() {
        let items = [Item::line(), item("Play"), item("Pause")];
        assert_eq!(place_in_list(&items, 1, 1), 0);
        assert_eq!(place_in_list(&items, 2, 1), 3);
        assert_eq!(place_in_list(&items, 2, 0), 2);
    }

    #[test]
    fn a_letter_finds_the_next_item_that_starts_with_it() {
        let items = [item("Play"), item("Pause"), item("Remove")];
        assert_eq!(starting_with(&items, None, "p"), Some(0));
        assert_eq!(starting_with(&items, Some(0), "p"), Some(1));
        assert_eq!(starting_with(&items, Some(1), "p"), Some(0));
        assert_eq!(starting_with(&items, Some(2), "x"), None);
    }

    #[test]
    fn lines_never_stand_alone() {
        let words = |items: Vec<Item>| items.iter().map(|item| item.words.to_string()).collect::<Vec<_>>();
        let all = vec![Item::line(), item("A"), Item::line(), Item::line(), item("B"), Item::line()];
        assert_eq!(words(tidy(all)), ["A", "", "B"]);
        assert!(tidy(vec![Item::line()]).is_empty());
    }
}
