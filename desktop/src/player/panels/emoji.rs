use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

use emojis::{Emoji, EmojiVersion, Group};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, Bounds, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, Pixels,
    Role, ScrollStrategy, SharedString, Stateful, UniformListScrollHandle, Window, canvas, div, relative, uniform_list,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::input::{MoveDown, MoveLeft, MoveRight, MoveUp};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::Scrollbar;
use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory as _};

use super::chat::{copy, who};
use super::compose::{presses, walks};
use super::faces::{Took, across, emoji_button, other_emoji, tray};
use super::room::{self, Session, reactable};
use super::{kept, window_width};
use crate::look::{self, Look, Words as _, u};
use crate::parts::button::{button, icon_button};
use crate::parts::controls::field;
use crate::parts::glide::Glide;
use crate::parts::layers::{self, Act, At};
use crate::parts::motion::Spot;
use crate::parts::{Space, TARGET, on_phone, ring_inside, tip};
use crate::rules::room::REACTIONS;
use crate::server::room_board::Line;
use crate::state::undo;

const RECENT: &str = "yoru.together.emoji";
const RECENTS: usize = 24;
const NEWEST: EmojiVersion = EmojiVersion::new(14, 0);
const LONGEST: usize = 32;
const COLUMNS: usize = 8;
const MOST_COLUMNS: usize = 12;
const SIDE: f32 = 8.;
const GUTTER: f32 = 10.;
const WIDE: f32 = TARGET * COLUMNS as f32 + 2. * SIDE + GUTTER;
const AROUND_LIST: f32 = 162.;
const AROUND_SHEET: f32 = 340.;
const TALLEST: f32 = 242.;
const TALLEST_IN_SHEET: f32 = 308.;
const MEET: f32 = 4.;
const KINDS: f32 = 8.;
const BESIDE: f32 = TARGET * (KINDS - 1.) - MEET;
const RAIL: f32 = TARGET + MEET;
const LEAST: f32 = 132.;
const SHEET: f32 = 0.85;
const EDGES: f32 = 18.;
const NOTHING: &str = "No emoji found";
const ADDS_MORE: &str = "Hold Shift to add more";

struct Part {
    sign: &'static str,
    name: &'static str,
    all: Vec<&'static Emoji>,
}

static PARTS: LazyLock<Vec<Part>> = LazyLock::new(|| {
    let part = |sign, name, groups: &[Group]| {
        let all = groups.iter().flat_map(Group::emojis).filter(|emoji| offered(emoji)).collect();
        Part { sign, name, all }
    };
    vec![
        part("😀", "Smileys and people", &[Group::SmileysAndEmotion, Group::PeopleAndBody]),
        part("🐻", "Animals and nature", &[Group::AnimalsAndNature]),
        part("🍔", "Food and drink", &[Group::FoodAndDrink]),
        part("⚽", "Activities", &[Group::Activities]),
        part("🚗", "Travel and places", &[Group::TravelAndPlaces]),
        part("💡", "Objects", &[Group::Objects]),
        part("🔣", "Symbols and flags", &[Group::Symbols, Group::Flags]),
    ]
});

fn drawn_here(text: &str) -> bool {
    let place = |letter: char| ('\u{1f1e6}'..='\u{1f1ff}').contains(&letter) || letter >= '\u{e0000}';
    !cfg!(windows) || !text.chars().any(place)
}

fn taken_by_the_room(text: &str) -> bool {
    let refused = |letter: char| {
        let joins = letter == '\u{200d}' || ('\u{e0020}'..='\u{e007f}').contains(&letter);
        letter.general_category_group() == GeneralCategoryGroup::Letter
            || letter.is_whitespace()
            || letter.is_control()
            || letter.general_category() == GeneralCategory::Format && !joins
    };
    let symbol = |letter: char| letter.general_category() == GeneralCategory::OtherSymbol || letter == '\u{20e3}';
    text.len() <= LONGEST && !text.chars().any(refused) && text.chars().any(symbol)
}

fn offered(emoji: &Emoji) -> bool {
    emoji.emoji_version() <= NEWEST && drawn_here(emoji.as_str()) && taken_by_the_room(emoji.as_str())
}

