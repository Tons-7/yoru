use std::collections::BTreeMap;

use serde_json::{Value, json};
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
use unicode_script::{Script, UnicodeScript};

pub const REFRESH: &str = if cfg!(target_os = "macos") { "⌘R" } else { "F5" };
pub const FULL_WINDOW: &str = if cfg!(target_os = "macos") { "⌃⌘F" } else { "F11" };

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Play,
    Back5,
    Forward5,
    Back10,
    Forward10,
    Slower,
    Faster,
    FrameBack,
    FrameForward,
    Skip,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
    Voice,
    FullScreen,
    Focus,
    Subtitles,
    SubEarlier,
    SubLater,
    SubBigger,
    SubSmaller,
    Info,
    Screenshot,
    MarkStart,
    MarkEnd,
    Say,
    Chat,
}

use Action::*;

struct Shortcut {
    action: Action,
    id: &'static str,
    does: &'static str,
    key: &'static str,
    fixed: Option<&'static str>,
}

const fn shortcut(action: Action, id: &'static str, key: &'static str, does: &'static str) -> Shortcut {
    Shortcut { action, id, does, key, fixed: None }
}

const fn also(shortcut: Shortcut, fixed: &'static str) -> Shortcut {
    Shortcut { fixed: Some(fixed), ..shortcut }
}

const SHORTCUTS: [Shortcut; 29] = [
    also(shortcut(Play, "play", "k", "Play or pause"), " "),
    shortcut(Back5, "back5", "ArrowLeft", "Back 5 seconds"),
    shortcut(Forward5, "forward5", "ArrowRight", "Forward 5 seconds"),
    shortcut(Back10, "back10", "j", "Back 10 seconds"),
    shortcut(Forward10, "forward10", "l", "Forward 10 seconds; held, plays at 2×"),
    shortcut(Slower, "slower", "<", "Slower"),
    shortcut(Faster, "faster", ">", "Faster"),
    shortcut(FrameBack, "frameBack", ",", "One frame back, while paused"),
    shortcut(FrameForward, "frameForward", ".", "One frame forward, while paused"),
    shortcut(Skip, "skip", "s", "Skip the opening or ending, while the button shows"),
    shortcut(Next, "next", "n", "Next episode"),
    shortcut(Previous, "previous", "P", "Previous episode"),
    shortcut(VolumeUp, "volumeUp", "ArrowUp", "Volume up"),
    shortcut(VolumeDown, "volumeDown", "ArrowDown", "Volume down"),
    shortcut(Mute, "mute", "m", "Mute"),
    shortcut(Voice, "voice", "v", "Voice boost: off, medium, high"),
    shortcut(FullScreen, "fullscreen", "f", "Full screen"),
    shortcut(Focus, "focus", "t", "Focus: just the player"),
    shortcut(Subtitles, "subtitles", "c", "Subtitles: next track, then off"),
    shortcut(SubEarlier, "subEarlier", "z", "Subtitles earlier"),
    shortcut(SubLater, "subLater", "x", "Subtitles later"),
    also(shortcut(SubBigger, "subBigger", "+", "Bigger subtitles"), "="),
    shortcut(SubSmaller, "subSmaller", "-", "Smaller subtitles"),
    shortcut(Info, "info", "i", "Playback info"),
    shortcut(Screenshot, "screenshot", "g", "Screenshot"),
    shortcut(MarkStart, "markStart", "[", "Mark where the opening or ending starts"),
    shortcut(MarkEnd, "markEnd", "]", "Mark where it ends, and save it"),
    shortcut(Say, "say", "y", "Say something to the room"),
    shortcut(Chat, "chat", "h", "Show or hide the chat"),
];

const REPEATING: [Action; 7] = [Back5, Forward5, Back10, VolumeUp, VolumeDown, SubEarlier, SubLater];

pub struct Group {
    pub title: &'static str,
    pub actions: &'static [Action],
    pub unchangeable: &'static [(&'static str, &'static str)],
}

