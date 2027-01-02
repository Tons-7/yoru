use gpui::prelude::*;
use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, Global, KeyDownEvent, Keystroke, Role, SharedString,
    Subscription, Toggled, Window, div, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::kept;
use super::{keymap, window_width};
use crate::look::{self, Look, Words as _, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::controls::{field, segments};
use crate::parts::{TARGET, layers, ring_inside};
use crate::rules::keys::{
    Action, FULL_WINDOW, GROUPS, Group, Keymap, LEAD, LEAVES, Modifiers, PANELS, Pick, Press, REFRESH, RESET,
    as_written_here, key_text, keycaps,
};
use crate::state::undo;

pub const KEYS: &str = "yoru.keys";
const TITLE: &str = "Keyboard shortcuts";
const WIDTH: f32 = 880.;
const TWO_FROM: f32 = 760.;
const PLAYER_HINT: &str = "Click the picture or tab to it first; a screen reader keeps its own keys elsewhere.";
const NOTHING: &str = "No key does that.";

type Fixed = (&'static str, &'static str);

const PLAYER: [Fixed; 2] = [("Press the skip button or the end card", "Enter"), LEAVES];

const CARDS: [Fixed; 16] = [
    ("Open or play", "Enter"),
    ("Play", "P"),
    ("Open in a new tab", "Ctrl + Enter"),
    ("Info", "I"),
    ("Watched", "W"),
    ("Up next", "U"),
    ("Download", "Shift + D"),
    ("Status", "L"),
    ("Score", "R"),
    ("Favourite", "F"),
    ("Alert me", "A"),
    ("Keep", "K"),
    ("Select", "Space"),
    ("Copy link", "Ctrl + C"),
    ("Remove", "Delete"),
    ("All choices", "Shift + F10"),
];

const APP: [Fixed; 12] = [
    ("Search", "Ctrl + K"),
    ("Home, Library, Browse, Schedule, Downloads", "Ctrl + 1 to 5"),
    ("Settings", "Ctrl + ,"),
    ("Back and forward", "Alt + ← →"),
    ("Refresh this page", REFRESH),
    ("Next area: page, menu, title bar, small player", "F6"),
    ("Full screen window", FULL_WINDOW),
    ("New tab, close tab", "Ctrl + T, W"),
    ("Open the closed tab again", "Ctrl + Shift + T"),
    ("Next and previous tab", "Ctrl + Tab, Ctrl + Shift + Tab"),
    ("Size of everything", "Ctrl + − 0"),
    ("Undo", "Ctrl + Z"),
];

struct Shown(u64);

impl Global for Shown {}

pub fn close(window: &mut Window, cx: &mut App) -> bool {
    let before = cx.try_global::<Shown>().map(|shown| shown.0);
    before.is_some_and(|id| layers::close_one(id, window, cx))
}

pub fn open(window: &mut Window, cx: &mut App) {
    if close(window, cx) {
        return;
    }
    let view = cx.new(|cx| Shortcuts::new(window, cx));
    let id = layers::dialog(TITLE, view, WIDTH, window, cx);
    cx.set_global(Shown(id));
}

fn save(keys: &Keymap, cx: &mut App) {
    kept::keep(KEYS, &keys.saved(), cx);
    cx.refresh_windows();
}

fn press_of(stroke: &Keystroke) -> Press {
    let held = &stroke.modifiers;
    let modifiers = Modifiers { shift: held.shift, ctrl: held.control, alt: held.alt, win: held.platform };
    Press::new(&stroke.key, stroke.key_char.as_deref(), modifiers, false)
}

fn fits(typed: &str, does: &str, key: &str) -> bool {
    let typed = typed.trim().to_lowercase();
    typed.is_empty() || key.to_lowercase() == typed || typed.chars().count() > 1 && does.to_lowercase().contains(&typed)
}

fn left_over((does, letter): Fixed, keys: &Keymap) -> Fixed {
    let key = if letter.len() == 1 { letter.to_lowercase() } else { letter.to_string() };
    (does, if keys.holder(&key, None).is_some() { "None" } else { letter })
}

struct Shortcuts {
    focus: FocusHandle,
    search: Entity<InputState>,
    typed: String,
    asking: Option<Action>,
    said: SharedString,
    ear: Option<Subscription>,
}

impl Focusable for Shortcuts {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Shortcuts {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search keys"));
        cx.subscribe(&search, |view, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.typed = search.read(cx).value().to_string();
                cx.notify();
            }
        })
        .detach();
        let focus = cx.focus_handle();
        Self { focus, search, typed: String::new(), asking: None, said: SharedString::default(), ear: None }
    }

    fn ask(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.asking == Some(action) {
            return self.stop(SharedString::default(), cx);
        }
        self.asking = Some(action);
        self.said = keymap(cx).ask(action).into();
        let view = cx.weak_entity();
        self.ear = Some(cx.intercept_keystrokes(move |event, _, cx| {
            cx.stop_propagation();
            let press = press_of(&event.keystroke);
            view.update(cx, |view, cx| view.hear(&press, cx)).ok();
        }));
        cx.notify();
    }

    fn stop(&mut self, said: SharedString, cx: &mut Context<Self>) {
        (self.asking, self.said) = (None, said);
        let ear = self.ear.take();
        cx.defer(move |_| drop(ear));
        cx.notify();
    }

    fn hear(&mut self, press: &Press, cx: &mut Context<Self>) {
        let Some(action) = self.asking else { return };
        let mut keys = keymap(cx);
        match keys.pick(action, press) {
            Pick::Waiting => {}
            Pick::Kept(said) => self.stop(said.into(), cx),
            Pick::Refused(said) => {
                self.said = said.into();
                cx.notify();
            }
            Pick::Changed(said) => {
                save(&keys, cx);
                self.stop(said.into(), cx);
            }
        }
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        let mut keys = keymap(cx);
        let before = keys.reset();
        save(&keys, cx);
        self.stop(RESET.into(), cx);
        undo::offer(RESET, "keys", move |cx| save(&before, cx), cx);
    }

    fn change(&self, action: Action, keys: &Keymap, look: &Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let asking = self.asking == Some(action);
        let (ring, over) = (ring_inside(look), look.control);
        let ask = cx.listener(move |view, _: &gpui::ClickEvent, _, cx| {
            cx.stop_propagation();
            view.ask(action, cx);
        });
        let caps = keycaps(keys.key(action)).into_iter().map(|key| cap(key, look));
        div()
            .id(SharedString::from(format!("key-{}", action.id())))
            .role(Role::Button)
            .aria_label(format!("{}: {}. Change", action.does(), keys.hint(action)))
            .aria_toggled(if asking { Toggled::True } else { Toggled::False })
            .tab_index(0)
            .flex()
            .items_center()
            .justify_end()
            .gap(u(4.))
            .min_w(u(TARGET))
            .h(u(TARGET))
            .px(u(6.))
            .rounded(u(8.))
            .cursor_pointer()
            .hover(move |key| key.bg(over))
            .focus_visible(move |key| key.shadow(ring))
            .on_click(ask)
            .map(|key| match asking {
                true => {
                    key.bg(look.tint_strong).child(div().small_words().text_color(look.on_tint).child("Press a key"))
                }
                false => key.children(caps),
            })
            .test_support()
    }

    fn row(&self, does: &str, keys: impl IntoElement, look: &Look) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(u(12.))
            .min_h(u(TARGET))
            .pl(u(8.))
            .border_b_1()
            .border_color(look.line)
            .child(div().flex_1().min_w_0().py(u(8.)).body_words().text_color(look.body).child(does.to_string()))
            .child(div().flex().flex_none().items_center().gap(u(4.)).child(keys))
    }

    fn fixed(&self, (does, key): Fixed, look: &Look) -> Div {
        self.row(does, div().pr(u(6.)).child(cap(as_written_here(key), look)), look)
    }

    fn group(&self, group: &Group, keys: &Keymap, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        let found = |action: &&Action| {
            let fixed = action.fixed_key().map(key_text).unwrap_or_default();
            fits(&self.typed, action.does(), &keys.hint(**action)) || fits(&self.typed, "", &fixed) && !fixed.is_empty()
        };
        let mut rows: Vec<Div> = Vec::new();
        for action in group.actions.iter().filter(found) {
            let own = self.change(*action, keys, look, cx);
            let fixed = action.fixed_key().map(|key| cap(key_text(key), look));
            rows.push(self.row(action.does(), div().flex().items_center().gap(u(4.)).children(fixed).child(own), look));
        }
        let fixed = group.unchangeable.iter().filter(|(does, key)| fits(&self.typed, does, key));
        rows.extend(fixed.map(|one| self.fixed(*one, look)));
        titled(group.title, rows, look)
    }

    fn list(&self, title: &'static str, all: &[Fixed], look: &Look) -> Option<Div> {
        let found = all.iter().filter(|(does, key)| fits(&self.typed, does, key));
        titled(title, found.map(|one| self.fixed(*one, look)).collect(), look)
    }
}