pub fn name_of(emoji: &str) -> String {
    let name = emojis::get(emoji).map_or("Emoji", |emoji| emoji.name());
    let mut letters = name.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

fn known(text: &str) -> Option<&'static Emoji> {
    emojis::get(text).filter(|emoji| offered(emoji))
}

fn recent(kept: &str) -> Vec<&'static Emoji> {
    let mut all: Vec<&'static Emoji> = Vec::new();
    for emoji in kept.split_whitespace().chain(REACTIONS).chain(other_emoji()).filter_map(known) {
        if all.len() < RECENTS && !all.contains(&emoji) {
            all.push(emoji);
        }
    }
    all
}

fn used(kept: &str, emoji: &str) -> String {
    let all = recent(&format!("{emoji} {kept}"));
    all.into_iter().map(Emoji::as_str).collect::<Vec<_>>().join(" ")
}

fn plain(text: &str) -> String {
    let text = text.to_lowercase().replace([':', '_', '-'], " ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn fit(emoji: &Emoji, words: &str) -> Option<u8> {
    let rank = |name: &str| {
        let name = plain(name);
        match name.find(words)? {
            0 if name.len() == words.len() => Some(0),
            0 => Some(1),
            _ if name.contains(&format!(" {words}")) => Some(2),
            _ => Some(3),
        }
    };
    std::iter::once(emoji.name()).chain(emoji.shortcodes()).filter_map(rank).min()
}

fn found(words: &str) -> Vec<&'static Emoji> {
    let all = PARTS.iter().flat_map(|part| part.all.iter().copied());
    let mut found: Vec<_> = all.filter_map(|emoji| Some((fit(emoji, words)?, emoji))).collect();
    found.sort_by_key(|(fit, _)| *fit);
    found.into_iter().map(|(_, emoji)| emoji).collect()
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Head(usize),
    Cells(Range<usize>),
}

fn laid(counts: &[usize], across: usize, heads: bool) -> Vec<Row> {
    let (mut rows, mut from) = (Vec::new(), 0);
    for (part, count) in counts.iter().enumerate() {
        let end = from + count;
        rows.extend(heads.then_some(Row::Head(part)));
        rows.extend((from..end).step_by(across).map(|at| Row::Cells(at..(at + across).min(end))));
        from = end;
    }
    rows
}

fn part_at(rows: &[Row], top: usize) -> Option<usize> {
    rows.iter().take(top + 1).rev().find_map(|row| match row {
        Row::Head(part) => Some(*part),
        Row::Cells(_) => None,
    })
}

fn row_of(rows: &[Row], at: usize) -> Option<usize> {
    rows.iter().position(|row| matches!(row, Row::Cells(cells) if cells.contains(&at)))
}

fn stepped(rows: &[Row], at: Option<usize>, key: &str) -> Option<usize> {
    let cells = |row: &Row| match row {
        Row::Head(_) => None,
        Row::Cells(cells) => Some(cells.clone()),
    };
    let Some(at) = at else {
        return if key == "down" { rows.iter().find_map(cells).map(|all| all.start) } else { None };
    };
    let row = row_of(rows, at)?;
    let column = at - cells(&rows[row])?.start;
    let under = |all: Range<usize>| (all.start + column).min(all.end - 1);
    match key {
        "left" => Some(at.saturating_sub(1)),
        "right" => Some(if row_of(rows, at + 1).is_some() { at + 1 } else { at }),
        "up" => rows[..row].iter().rev().find_map(cells).map(under),
        "down" => Some(rows[row + 1..].iter().find_map(cells).map_or(at, under)),
        _ => Some(at),
    }
}

pub fn in_sheet(window: &Window) -> bool {
    on_phone() || Space::of(window).narrow()
}

fn list_height(tall: f32, sheet: bool, below: bool) -> f32 {
    let whole = if below { tall * SHEET } else { tall - EDGES };
    let (around, most) = if sheet { (AROUND_SHEET, TALLEST_IN_SHEET) } else { (AROUND_LIST, TALLEST) };
    (whole - around).clamp(LEAST, most)
}

fn kinds_beside(tall: f32, sheet: bool) -> bool {
    !sheet && tall - EDGES >= BESIDE + AROUND_LIST - RAIL
}

