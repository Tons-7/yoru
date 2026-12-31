use gpui::prelude::*;
use gpui::{App, Context, Div, FocusHandle, Focusable, KeystrokeEvent, Role, SharedString, Subscription, Window, div};
use gpui_kit::TestSupportExt as _;
use serde_json::Value;

use super::bits::{line, small, stack};
use super::own;
use crate::look::{self, Look, Words, u};
use crate::parts::button::button;
use crate::parts::controls::segments;
use crate::parts::{TARGET, layers, ring};
use crate::player::panels::keys::boxed;
use crate::rules::keys::{self, Action, GROUPS, Group, Keymap, LEAD, Modifiers, Pick, Press, RESET, keycaps};
use crate::state::undo;

const SCOPE_NOTE: &str = "Click the picture or tab to it first; a screen reader keeps its own keys elsewhere.";

fn in_player_only(saved: &str) -> bool {
    let saved: Value = serde_json::from_str(saved).unwrap_or_default();
    saved.get("scope").and_then(Value::as_str) == Some("player")
}

fn with_scope(saved: &str, player: bool) -> String {
    let mut whole: Value = serde_json::from_str(&Keymap::read(saved).saved()).unwrap_or_default();
    whole["scope"] = if player { "player" } else { "page" }.into();
    whole.to_string()
}

fn packed(saved: String) -> String {
    if Keymap::read(&saved) == Keymap::default() { String::new() } else { saved }
}

pub struct Keys {
    asking: Option<Action>,
    said: SharedString,
    focus: FocusHandle,
    _ears: [Subscription; 2],
}

impl Focusable for Keys {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Keys {
    pub fn open(window: &mut Window, cx: &mut App) {
        let kept = own::install(cx);
        let view = cx.new(|cx| {
            let (view, mine) = (cx.weak_entity(), window.window_handle());
            let caught = cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() == mine {
                    let _ = view.update(cx, |keys: &mut Self, cx| keys.caught(event, cx));
                }
            });
            let heard = cx.observe(&kept, |_, _, cx| cx.notify());
            Self { asking: None, said: SharedString::default(), focus: cx.focus_handle(), _ears: [caught, heard] }
        });
        layers::dialog("Keyboard shortcuts", view, 880., window, cx);
    }

    fn caught(&mut self, event: &KeystrokeEvent, cx: &mut Context<Self>) {
        let Some(action) = self.asking else { return };
        cx.stop_propagation();
        let stroke = &event.keystroke;
        let held = stroke.modifiers;
        let modifiers = Modifiers { shift: held.shift, ctrl: held.control, alt: held.alt, win: held.platform };
        let press = Press::new(&stroke.key, stroke.key_char.as_deref(), modifiers, false);
        let mut keymap = Keymap::read(&own::get(own::KEYS, cx));
        match keymap.pick(action, &press) {
            Pick::Waiting => {}
            Pick::Refused(words) => self.said = words.into(),
            Pick::Kept(words) => {
                self.said = words.into();
                self.asking = None;
            }
            Pick::Changed(words) => {
                self.said = self.keep(keymap.saved(), cx).unwrap_or(words.into());
                self.asking = None;
            }
        }
        cx.notify();
    }

    fn keep(&self, saved: String, cx: &mut App) -> Option<SharedString> {
        own::set(own::KEYS, &packed(saved), cx).err()
    }

    fn ask(&mut self, action: Action, cx: &mut Context<Self>) {
        self.asking = (self.asking != Some(action)).then_some(action);
        let keymap = Keymap::read(&own::get(own::KEYS, cx));
        self.said = self.asking.map(|action| keymap.ask(action)).unwrap_or_default().into();
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        let before = own::get(own::KEYS, cx);
        let mut keymap = Keymap::read(&before);
        keymap.reset();
        self.asking = None;
        self.said = self.keep(keymap.saved(), cx).unwrap_or(RESET.into());
        undo::offer(
            RESET,
            "keys",
            move |cx| {
                let _ = own::set(own::KEYS, &before, cx);
            },
            cx,
        );
        cx.notify();
    }

    fn action(&self, action: Action, keymap: &Keymap, look: &Look, cx: &mut Context<Self>) -> Div {
        let asked = self.asking == Some(action);
        let key = keymap.key(action);
        let hint = if key.is_empty() { "no key".to_string() } else { keymap.hint(action) };
        let (ring, over) = (ring(look), look.hover_row);
        let caps = if asked {
            vec![div().small_words().text_color(look.on_tint).child("Press a key")]
        } else if key.is_empty() {
            vec![div().small_words().text_color(look.muted).child("No key")]
        } else {
            keycaps(key).into_iter().map(|key| cap(key, look)).collect()
        };
        row(action.does(), look).children(action.fixed_key().map(|key| cap(keys::key_text(key), look))).child(
            div()
                .id(SharedString::from(format!("key-{}", action.id())))
                .role(Role::Button)
                .aria_label(format!("{}: {hint}. Change", action.does()))
                .aria_toggled(asked.into())
                .tab_index(0)
                .min_w(u(TARGET))
                .min_h(u(TARGET))
                .px(u(8.))
                .flex()
                .items_center()
                .justify_center()
                .gap(u(4.))
                .rounded(u(8.))
                .cursor_pointer()
                .when(asked, |all| all.bg(look.tint_strong))
                .when(!asked, |all| all.hover(move |all| all.bg(over)))
                .focus_visible(move |all| all.shadow(ring))
                .on_click(cx.listener(move |keys, _, _, cx| keys.ask(action, cx)))
                .children(caps)
                .test_support(),
        )
    }

    fn group(&self, group: &Group, keymap: &Keymap, look: &Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut rows: Vec<_> = group.actions.iter().map(|action| self.action(*action, keymap, look, cx)).collect();
        rows.extend(group.unchangeable.iter().map(|(does, key)| {
            row(does, look).child(div().px(u(8.)).small_words().text_color(look.muted).child(*key))
        }));
        let rows = rows.into_iter().enumerate().map(|(at, row)| if at == 0 { row.border_t_0() } else { row });
        let title = div()
            .id(group.title)
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(group.title)
            .strong_words()
            .text_color(look.text)
            .child(group.title);
        stack().gap(u(8.)).pb(u(20.)).child(title).child(boxed(look).pl(u(16.)).children(rows))
    }
}