pub const GROUPS: [Group; 8] = [
    Group {
        title: "Playback",
        actions: &[Play, Back5, Forward5, Back10, Forward10, Slower, Faster, FrameBack, FrameForward],
        unchangeable: &[("Jump to that tenth of the episode", "0 to 9")],
    },
    Group { title: "Episodes", actions: &[Next, Previous, Skip], unchangeable: &[] },
    Group { title: "Skip times", actions: &[MarkStart, MarkEnd], unchangeable: &[] },
    Group { title: "Subtitles", actions: &[Subtitles, SubEarlier, SubLater, SubBigger, SubSmaller], unchangeable: &[] },
    Group { title: "Sound", actions: &[VolumeUp, VolumeDown, Mute, Voice], unchangeable: &[] },
    Group { title: "Picture", actions: &[FullScreen, Focus, Info, Screenshot], unchangeable: &[] },
    Group {
        title: "Watch together",
        actions: &[Say, Chat],
        unchangeable: &[("Send more than one reaction", "Shift + click")],
    },
    Group {
        title: "Anywhere",
        actions: &[],
        unchangeable: &[
            ("Search", "/"),
            ("Show or hide downloads", "D"),
            ("Show or hide this list", "?"),
            ("Close a panel or dialog", "Esc"),
        ],
    },
];

pub const LEAD: &str = "Choose a key to change it.";
pub const RESET: &str = "Every key is back to how it came";

impl Action {
    fn shortcut(self) -> &'static Shortcut {
        &SHORTCUTS[self as usize]
    }

    pub fn id(self) -> &'static str {
        self.shortcut().id
    }

    pub fn does(self) -> &'static str {
        self.shortcut().does
    }

    pub fn fixed_key(self) -> Option<&'static str> {
        self.shortcut().fixed
    }

    pub fn repeats(self) -> bool {
        REPEATING.contains(&self)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub win: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Press {
    pub key: String,
    pub place: Option<char>,
    pub shift: bool,
    pub command: bool,
    pub alt_gr: bool,
    pub held: bool,
}

impl Press {
    pub fn new(key: &str, typed: Option<&str>, modifiers: Modifiers, held: bool) -> Self {
        let typed = typed.filter(|text| one(text).is_some_and(|c| !c.is_control()));
        let Modifiers { shift, ctrl, alt, win } = modifiers;
        let alt_gr = alt && typed.is_some() && !win && (ctrl || cfg!(target_os = "macos"));
        let named = web_name(key);
        let key_text = named.clone().unwrap_or_else(|| typed.unwrap_or(key).to_string());
        let place = one(key).filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase());
        Self { key: key_text, place, shift, command: ctrl || alt || win, alt_gr, held }
    }

    fn written(&self) -> String {
        match one(&self.key) {
            Some(letter) if letter.is_ascii_alphabetic() && self.shift => letter.to_ascii_uppercase().into(),
            Some(letter) if letter.is_ascii_alphabetic() => letter.to_ascii_lowercase().into(),
            _ => self.key.clone(),
        }
    }

    fn blocked(&self) -> bool {
        self.command && !self.alt_gr
    }

    pub fn letter(&self) -> String {
        let place = self.place.filter(|_| !self.alt_gr && other_alphabet(&self.key));
        place.map_or_else(|| self.key.to_lowercase(), String::from)
    }

    fn tenth(&self) -> Option<u8> {
        let digit = |c: char| c.to_digit(10).map(|n| n as u8);
        let printed = one(&self.key).and_then(digit);
        printed.or_else(|| self.place.filter(|_| !self.shift && !self.alt_gr).and_then(digit))
    }
}

fn one(text: &str) -> Option<char> {
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

fn web_name(key: &str) -> Option<String> {
    let name = match key {
        "space" => " ",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "insert" => "Insert",
        "delete" => "Delete",
        "backspace" => "Backspace",
        "enter" => "Enter",
        "tab" => "Tab",
        "escape" => "Escape",
        _ => {
            let number: u8 = key.strip_prefix('f')?.parse().ok()?;
            return Some(format!("F{number}"));
        }
    };
    Some(name.to_string())
}

fn other_alphabet(key: &str) -> bool {
    one(key).is_some_and(|c| c.general_category_group() == GeneralCategoryGroup::Letter && c.script() != Script::Latin)
}

const NAMED: [&str; 11] = [
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Insert",
    "Delete",
    "Backspace",
];

fn usable(key: &str) -> bool {
    let function = || key.strip_prefix('F').is_some_and(|n| (1..=12).any(|known: u8| n == known.to_string()));
    one(key).is_some_and(|c| c.len_utf16() == 1) || NAMED.contains(&key) || function()
}

pub const PANELS: [(&str, &str); 5] = [
    ("Episodes panel", "E"),
    ("Audio & subtitles", "A"),
    ("Player settings", "O"),
    ("Picture in picture", "W"),
    ("Choose release", "R"),
];

pub const LEAVES: (&str, &str) = ("Leave the player", "Backspace");

fn panel_of(key: &str) -> Option<&'static str> {
    let panel = PANELS.iter().find(|(_, letter)| letter.to_lowercase() == key).map(|(does, _)| *does);
    panel.or((key == LEAVES.1).then_some(LEAVES.0))
}