#[derive(Clone, Default)]
pub struct Seat(Rc<Cell<Bounds<Pixels>>>);

impl Seat {
    pub fn around(&self, button: impl IntoElement) -> Div {
        let place = self.0.clone();
        let mark = canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {});
        div().relative().flex_none().child(button).child(mark.absolute().inset_0())
    }

    pub fn place(&self) -> Bounds<Pixels> {
        self.0.get()
    }
}

struct Picker {
    session: Entity<Session>,
    message: Option<i64>,
    took: Took,
    stays: bool,
    search: Entity<InputState>,
    grid: FocusHandle,
    recent: Vec<&'static Emoji>,
    all: Vec<&'static Emoji>,
    rows: Vec<Row>,
    searching: bool,
    across: usize,
    at: Option<usize>,
    scroll: UniformListScrollHandle,
    glide: Glide,
}

impl Focusable for Picker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if on_phone() { self.grid.clone() } else { self.search.focus_handle(cx) }
    }
}

impl Picker {
    fn new(message: Option<i64>, took: Took, stays: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = room::session(cx);
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search emoji"));
        cx.subscribe_in(&search, window, |picker, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                picker.lay(cx);
                picker.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                cx.notify();
            }
            InputEvent::PressEnter { shift, .. } => picker.enter(*shift, window, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        })
        .detach();
        let scroll = UniformListScrollHandle::new();
        let base = scroll.0.borrow().base_handle.clone();
        let mut picker = Self {
            session,
            message,
            took,
            stays,
            search,
            grid: cx.focus_handle().tab_stop(true),
            recent: recent(&kept::word(RECENT, cx)),
            all: Vec::new(),
            rows: Vec::new(),
            searching: false,
            across: COLUMNS,
            at: None,
            glide: Glide::new(base, Axis::Vertical),
            scroll,
        };
        picker.lay(cx);
        picker
    }

    fn lay(&mut self, cx: &App) {
        let words = plain(&self.search.read(cx).value());
        self.at = None;
        self.searching = !words.is_empty();
        if self.searching {
            self.all = found(&words);
            self.rows = laid(&[self.all.len()], self.across, false);
            return;
        }
        let parts = || std::iter::once(&self.recent).chain(PARTS.iter().map(|part| &part.all));
        let counts: Vec<usize> = parts().map(Vec::len).collect();
        self.all = parts().flatten().copied().collect();
        self.rows = laid(&counts, self.across, true);
    }

    fn chosen(&self) -> Option<usize> {
        self.at.or(self.searching.then_some(0)).filter(|at| *at < self.all.len())
    }

    fn enter(&mut self, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.chosen() {
            self.take(self.all[at].as_str(), more, window, cx);
        }
    }

    fn take(&mut self, emoji: &str, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        kept::keep(RECENT, &used(&kept::word(RECENT, cx), emoji), cx);
        let (took, emoji, more) = (self.took.clone(), emoji.to_string(), more || self.stays);
        window.defer(cx, move |window, cx| {
            if !more {
                layers::close(window, cx);
            }
            took(&emoji, more, window, cx);
        });
    }

    fn step(&mut self, key: &str, cx: &mut Context<Self>) {
        self.at = stepped(&self.rows, self.at, key);
        if let Some(row) = self.at.and_then(|at| row_of(&self.rows, at)) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn sideways(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.at.is_some() {
            self.step(key, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if !self.grid.is_focused(window) || !walks(press) {
            return;
        }
        if presses(press) {
            self.enter(press.modifiers.shift, window, cx);
            cx.stop_propagation();
        } else if matches!(press.key.as_str(), "up" | "down" | "left" | "right") {
            self.step(&press.key, cx);
        }
    }

    fn jump(&mut self, part: usize, window: &mut Window, cx: &mut Context<Self>) {
        let searched = self.searching;
        if searched {
            self.search.update(cx, |search, cx| search.set_value("", window, cx));
            self.lay(cx);
        }
        let Some(row) = self.rows.iter().position(|row| *row == Row::Head(part)) else { return };
        if searched {
            self.scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
        } else {
            let tall = f32::from(window.rem_size()) * TARGET / 16.;
            self.glide.far(-tall * row as f32, cx.entity_id(), window, cx);
        }
        cx.notify();
    }

    fn part_name(part: usize) -> &'static str {
        part.checked_sub(1).map_or("Recent", |part| PARTS[part].name)
    }

    fn tabs(&self, beside: bool, window: &Window, look: &Look, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = f32::from(window.rem_size()) * TARGET / 16.;
        let top = (self.glide.seen() / row + 0.5).max(0.) as usize;
        let here = part_at(&self.rows, top);
        let spot = Spot::default();
        let signs = std::iter::once("🕘").chain(PARTS.iter().map(|part| part.sign));
        let (over, fill) = (look.control_hover, if look.plain { look.accent } else { look.control });
        let tabs = signs.enumerate().map(|(part, sign)| {
            let (on, ring, name) = (here == Some(part), ring_inside(look), Self::part_name(part));
            div()
                .id(("emoji-part", part))
                .role(Role::Tab)
                .aria_label(name)
                .aria_selected(on)
                .tab_index(0)
                .relative()
                .map(|tab| if beside { tab.flex_none().w(u(TARGET)) } else { tab.flex_1().min_w_0() })
                .h(u(TARGET))
                .flex()
                .items_center()
                .justify_center()
                .rounded(u(10.))
                .text_size(u(20.))
                .cursor_pointer()
                .when(!on, |tab| tab.hover(move |tab| tab.bg(over)))
                .focus_visible(move |tab| tab.shadow(ring))
                .when(!on_phone(), |tab| tab.tooltip(tip(name)))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |picker, _, window, cx| picker.jump(part, window, cx)))
                .when(on, |tab| tab.child(spot.here()))
                .child(div().when(!on, |sign| sign.opacity(0.65)).child(sign))
                .test_support()
        });
        let tabs: Vec<_> = tabs.collect();
        div()
            .id("emoji-parts")
            .role(Role::TabList)
            .aria_label("Kinds of emoji")
            .relative()
            .flex()
            .map(|tabs| if beside { tabs.flex_none().flex_col() } else { tabs.w_full() })
            .child(spot.mark(fill, 10.))
            .children(tabs)
    }

    fn row(&self, at: usize, ring: bool, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let cells = match &self.rows[at] {
            Row::Cells(cells) => cells.clone(),
            Row::Head(part) => {
                let head = div().h(u(TARGET)).px(u(6.)).pb(u(6.)).flex().items_end();
                return head.small_words().text_color(look.muted).child(Self::part_name(*part)).into_any_element();
            }
        };
        let picker = cx.weak_entity();
        let took: Took = Rc::new(move |emoji, more, window, cx| {
            picker.update(cx, |picker, cx| picker.take(emoji, more, window, cx)).ok();
        });
        let board = self.session.read(cx).board();
        let marked = |emoji| self.message.zip(board).is_some_and(|(message, board)| board.reacted(message, emoji));
        let chosen = self.chosen().filter(|_| ring);
        let empty = cells.len()..self.across;
        let cells: Vec<_> = cells
            .map(|place| {
                let emoji = self.all[place].as_str();
                let over = cx.listener(move |picker, _: &gpui::MouseMoveEvent, _, cx| {
                    if picker.at != Some(place) {
                        picker.at = Some(place);
                        cx.notify();
                    }
                });
                emoji_button(&format!("emoji-{place}"), emoji, marked(emoji), look, &took)
                    .flex_1()
                    .when(chosen == Some(place), |one| one.aria_active_descendant().shadow(ring_inside(look)))
                    .on_mouse_move(over)
                    .test_support()
            })
            .collect();
        let empty = empty.map(|_| div().flex_1().min_w_0());
        div().h(u(TARGET)).w_full().flex().children(cells).children(empty).into_any_element()
    }

    fn footer(&self, look: &Look) -> Div {
        let shown = self.chosen().map(|at| self.all[at].as_str());
        div()
            .w_full()
            .h(u(TARGET))
            .px(u(6.))
            .flex()
            .items_center()
            .gap(u(10.))
            .border_t_1()
            .border_color(look.line)
            .map(|foot| match shown {
                Some(emoji) => foot.child(div().flex_none().text_size(u(26.)).line_height(u(32.)).child(emoji)).child(
                    div().flex_1().min_w_0().truncate().label_words().text_color(look.text).child(name_of(emoji)),
                ),
                None => foot.child(div().small_words().text_color(look.quiet).child(ADDS_MORE)),
            })
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let below = Space::of(window).narrow();
        let fits = if below { across(window_width(window) - 2. * SIDE - GUTTER, MOST_COLUMNS) } else { COLUMNS };
        if fits != self.across {
            self.across = fits;
            self.lay(cx);
        }
        let high = Space::of(window).height;
        let beside = kinds_beside(high, in_sheet(window));
        let tall = if beside { BESIDE } else { list_height(high, in_sheet(window), below) };
        let (ring, edge) = (window.last_input_was_keyboard(), ring_inside(&look));
        let list = match self.rows.is_empty() {
            true => div()
                .id("no-emoji")
                .role(Role::Status)
                .aria_label(NOTHING)
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .small_words()
                .text_color(look.muted)
                .child(NOTHING)
                .test_support()
                .into_any_element(),
            false => {
                let rows = cx.processor(move |picker, range: Range<usize>, _, cx| {
                    let look = look::of(cx).clone();
                    range.map(|row| picker.row(row, ring, &look, cx)).collect::<Vec<_>>()
                });
                uniform_list("emoji-rows", self.rows.len(), rows)
                    .track_scroll(&self.scroll)
                    .size_full()
                    .pr(u(GUTTER))
                    .into_any_element()
            }
        };
        let list = div()
            .id("emoji-grid")
            .role(Role::Group)
            .aria_label("Emoji")
            .track_focus(&self.grid)
            .on_key_down(cx.listener(Self::key))
            .relative()
            .w_full()
            .h(u(tall))
            .rounded(u(10.))
            .focus_visible(move |grid| grid.shadow(edge))
            .child(list)
            .child(self.glide.wheel())
            .child(Scrollbar::vertical(&self.scroll))
            .test_support();
        div()
            .id("emoji-picker")
            .capture_action(cx.listener(|picker, _: &MoveDown, _, cx| picker.step("down", cx)))
            .capture_action(cx.listener(|picker, _: &MoveUp, _, cx| picker.step("up", cx)))
            .capture_action(cx.listener(|picker, _: &MoveLeft, _, cx| picker.sideways("left", cx)))
            .capture_action(cx.listener(|picker, _: &MoveRight, _, cx| picker.sideways("right", cx)))
            .w_full()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(field("emoji-search", &self.search, "Search emoji").search())
            .map(|all| {
                let tabs = self.tabs(beside, window, &look, cx);
                let foot = (!on_phone()).then(|| self.footer(&look));
                if !beside {
                    return all.child(list).children(foot).child(tabs);
                }
                let main = div().flex_1().min_w_0().flex().flex_col().gap(u(MEET)).child(list).children(foot);
                all.child(div().flex().gap(u(MEET)).child(tabs).child(main))
            })
            .test_support()
    }
}