fn titled(title: &'static str, rows: Vec<Div>, look: &Look) -> Option<Div> {
    let last = rows.len().checked_sub(1)?;
    let rows = rows.into_iter().enumerate().map(|(at, row)| if at == last { row.border_b_0() } else { row });
    let title = div()
        .id(title)
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(title)
        .pb(u(8.))
        .strong_words()
        .text_color(look.text)
        .child(title);
    Some(div().pb(u(20.)).child(title).child(boxed(look).children(rows)))
}

pub fn boxed(look: &Look) -> Div {
    div().px(u(8.)).rounded(u(12.)).border_1().border_color(look.line).bg(look.control.opacity(0.35))
}

fn cap(key: String, look: &Look) -> Div {
    div()
        .min_w(u(28.))
        .px(u(8.))
        .py(u(3.))
        .rounded(u(6.))
        .bg(look.control)
        .border_1()
        .border_color(look.line)
        .flex()
        .justify_center()
        .small_words()
        .text_color(look.text)
        .child(key)
}

impl Render for Shortcuts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let keys = keymap(cx);
        let scope = serde_json::from_str::<serde_json::Value>(&keys.saved()).ok();
        let player_only = scope.is_some_and(|saved| saved["scope"] == "player");
        let panels: Vec<Fixed> = PANELS.into_iter().chain(PLAYER).map(|one| left_over(one, &keys)).collect();
        let mut groups: Vec<Option<Div>> = GROUPS.iter().map(|group| self.group(group, &keys, &look, cx)).collect();
        let anywhere = groups.pop().flatten();
        let mut playing = [groups, Vec::new()];
        playing[1] = playing[0].split_off(3);
        playing[0].push(self.list("Panels", &panels, &look));
        let around = [
            vec![anywhere, self.list("The whole app", &APP, &look)],
            vec![self.list("Shows and episodes", &CARDS, &look)],
        ];
        let video = nav::yoru(cx).read(cx).desk.video().is_some();
        let (first, second) = if video { (playing, around) } else { (around, playing) };
        let [mut left, mut right] = first;
        let [then_left, then_right] = second;
        left.extend(then_left);
        right.extend(then_right);
        let nothing = left.iter().chain(&right).all(Option::is_none);
        let two = window_width(window) >= TWO_FROM;
        let column = |groups: Vec<Option<Div>>| div().flex_1().min_w_0().children(groups.into_iter().flatten());
        let reset = cx.listener(|view, _: &gpui::ClickEvent, _, cx| view.reset(cx));
        let search = self.search.clone();
        let as_came = (!keys.changed()).then(|| SharedString::from("Keys are as they came"));
        let choose = move |only: bool, _: &mut Window, cx: &mut App| {
            let mut saved: serde_json::Value = serde_json::from_str(&keymap(cx).saved()).unwrap_or_default();
            saved["scope"] = if only { "player" } else { "page" }.into();
            save(&Keymap::read(&saved.to_string()), cx);
        };
        let said = if self.said.is_empty() { LEAD.into() } else { self.said.clone() };
        let ink = if self.said.is_empty() { look.muted } else { look.accent_text };
        div()
            .track_focus(&self.focus)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let typing = search.focus_handle(cx).is_focused(window);
                if !typing && event.keystroke.key_char.as_deref() == Some("?") {
                    cx.stop_propagation();
                    open(window, cx);
                }
            })
            .flex()
            .flex_col()
            .gap(u(12.))
            .child(
                div()
                    .id("keys-said")
                    .role(Role::Status)
                    .aria_label(said.clone())
                    .min_h(u(20.))
                    .body_words()
                    .text_color(ink)
                    .child(said)
                    .test_support(),
            )
            .child(field("keys-search", &self.search, "Search keys").search())
            .child(div().flex().when(!two, |all| all.flex_col()).gap_x(u(24.)).child(column(left)).child(column(right)))
            .when(nothing, |all| all.child(div().body_words().text_color(look.muted).child(NOTHING)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(u(12.))
                    .pt(u(12.))
                    .border_t(px(1.))
                    .border_color(look.line)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(u(12.))
                            .child(div().body_words().text_color(look.muted).child("Player keys work"))
                            .child(
                                segments("keys-scope", "Player keys work", player_only)
                                    .part(false, "Also in its panels")
                                    .part(true, "On the picture only")
                                    .on_change(choose),
                            ),
                    )
                    .child(button("keys-reset", "Reset keys").icon("rotate-ccw").off(as_came).on_click(reset)),
            )
            .when(player_only, |all| all.child(div().small_words().text_color(look.muted).child(PLAYER_HINT)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_found_by_what_they_do_or_by_the_key_itself() {
        assert!(fits("", "Mute", "M") && fits("mut", "Mute", "M") && fits("m", "Mute", "M"));
        assert!(!fits("m", "Volume up", "↑"));
        assert!(fits("VOLUME", "Volume up", "↑"));
    }

    #[test]
    fn a_key_given_away_is_gone_from_its_old_row() {
        let press = |key: &str, shift: bool| {
            let typed = (key.len() == 1).then(|| if shift { key.to_uppercase() } else { key.to_string() });
            Press::new(key, typed.as_deref(), Modifiers { shift, ..Modifiers::default() }, false)
        };
        let mut keys = Keymap::default();
        assert_eq!(left_over(LEAVES, &keys), LEAVES);
        assert_eq!(left_over(PANELS[0], &keys), PANELS[0]);

        assert!(matches!(keys.pick(Action::Mute, &press("backspace", false)), Pick::Changed(said)
            if said.ends_with("Leave the player has no key now")));
        assert_eq!(left_over(LEAVES, &keys).1, "None");

        assert!(matches!(keys.pick(Action::Mute, &press("e", true)), Pick::Changed(said) if said == "Mute: Shift+E"));
        assert_eq!(left_over(PANELS[0], &keys), PANELS[0]);
        assert_eq!(left_over(LEAVES, &keys), LEAVES);

        assert!(matches!(keys.pick(Action::Mute, &press("e", false)), Pick::Changed(said)
            if said.ends_with("Episodes panel has no key now")));
        assert_eq!(left_over(PANELS[0], &keys).1, "None");
    }

    #[test]
    fn a_press_is_read_with_its_letter() {
        let stroke = Keystroke { key: "p".into(), key_char: Some("P".into()), ..Keystroke::default() };
        let stroke = Keystroke { modifiers: gpui::Modifiers { shift: true, ..Default::default() }, ..stroke };
        let mut keys = Keymap::default();
        assert!(matches!(keys.pick(Action::Mute, &press_of(&stroke)), Pick::Changed(_)));
        assert_eq!(keys.key(Action::Mute), "P");
    }
}