fn reserved(key: &str) -> Option<&'static str> {
    match key {
        "/" => Some("Search"),
        "d" | "D" => Some("Downloads"),
        "?" => Some("this list"),
        "Escape" => Some("closing panels"),
        "Tab" => Some("moving between controls"),
        "Enter" => Some("pressing buttons"),
        "F5" => Some("refreshing the page"),
        "F6" => Some("moving to the next area"),
        "F11" => Some("the full screen window"),
        _ => one(key).filter(char::is_ascii_digit).map(|_| "jumping through the episode"),
    }
}

pub fn keycaps(key: &str) -> Vec<String> {
    let shown = match key {
        "" => "None",
        " " => "Space",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        _ => match one(key) {
            Some(letter) if letter.is_ascii_uppercase() => return vec!["Shift".into(), key.into()],
            Some(letter) if letter.len_utf16() == 1 => return vec![key.to_uppercase()],
            _ => key,
        },
    };
    vec![shown.into()]
}

pub fn key_text(key: &str) -> String {
    keycaps(key).join("+")
}

fn with_signs(keys: &str) -> String {
    let own = keys.replace("Ctrl + Shift + Tab", "⌃⇧Tab").replace("Ctrl + Tab", "⌃Tab").replace("Backspace", "Delete");
    let signs = [("Ctrl", "⌘"), ("Shift", "⇧"), ("Alt", "⌥")];
    signs.into_iter().fold(own, |text, (word, sign)| {
        [" + ", "+", " "].into_iter().fold(text, |text, between| text.replace(&format!("{word}{between}"), sign))
    })
}

fn on_a_mac(key: &str) -> &str {
    if key == "backspace" { "delete" } else { key }
}

pub fn as_labelled_here(key: &str) -> &str {
    if cfg!(target_os = "macos") { on_a_mac(key) } else { key }
}