enum What {
    React { line: u64, message: i64, reply: Act },
    Write,
}

struct Picking {
    session: Entity<Session>,
    what: What,
    took: Took,
    picker: Entity<Picker>,
}

impl Focusable for Picking {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl Picking {
    fn writing(&self, look: &Look, cx: &App) -> Div {
        let draft = self.session.read(cx).draft.clone();
        let (ink, words) = if draft.is_empty() { (look.muted, "Your message".into()) } else { (look.text, draft) };
        div()
            .flex()
            .items_center()
            .gap(u(8.))
            .pl(u(4.))
            .child(div().flex_1().min_w_0().truncate().body_words().text_color(ink).child(words))
            .child(button("emoji-done", "Done").main().on_click(|_, window, cx| {
                layers::close(window, cx);
            }))
    }

    fn about(&self, line: &Line, reply: &Act, look: &Look, cx: &App) -> Div {
        let mine = self.session.read(cx).board().is_some_and(|board| board.mine(line));
        let whose = if mine { "You".to_string() } else { line.from.clone() };
        let (reply, text) = (reply.clone(), line.text.clone());
        let answer = button("sheet-reply", "Reply").icon("reply").wide().on_click(move |_, window, cx| {
            layers::close(window, cx);
            reply(window, cx);
        });
        let copies = button("copy-text", "Copy text").icon("copy").wide().on_click(move |_, window, cx| {
            copy(text.clone(), cx);
            undo::say("Message copied", cx);
            layers::close(window, cx);
        });
        let half = || div().flex_1().min_w_0();
        div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .pl(u(4.))
                    .child(div().flex_none().max_w(relative(0.4)).truncate().strong_words().child(whose))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .small_words()
                            .text_color(look.muted)
                            .child(line.text.clone()),
                    )
                    .child(icon_button("react-close", "x", "Close").plain().on_click(|_, window, cx| {
                        layers::close(window, cx);
                    })),
            )
            .child(div().flex().gap(u(8.)).child(half().child(answer)).child(half().child(copies)))
    }

    fn quick(&self, message: i64, look: &Look, window: &Window, cx: &App) -> Div {
        let took = self.took.clone();
        let took: Took = Rc::new(move |emoji, more, window, cx| {
            if !more {
                layers::close(window, cx);
            }
            took(emoji, more, window, cx);
        });
        let board = self.session.read(cx).board();
        let on = |emoji: &str| board.is_some_and(|board| board.reacted(message, emoji));
        let wide = if Space::of(window).narrow() { window_width(window) } else { WIDE } - 2. * SIDE;
        tray("pick", wide, None, on, look, &took)
    }

    fn who_reacted(&self, line: &Line, look: &Look, cx: &App) -> Option<AnyElement> {
        let me = self.session.read(cx).me();
        let all = line.reacts.iter().enumerate().map(|(at, react)| {
            let names = who(react, me);
            div()
                .id(("reacted", at))
                .role(Role::ListItem)
                .aria_label(format!("{} {names}", react.emoji))
                .flex()
                .items_start()
                .gap(u(8.))
                .child(div().flex_none().w(u(24.)).text_center().text_size(u(16.)).child(react.emoji.clone()))
                .child(div().flex_1().min_w_0().small_words().text_color(look.body).child(names))
        });
        let list = div()
            .id("who-reacted")
            .role(Role::List)
            .aria_label("Who reacted")
            .flex()
            .flex_col()
            .gap(u(6.))
            .px(u(4.))
            .pt(u(8.))
            .border_t_1()
            .border_color(look.line)
            .child(div().small_words().text_color(look.muted).child("Who reacted"))
            .children(all.collect::<Vec<_>>())
            .test_support();
        (!line.reacts.is_empty()).then(|| list.into_any_element())
    }
}

