use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AccessibleAction, AnyWindowHandle, App, Context, ElementId, FocusHandle, Hsla, KeyDownEvent, Role, SharedString,
    Subscription, Task, Window, div, relative,
};
use gpui_kit::TestSupportExt as _;

use super::super::{TARGET, icon, ring};
use super::pull::{Pull, Puller};
use super::{Did, kept};
use crate::look::{self, Words, u};
use crate::rules::library::{score_text, score_word};

const WAIT: Duration = Duration::from_millis(800);
const MOST: i64 = 100;
const COUNT: usize = 10;

#[derive(Clone)]
struct Set {
    name: SharedString,
    score: i64,
    title: SharedString,
    note: SharedString,
    star: f32,
    centred: bool,
    off: bool,
    change: Option<Did<i64>>,
}

#[derive(IntoElement)]
pub struct Stars {
    id: ElementId,
    set: Set,
}

pub fn stars(id: impl Into<ElementId>, score: i64) -> Stars {
    Stars {
        id: id.into(),
        set: Set {
            name: "Your score".into(),
            score,
            title: SharedString::default(),
            note: SharedString::default(),
            star: 28.,
            centred: false,
            off: false,
            change: None,
        },
    }
}

impl Stars {
    fn set(mut self, set: impl FnOnce(&mut Set)) -> Self {
        set(&mut self.set);
        self
    }

    pub fn name(self, name: impl Into<SharedString>) -> Self {
        self.set(|set| set.name = name.into())
    }

    pub fn title(self, title: impl Into<SharedString>) -> Self {
        self.set(|set| set.title = title.into())
    }

    pub fn note(self, note: impl Into<SharedString>) -> Self {
        self.set(|set| set.note = note.into())
    }

    pub fn filling(self, width: f32) -> Self {
        self.set(|set| set.star = (width / COUNT as f32).floor().clamp(20., 40.))
    }

    pub fn centred(self) -> Self {
        self.set(|set| set.centred = true)
    }

    pub fn off(self, off: bool) -> Self {
        self.set(|set| set.off = off)
    }

    pub fn on_change(self, change: impl Fn(i64, &mut Window, &mut App) + 'static) -> Self {
        self.set(|set| set.change = Some(Rc::new(change)))
    }
}

impl RenderOnce for Stars {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let set = self.set.clone();
        let row = kept(self.id, window, cx, |window, cx| Row::new(set, window, cx));
        row.update(cx, |row, _| row.set = self.set);
        row
    }
}

fn score_at(part: f32) -> i64 {
    ((part * 20.).ceil() as i64).clamp(1, 20) * 5
}

fn score_after(key: &str, score: i64) -> Option<i64> {
    let to = match key {
        "right" | "up" => score + 5,
        "left" | "down" => score - 5,
        "pageup" => score + 10,
        "pagedown" => score - 10,
        "home" => 0,
        "end" => MOST,
        _ => return None,
    };
    Some(to.clamp(0, MOST))
}

fn filled(score: i64, star: usize) -> f32 {
    (score as f32 / 10. - star as f32).clamp(0., 1.)
}

struct Row {
    set: Set,
    shown: Option<i64>,
    waiting: Option<(i64, Task<()>)>,
    puller: Puller,
    focus: FocusHandle,
    _left: [Subscription; 2],
}

fn told_later(change: Option<Did<i64>>, score: i64, window: AnyWindowHandle, cx: &mut App) {
    let Some(change) = change else { return };
    cx.defer(move |cx| {
        window.update(cx, |_, window, cx| change(score, window, cx)).ok();
    });
}

impl Row {
    fn new(set: Set, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let here = window.window_handle();
        let blurred = cx.on_blur(&focus, window, |row, window, cx| {
            if let Some((score, _)) = row.waiting.take() {
                row.settle(score, window, cx);
            }
        });
        let gone = cx.on_release(move |row, cx| {
            if let Some((score, _)) = row.waiting.take()
                && score != row.set.score
            {
                told_later(row.set.change.clone(), score, here, cx);
            }
        });
        Self { set, shown: None, waiting: None, puller: Puller::default(), focus, _left: [blurred, gone] }
    }

    fn at(&self) -> i64 {
        self.shown.unwrap_or(self.set.score)
    }

    fn settle(&mut self, score: i64, window: &Window, cx: &mut Context<Self>) {
        self.waiting = None;
        self.shown = None;
        if score != self.set.score {
            told_later(self.set.change.clone(), score, window.window_handle(), cx);
        }
        cx.notify();
    }

    fn pull(&mut self, pull: Pull, window: &Window, cx: &mut Context<Self>) {
        let shown = match pull {
            Pull::Done(part) => return self.settle(score_at(part), window, cx),
            Pull::Held(part) | Pull::Over(part) => Some(score_at(part)),
            Pull::Away => None,
        };
        if self.waiting.is_some() && matches!(pull, Pull::Over(_) | Pull::Away) {
            return;
        }
        self.waiting = None;
        if self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
    }

    fn press(&mut self, key: &str, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.set.off {
            return false;
        }
        if key == "enter" {
            if let Some((score, _)) = self.waiting.take() {
                self.settle(score, window, cx);
                return true;
            }
            return false;
        }
        let Some(to) = score_after(key, self.at()) else { return false };
        self.shown = Some(to);
        let here = window.window_handle();
        let later = cx.spawn(async move |row, cx| {
            cx.background_executor().timer(WAIT).await;
            here.update(cx, |_, window, cx| row.update(cx, |row, cx| row.settle(to, window, cx)).ok()).ok();
        });
        self.waiting = Some((to, later));
        cx.notify();
        true
    }