fn cap(key: impl Into<SharedString>, look: &Look) -> gpui::Div {
    div()
        .min_w(u(28.))
        .h(u(28.))
        .px(u(8.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(u(6.))
        .border_1()
        .border_color(look.edge)
        .bg(look.control)
        .label_words()
        .text_color(look.control_text)
        .child(key.into())
}

fn row(does: &'static str, look: &Look) -> gpui::Div {
    div()
        .w_full()
        .min_h(u(48.))
        .flex()
        .items_center()
        .gap(u(8.))
        .border_t_1()
        .border_color(look.line)
        .child(div().flex_1().min_w_0().body_words().text_color(look.body).child(does))
}

impl Render for Keys {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let saved = own::get(own::KEYS, cx);
        let keymap = Keymap::read(&saved);
        let player = in_player_only(&saved);
        let made = GROUPS.iter().map(|group| self.group(group, &keymap, &look, cx).into_any_element());
        let made: Vec<_> = made.collect();
        let mut made = made.into_iter();
        let left: Vec<_> = made.by_ref().take(3).collect();
        let right: Vec<_> = made.collect();
        let wide = f32::from(window.viewport_size().width) / f32::from(window.rem_size()) * 16. >= 760.;
        let column = || div().min_w_0().when(wide, |all| all.flex_1()).when(!wide, |all| all.w_full());
        let words = if self.said.is_empty() { LEAD.into() } else { self.said.clone() };
        let view = cx.entity();
        let reset = if keymap.changed() { "Reset keys" } else { "Keys are as they came" };
        stack()
            .track_focus(&self.focus)
            .gap(u(12.))
            .child(
                div()
                    .id("keys-said")
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .min_h(u(20.))
                    .label_words()
                    .text_color(if self.said.is_empty() { look.muted } else { look.accent_text })
                    .child(words)
                    .test_support(),
            )
            .child(
                div()
                    .id("keys")
                    .w_full()
                    .max_h(window.viewport_size().height * 0.56)
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .flex()
                    .when(!wide, |all| all.flex_col())
                    .gap_x(u(32.))
                    .pr(u(8.))
                    .child(column().children(left))
                    .child(column().children(right)),
            )
            .child(
                line()
                    .justify_between()
                    .pt(u(12.))
                    .border_t_1()
                    .border_color(look.line)
                    .child(
                        line().w_auto().child(div().label_words().text_color(look.muted).child("Keys work")).child(
                            segments("keys-work", "Single keys work", player)
                                .part(false, "Anywhere on the page")
                                .part(true, "In the player only")
                                .on_change(move |player, _, cx| {
                                    let saved = with_scope(&own::get(own::KEYS, cx), player);
                                    view.update(cx, |keys, cx| {
                                        if let Some(why) = keys.keep(saved, cx) {
                                            keys.said = why;
                                        }
                                        cx.notify();
                                    });
                                }),
                        ),
                    )
                    .child(
                        button("keys-reset", reset)
                            .off((!keymap.changed()).then(|| reset.into()))
                            .on_click(cx.listener(|keys, _, _, cx| keys.back(cx))),
                    ),
            )
            .when(player, |all| all.child(small(SCOPE_NOTE, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_keys_work_is_kept_beside_the_keys() {
        let mut keymap = Keymap::default();
        keymap.set(Action::Mute, "u");
        let player = with_scope(&keymap.saved(), true);
        assert!(in_player_only(&player));
        assert_eq!(Keymap::read(&player).key(Action::Mute), "u");
        let back = with_scope(&player, false);
        assert!(!in_player_only(&back));
        assert_eq!(Keymap::read(&back).key(Action::Mute), "u");
    }

    #[test]
    fn keys_as_they_came_take_no_room() {
        assert_eq!(packed(Keymap::default().saved()), "");
        assert_eq!(packed("broken".into()), "");
        let player = with_scope("", true);
        assert_eq!(packed(player.clone()), player);
    }
}