pub fn as_written_here(keys: &str) -> String {
    if cfg!(target_os = "macos") { with_signs(keys) } else { keys.to_string() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Do(Action),
    HoldFast,
    Tenth(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Waiting,
    Kept(String),
    Refused(String),
    Changed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keymap {
    own: BTreeMap<String, String>,
    player_only: bool,
}

impl Keymap {
    pub fn read(saved: &str) -> Self {
        let saved: Value = serde_json::from_str(saved).unwrap_or_default();
        let keys = saved.get("keys").and_then(Value::as_object).into_iter().flatten();
        let free = |(id, key): (&String, &Value)| {
            let key = key.as_str().filter(|key| reserved(key).is_none())?;
            Some((id.clone(), key.to_string()))
        };
        Self {
            own: keys.filter_map(free).collect(),
            player_only: saved.get("scope").and_then(Value::as_str) == Some("player"),
        }
    }

    pub fn saved(&self) -> String {
        json!({ "keys": self.own, "scope": if self.player_only { "player" } else { "page" } }).to_string()
    }

    pub fn changed(&self) -> bool {
        !self.own.is_empty()
    }

    pub fn player_only(&self) -> bool {
        self.player_only
    }

    pub fn reset(&mut self) -> Self {
        let before = self.clone();
        self.own.clear();
        before
    }

    pub fn key(&self, action: Action) -> &str {
        let Shortcut { id, key, .. } = action.shortcut();
        match self.own.get(*id) {
            Some(own) if !own.is_empty() => own,
            _ if self.own.iter().any(|(other, own)| other != id && own == key) => "",
            _ => key,
        }
    }

    pub fn hint(&self, action: Action) -> String {
        key_text(self.key(action))
    }

    pub fn holder(&self, key: &str, except: Option<Action>) -> Option<Action> {
        let holds = |s: &&Shortcut| self.key(s.action) == key || s.fixed == Some(key);
        SHORTCUTS.iter().filter(|s| Some(s.action) != except).find(holds).map(|s| s.action)
    }

    pub fn set(&mut self, action: Action, key: &str) {
        if let Some(holder) = self.holder(key, Some(action)) {
            self.own.insert(holder.id().into(), self.key(action).to_string());
        }
        self.own.insert(action.id().into(), key.into());
    }

    pub fn action(&self, press: &Press) -> Option<Action> {
        let find = |key: &str| self.holder(key, None);
        let key = press.written();
        let small = key.to_lowercase();
        let typed = find(&key).or_else(|| find(&small));
        if typed.is_some() || press.alt_gr || !other_alphabet(&key) {
            return typed;
        }
        let letter = press.place.filter(char::is_ascii_alphabetic)?.to_string();
        let large = press.shift.then(|| find(&letter.to_uppercase())).flatten();
        large.or_else(|| find(&letter))
    }

    pub fn hear(&self, press: &Press) -> Option<Heard> {
        if press.blocked() {
            return None;
        }
        match self.action(press) {
            None => press.tenth().map(Heard::Tenth),
            Some(Forward10) if press.held => Some(Heard::HoldFast),
            Some(action) if press.held && !action.repeats() => None,
            Some(action) => Some(Heard::Do(action)),
        }
    }

    pub fn ask(&self, action: Action) -> String {
        format!("Press the new key for {}, or Esc to keep {}", action.does().to_lowercase(), self.hint(action))
    }

    pub fn pick(&mut self, action: Action, press: &Press) -> Pick {
        if ["Shift", "Control", "Alt", "Meta", "CapsLock", "AltGraph"].contains(&press.key.as_str()) {
            return Pick::Waiting;
        }
        if press.key == "Escape" {
            return Pick::Kept(format!("{} keeps {}", action.does(), self.hint(action)));
        }
        if press.blocked() {
            return Pick::Refused("One key on its own, without Ctrl, Alt or ⌘".into());
        }
        let key = press.written();
        if !usable(&key) {
            return Pick::Refused("That key can't be used here; try another".into());
        }
        let fixed = || SHORTCUTS.iter().find(|s| s.fixed == Some(&key)).map(|s| s.does.to_lowercase());
        if let Some(purpose) = reserved(&key).map(String::from).or_else(fixed) {
            return Pick::Refused(format!("{} is kept for {purpose}; try another", key_text(&key)));
        }
        let holder = self.holder(&key, Some(action));
        self.set(action, &key);
        let said = format!("{}: {}", action.does(), key_text(&key));
        Pick::Changed(match holder {
            None => match panel_of(&key) {
                Some(panel) => format!("{said}. {panel} has no key now"),
                None => said,
            },
            Some(other) if self.key(other).is_empty() => format!("{said}. {} has no key now", other.does()),
            Some(other) => format!("{said}. {} took {} in its place", other.does(), self.hint(other)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, win: false };
    const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false, win: false };
    const ALT_GR: Modifiers = Modifiers { shift: false, ctrl: true, alt: true, win: false };

    #[test]
    fn a_mac_shows_its_own_signs() {
        assert_eq!(["Ctrl K", "Ctrl+C", "Ctrl Shift T"].map(with_signs), ["⌘K", "⌘C", "⌘⇧T"]);
        assert_eq!(["Ctrl + 1 to 5", "Alt+Home", "Shift + D"].map(with_signs), ["⌘1 to 5", "⌥Home", "⇧D"]);
        assert_eq!(with_signs("Ctrl + Tab, Ctrl + Shift + Tab"), "⌃Tab, ⌃⇧Tab");
        assert_eq!(["Shift", "Delete", "F6"].map(with_signs), ["Shift", "Delete", "F6"]);
        assert_eq!((with_signs("Backspace").as_str(), on_a_mac("backspace"), on_a_mac("k")), ("Delete", "delete", "k"));
    }

    fn press(key: &str) -> Press {
        Press::new(key, Some(key).filter(|k| k.chars().count() == 1), Modifiers::default(), false)
    }

    fn with(key: &str, typed: &str, modifiers: Modifiers) -> Press {
        Press::new(key, Some(typed), modifiers, false)
    }

    #[test]
    fn every_action_is_in_its_own_place_and_in_one_group() {
        for (place, shortcut) in SHORTCUTS.iter().enumerate() {
            assert_eq!(shortcut.action as usize, place, "{}", shortcut.id);
            let groups = GROUPS.iter().filter(|g| g.actions.contains(&shortcut.action)).count();
            assert_eq!(groups, 1, "{}", shortcut.id);
        }
    }

    #[test]
    fn keys_do_what_they_say() {
        let keys = Keymap::default();
        assert_eq!(keys.hear(&press("k")), Some(Heard::Do(Play)));
        assert_eq!(keys.hear(&press("space")), Some(Heard::Do(Play)));
        assert_eq!(keys.hear(&press("left")), Some(Heard::Do(Back5)));
        assert_eq!(keys.hear(&press("=")), Some(Heard::Do(SubBigger)));
        assert_eq!(keys.hear(&press("p")), None);
        assert_eq!(keys.hear(&with("p", "P", SHIFT)), Some(Heard::Do(Previous)));
        assert_eq!(keys.hear(&with("k", "K", SHIFT)), Some(Heard::Do(Play)));
        assert_eq!(keys.hear(&press("K")), Some(Heard::Do(Play)));
        assert_eq!(keys.hear(&with("k", "k", CTRL)), None);
        assert_eq!(keys.hear(&press("7")), Some(Heard::Tenth(7)));
        assert_eq!(keys.hear(&press("q")), None);
    }

    #[test]
    fn other_alphabets_use_the_place_of_the_key() {
        let keys = Keymap::default();
        assert_eq!(keys.hear(&with("k", "л", Modifiers::default())), Some(Heard::Do(Play)));
        assert_eq!(keys.hear(&with("p", "З", SHIFT)), Some(Heard::Do(Previous)));
        assert_eq!(keys.hear(&with("k", "л", ALT_GR)), None);
        assert_eq!(keys.hear(&with("8", "[", ALT_GR)), Some(Heard::Do(MarkStart)));
        assert_eq!(keys.hear(&with("1", "&", Modifiers::default())), Some(Heard::Tenth(1)));
        assert_eq!(keys.hear(&with("k", "é", Modifiers::default())), None);
    }

    #[test]
    fn held_keys_repeat_only_where_it_helps() {
        let keys = Keymap::default();
        let held = |key: &str| keys.hear(&Press { held: true, ..press(key) });
        assert_eq!(held("l"), Some(Heard::HoldFast));
        assert_eq!(held("j"), Some(Heard::Do(Back10)));
        assert_eq!(held("m"), None);
    }

    #[test]
    fn a_taken_key_swaps() {
        let mut keys = Keymap::default();
        let said = keys.pick(Mute, &press("k"));
        assert_eq!(said, Pick::Changed("Mute: K. Play or pause took M in its place".into()));
        assert_eq!((keys.key(Mute), keys.key(Play)), ("k", "m"));
        assert_eq!(Keymap::read(&keys.saved()), keys);
        let before = keys.reset();
        assert_eq!((keys.key(Mute), keys.changed(), before.changed()), ("m", false, true));
    }

    #[test]
    fn some_keys_cannot_be_taken() {
        let mut keys = Keymap::default();
        let mut refused = |press: Press| match keys.pick(Mute, &press) {
            Pick::Refused(why) => why,
            other => format!("{other:?}"),
        };
        assert_eq!(refused(press("d")), "D is kept for Downloads; try another");
        assert_eq!(refused(press("space")), "Space is kept for play or pause; try another");
        assert_eq!(refused(press("4")), "4 is kept for jumping through the episode; try another");
        assert_eq!(refused(press("f11")), "F11 is kept for the full screen window; try another");
        assert_eq!(Keymap::read(r#"{"keys":{"mute":"F5"}}"#).key(Mute), "m");
        assert_eq!(refused(with("b", "b", CTRL)), "One key on its own, without Ctrl, Alt or ⌘");
        assert_eq!(refused(press("f13")), "That key can't be used here; try another");
        assert_eq!(keys.pick(Mute, &press("escape")), Pick::Kept("Mute keeps M".into()));
        assert_eq!(keys, Keymap::default());
    }

    #[test]
    fn a_broken_file_gives_the_usual_keys() {
        for odd in ["", "null", "5", "[]", "{", r#"{"keys":null}"#, r#"{"keys":{"mute":4}}"#] {
            assert_eq!(Keymap::read(odd), Keymap::default(), "{odd}");
        }
        let saved = r#"{"keys":{"play":"m"},"scope":"player"}"#;
        assert_eq!(Keymap::read(saved).saved(), saved);
        assert_eq!(Keymap::read(saved).hint(Mute), "None");
    }
}