    fn star(&self, index: usize, ink: Hsla, ground: Hsla) -> impl IntoElement + use<> {
        let size = self.set.star;
        let part = filled(self.at(), index);
        let shape = move |name: &'static str, ink: Hsla| icon(name).size(u(size - 4.)).text_color(ink);
        let filled = move |ink: Hsla| div().size(u(size)).p(u(2.)).child(shape("star-fill", ink));
        let whole = div().relative().flex_none().size(u(size));
        whole.child(div().p(u(2.)).child(shape("star", ground))).when(part > 0., |star| {
            star.child(
                div().absolute().top_0().left_0().h_full().w(relative(part)).overflow_hidden().child(filled(ink)),
            )
        })
    }
}

impl Render for Row {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let set = self.set.clone();
        let score = self.at();
        let looking = self.shown.is_some_and(|shown| shown != set.score);
        let ink = if looking && !look.plain { look.wait.opacity(0.75) } else { look.wait };
        let ground = if look.plain { look.text } else { look.muted };
        let spoken = match score {
            0 => SharedString::from("Not rated"),
            _ => format!("{} out of 10, {}", score_text(score), score_word(score)).into(),
        };
        let width = set.star * COUNT as f32;
        let (ring, shown) = (ring(&look), self.focus.is_focused(window) && window.last_input_was_keyboard());
        let (view, more, less, none) = (cx.entity(), cx.entity(), cx.entity(), cx.entity());
        let area = (!set.off).then(|| {
            self.puller.area(0., true, move |pull, window, cx| {
                view.update(cx, |row, cx| row.pull(pull, window, cx));
            })
        });
        let number = div()
            .flex()
            .items_end()
            .gap(u(8.))
            .h(u(28.))
            .when(score > 0, |all| {
                all.child(
                    div()
                        .flex()
                        .items_end()
                        .child(div().section_words().text_color(look.wait).child(score_text(score)))
                        .child(div().small_words().pb(u(4.)).text_color(look.muted).child("/10")),
                )
                .child(div().label_words().pb(u(3.)).text_color(look.text).child(score_word(score)))
            })
            .when(score == 0, |all| all.child(div().small_words().pb(u(4.)).text_color(look.muted).child("Not rated")));
        let remove = (set.score > 0 && !set.off).then(|| {
            super::super::button::button("remove-score", "Clear score")
                .name("Remove your score")
                .plain()
                .on_click(move |_, window, cx| none.update(cx, |row, cx| row.settle(0, window, cx)))
        });
        div()
            .flex()
            .flex_col()
            .when(set.centred, |all| all.items_center())
            .when(!set.title.is_empty(), |all| {
                all.child(div().label_words().text_color(look.text).child(set.title.clone()))
            })
            .child(number)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(u(8.))
                    .when(set.centred, |all| all.justify_center())
                    .child(
                        div()
                            .id("stars")
                            .role(Role::Slider)
                            .aria_label(set.name.clone())
                            .aria_numeric_value(score as f64 / 10.)
                            .aria_min_numeric_value(0.)
                            .aria_max_numeric_value(10.)
                            .aria_numeric_value_step(0.5)
                            .aria_value(spoken)
                            .on_a11y_action(AccessibleAction::Increment, move |_, window, cx| {
                                more.update(cx, |row, cx| row.press("right", window, cx));
                            })
                            .on_a11y_action(AccessibleAction::Decrement, move |_, window, cx| {
                                less.update(cx, |row, cx| row.press("left", window, cx));
                            })
                            .test_support()
                            .track_focus(&self.focus)
                            .on_key_down(cx.listener(|row, event: &KeyDownEvent, window, cx| {
                                if !event.keystroke.modifiers.modified() && row.press(&event.keystroke.key, window, cx)
                                {
                                    cx.stop_propagation();
                                }
                            }))
                            .relative()
                            .flex_none()
                            .w(u(width))
                            .h(u(set.star.max(TARGET)))
                            .flex()
                            .items_center()
                            .rounded(u(8.))
                            .when(shown, |all| all.shadow(ring))
                            .when(set.off, |all| all.opacity(0.4).aria_disabled(true))
                            .when(!set.off, |all| all.cursor_pointer())
                            .children((0..COUNT).map(|index| self.star(index, ink, ground)))
                            .children(area),
                    )
                    .children(
                        remove.map(|remove| div().flex_none().when(!set.centred, |all| all.ml(u(-16.))).child(remove)),
                    ),
            )
            .when(!set.note.is_empty(), |all| {
                all.child(
                    div()
                        .id("note")
                        .role(Role::Status)
                        .aria_label(set.note.clone())
                        .small_words()
                        .text_color(look.muted)
                        .child(set.note.clone())
                        .test_support(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_on_the_stars_is_a_half_star_and_never_nothing() {
        assert_eq!(score_at(0.), 5);
        assert_eq!(score_at(0.05), 5);
        assert_eq!(score_at(0.051), 10);
        assert_eq!(score_at(0.849), 85);
        assert_eq!(score_at(1.), 100);
    }

    #[test]
    fn keys_follow_todays_steps() {
        for (key, from, to) in [
            ("right", 85, 90),
            ("down", 0, 0),
            ("pageup", 95, 100),
            ("pagedown", 50, 40),
            ("home", 70, 0),
            ("end", 5, 100),
        ] {
            assert_eq!(score_after(key, from), Some(to), "{key}");
        }
        assert_eq!(score_after("a", 50), None);
    }

    #[test]
    fn a_half_fills_the_left_part_of_a_star() {
        assert_eq!(filled(85, 7), 1.);
        assert_eq!(filled(85, 8), 0.5);
        assert_eq!(filled(85, 9), 0.);
    }
}
