use gpui::prelude::*;
use gpui::{App, Context, Role, SharedString, Window, div, px};
use gpui_kit::TestSupportExt as _;

use super::Device;
use crate::look::{self, Words, u};
use crate::parts::button::{button, icon_button};
use crate::parts::layers::{self, Question};
use crate::parts::settle::arrives;
use crate::parts::{Space, below, toast};
use crate::rules::activity::size;
use crate::rules::library::{count_of, grouped};
use crate::state::saved::{self, Group, Key, Stored};

pub const ROOM: f32 = 112.;
const HEIGHT: f32 = 64.;
const RISES: f32 = 12.;
const MANY: usize = 5;

pub fn ask_to_remove(count: usize, run: impl Fn(&mut App) + 'static, window: &mut Window, cx: &mut App) {
    let what = count_of(count as i64, "episode");
    let question = Question {
        title: format!("Remove {what} from this device?").into(),
        words: "Only from this device. What the PC has stays.".into(),
        yes: format!("Remove {what}").into(),
        no: "Cancel".into(),
        red: true,
    };
    layers::ask(question, move |_, cx| run(cx), window, cx);
}

pub fn picked_words(count: usize, bytes: i64) -> String {
    let count = grouped(count as i64);
    if bytes > 0 { format!("{count} selected · {}", size(bytes)) } else { format!("{count} selected") }
}

pub fn needs_asking(picked: &[Key], groups: &[Group]) -> bool {
    let whole =
        |group: &Group| group.episodes.len() > 1 && group.episodes.iter().all(|one| picked.contains(&one.key()));
    picked.len() > MANY || groups.iter().any(whole)
}

impl Device {
    pub fn is_picking(&self) -> bool {
        self.picked.on
    }

    pub fn stop_picking(&mut self, cx: &mut Context<Self>) {
        self.picked.stop();
        cx.notify();
    }

    pub(super) fn pick(&mut self, keys: &[Key], cx: &mut Context<Self>) {
        if self.picked.has_all(keys) {
            keys.iter().for_each(|key| self.picked.toggle(key));
        } else {
            self.picked.all(keys);
        }
        cx.notify();
    }

    fn remove_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keys: Vec<Key> = self.picked.keys.iter().copied().collect();
        let device = cx.weak_entity();
        let asks = needs_asking(&keys, &self.saved.read(cx).groups());
        let count = keys.len();
        let run = move |cx: &mut App| {
            saved::remove(&keys, cx);
            device.update(cx, |device, cx| device.stop_picking(cx)).ok();
        };
        if asks { ask_to_remove(count, run, window, cx) } else { cx.defer(run) }
    }

    pub(super) fn picking_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let part = arrives("device-picking", self.picked.on, window, cx);
        if !self.picked.on {
            return None;
        }
        toast::raise(HEIGHT + 28., cx);
        let look = look::of(cx).clone();
        let narrow = Space::of(window).narrow();
        let groups = self.saved.read(cx).groups();
        let all: Vec<&Stored> = groups.iter().flat_map(|group| &group.episodes).collect();
        let keys: Vec<Key> = all.iter().map(|one| one.key()).collect();
        let bytes = all.iter().filter(|one| self.picked.has(&one.key())).map(|one| one.bytes).sum();
        let count = self.picked.keys.len();
        let whole = self.picked.has_all(&keys);
        let words = SharedString::from(picked_words(count, bytes));
        let none = (count == 0).then(|| SharedString::from("Select something first"));
        let remove = if narrow {
            icon_button("remove-picked", "trash", "Remove from this device")
        } else {
            button("remove-picked", "Remove").icon("trash").plain().name("Remove from this device")
        };
        let bar = div()
            .id("device-selection")
            .role(Role::Toolbar)
            .aria_label(words.clone())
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
            .child(
                div()
                    .id("device-selected")
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .label_words()
                    .whitespace_nowrap()
                    .pr(u(8.))
                    .when(narrow && bytes > 0, |all| {
                        let size = div().small_words().text_color(look.muted).child(size(bytes));
                        all.child(picked_words(count, 0)).child(size)
                    })
                    .when(!narrow || bytes <= 0, |all| all.child(words)),
            )
            .child(
                button("select-all", if whole { "Clear" } else { "Select all" })
                    .plain()
                    .on_click(cx.listener(move |device, _, _, cx| device.pick(&keys, cx))),
            )
            .child(div().flex_none().w(px(1.)).h(u(28.)).mx(u(6.)).bg(look.line))
            .child(
                remove.red().off(none).on_click(cx.listener(|device, _, window, cx| device.remove_picked(window, cx))),
            )
            .child(div().pl(u(6.)).child(
                button("done-selecting", "Done").on_click(cx.listener(|device, _, _, cx| device.stop_picking(cx))),
            ))
            .test_support();
        let under = 20. + below(cx) - RISES * (1. - part);
        let place = div().absolute().left_0().right_0().bottom(u(under)).opacity(part);
        Some(place.flex().justify_center().child(bar))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(show: i64, count: i64) -> Group {
        let episodes = (1..=count).map(|episode| Stored { show, episode, ..Stored::default() }).collect();
        Group { show, title: "Show".into(), cover: String::new(), episodes }
    }

    #[test]
    fn a_whole_show_or_many_episodes_are_asked_about() {
        let groups = [group(1, 3), group(2, 1), group(3, 9)];
        assert!(!needs_asking(&[(1, 1), (1, 2)], &groups));
        assert!(!needs_asking(&[(2, 1)], &groups));
        assert!(needs_asking(&[(1, 1), (1, 2), (1, 3)], &groups));
        assert!(needs_asking(&[(3, 1), (3, 2), (3, 3), (3, 4), (3, 5), (3, 6)], &groups));
    }

    #[test]
    fn the_bar_says_how_much_goes() {
        assert_eq!(picked_words(0, 0), "0 selected");
        assert_eq!(picked_words(2, 900_000_000), format!("2 selected · {}", size(900_000_000)));
    }
}