impl Render for Picking {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let body = div().w_full().p(u(SIDE)).flex().flex_col().gap(u(8.));
        let picker = self.picker.clone();
        if !in_sheet(window) {
            return body.child(picker);
        }
        match &self.what {
            What::Write => body.child(self.writing(&look, cx)).child(picker),
            What::React { line, message, reply } => {
                let board = self.session.read(cx).board();
                let Some(line) = board.and_then(|board| board.lines.iter().find(|one| one.id == *line)) else {
                    return body.child(picker);
                };
                body.child(self.about(line, reply, &look, cx))
                    .child(self.quick(*message, &look, window, cx))
                    .child(picker)
                    .children(self.who_reacted(line, &look, cx))
            }
        }
    }
}

fn open(title: String, what: What, took: Took, from: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> u64 {
    let session = room::session(cx);
    let (message, stays) = match &what {
        What::React { message, .. } => (Some(*message), false),
        What::Write => (None, in_sheet(window)),
    };
    let picker = cx.new(|cx| Picker::new(message, took.clone(), stays, window, cx));
    let view = cx.new(|cx| {
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        Picking { session, what, took, picker }
    });
    let beside = kinds_beside(Space::of(window).height, in_sheet(window));
    let (tall, wide) = if beside { (BESIDE - RAIL, WIDE + RAIL) } else { (TALLEST, WIDE) };
    let needed = window.rem_size() * ((tall + AROUND_LIST + EDGES) / 16.);
    let at = if from.top() >= needed { At::Above(from) } else { At::Under(from) };
    layers::panel(SharedString::from(title), view, at, wide, window, cx)
}

pub fn react(line: &Line, took: Took, reply: Act, from: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> u64 {
    let Some(message) = reactable(line) else { return 0 };
    let title = format!("React to {}", line.from);
    open(title, What::React { line: line.id, message, reply }, took, from, window, cx)
}

pub fn write(took: Took, from: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> u64 {
    open("Emoji".into(), What::Write, took, from, window, cx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::room::EMOJI;

    fn signs(all: &[&'static Emoji]) -> Vec<&'static str> {
        all.iter().map(|emoji| emoji.as_str()).collect()
    }

    #[test]
    fn the_room_takes_every_emoji_on_offer() {
        for text in ["👍", "❤️", "👨‍👩‍👧", "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}", "🇯🇵", "#️⃣"]
        {
            assert!(taken_by_the_room(text), "{text}");
        }
        for text in ["", "a", "ℹ️", "‼️", "\u{202e}", "\u{200d}", "hi 👍", "👍\u{202e}"] {
            assert!(!taken_by_the_room(text), "{text}");
        }
        assert!(EMOJI.iter().chain(&REACTIONS).all(|emoji| known(emoji).is_some_and(|one| one.as_str() == *emoji)));
        assert!(PARTS.iter().map(|part| part.all.len()).sum::<usize>() > 1500);
        assert!(PARTS.iter().flat_map(|part| &part.all).all(|emoji| !emoji.as_str().contains(' ')));
    }

    #[test]
    fn recent_emoji_start_with_the_usual_ones_and_put_the_last_used_first() {
        let usual = signs(&recent(""));
        assert_eq!((usual.len(), &usual[..8]), (RECENTS, &REACTIONS[..]));
        let kept = used(&used("", "🦊"), "😂");
        let now = signs(&recent(&kept));
        assert_eq!((now.len(), &now[..3]), (RECENTS, &["😂", "🦊", "👍"][..]));
        assert_eq!(now.iter().filter(|emoji| **emoji == "😂").count(), 1);
        assert_eq!(signs(&recent("nothing 🦊"))[0], "🦊");
    }

    #[test]
    fn the_best_match_comes_first() {
        let first = |words: &str| signs(&found(&plain(words))).first().copied();
        assert_eq!([first("fire"), first(":heart:"), first("Thumbs_up")], [Some("🔥"), Some("❤️"), Some("👍")]);
        assert_eq!([first("popc"), first("heart eyes"), first("qqq")], [Some("🍿"), Some("😍"), None]);
        assert_eq!((name_of("🍿").as_str(), name_of("x").as_str()), ("Popcorn", "Emoji"));
    }

    #[test]
    fn arrows_walk_over_the_headings() {
        let rows = laid(&[5, 3], 4, true);
        assert_eq!(rows, [Row::Head(0), Row::Cells(0..4), Row::Cells(4..5), Row::Head(1), Row::Cells(5..8)]);
        let go = |at, key| stepped(&rows, at, key);
        assert_eq!((go(None, "down"), go(None, "up"), go(Some(2), "up")), (Some(0), None, None));
        assert_eq!((go(Some(3), "down"), go(Some(4), "down"), go(Some(7), "down")), (Some(4), Some(5), Some(7)));
        assert_eq!((go(Some(7), "up"), go(Some(4), "right"), go(Some(7), "right")), (Some(4), Some(5), Some(7)));
        assert_eq!((go(Some(0), "left"), go(Some(5), "left")), (Some(0), Some(4)));
        assert_eq!((part_at(&rows, 0), part_at(&rows, 2), part_at(&rows, 3)), (Some(0), Some(0), Some(1)));
        assert_eq!((laid(&[0], 8, false), stepped(&[], None, "down")), (vec![], None));
    }

    #[test]
    fn the_picker_fits_into_a_small_window() {
        assert_eq!((list_height(560., false, false), list_height(860., false, false)), (TALLEST, TALLEST));
        assert_eq!((list_height(360., false, false), list_height(360., true, false)), (180., LEAST));
        assert_eq!(list_height(850., true, true), TALLEST_IN_SHEET);
        assert_eq!(PARTS.len() + 1, KINDS as usize);
        assert_eq!([436., 435.].map(|tall| kinds_beside(tall, false)), [true, false]);
        assert!(!kinds_beside(860., true));
    }
}
