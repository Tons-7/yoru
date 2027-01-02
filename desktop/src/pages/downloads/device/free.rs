use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, Subscription, Window, div};

use super::pick::ask_to_remove;
use crate::look::{self, Words, u};
use crate::parts::button::button;
use crate::parts::layers;
use crate::rules::activity::size;
use crate::rules::library::count_of;
use crate::state::saved::{self, Group, Key, Saved, Stored};

struct FreeUp {
    saved: Entity<Saved>,
    focus: FocusHandle,
    _heard: Subscription,
}

#[derive(Debug, PartialEq)]
pub struct Row {
    pub title: String,
    pub details: String,
    pub keys: Vec<Key>,
}

fn about(count: usize, bytes: i64) -> String {
    format!("{} · {}", count_of(count as i64, "episode"), size(bytes))
}

pub fn rows((watched, freed): (Vec<Key>, i64), groups: Vec<Group>) -> Vec<Row> {
    let weight = |group: &Group| group.episodes.iter().map(|one| one.bytes).sum::<i64>();
    let mut shows: Vec<(i64, Group)> = groups.into_iter().map(|group| (weight(&group), group)).collect();
    shows.sort_by_key(|(bytes, _)| -bytes);
    let first = (!watched.is_empty()).then(|| Row {
        title: "Watched episodes".into(),
        details: about(watched.len(), freed),
        keys: watched,
    });
    let shows = shows.into_iter().map(|(bytes, group)| Row {
        title: group.title,
        details: about(group.episodes.len(), bytes),
        keys: group.episodes.iter().map(Stored::key).collect(),
    });
    first.into_iter().chain(shows).collect()
}

pub fn open(saved: &Entity<Saved>, window: &mut Window, cx: &mut App) {
    let saved = saved.clone();
    let view = cx.new(|cx| {
        let heard = cx.observe(&saved, |_, _, cx| cx.notify());
        FreeUp { saved, focus: cx.focus_handle(), _heard: heard }
    });
    layers::sheet("Free up space", view, window, cx);
}

impl Focusable for FreeUp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FreeUp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        let saved = self.saved.read(cx);
        let groups = saved.groups();
        let bytes: i64 = groups.iter().flat_map(|group| &group.episodes).map(|one| one.bytes).sum();
        let all = match saved.count() {
            0 => "Nothing is saved on this device.".to_string(),
            count => format!("{} on this device, biggest show first.", about(count, bytes)),
        };
        let rows = rows(saved.finished(), groups).into_iter().enumerate().map(|(at, row)| {
            let name = format!("Remove {}, {}", row.title, row.details);
            let keys = row.keys;
            div()
                .min_h(u(64.))
                .py(u(8.))
                .flex()
                .items_center()
                .gap(u(12.))
                .border_b_1()
                .border_color(look.line)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().strong_words().text_color(look.text).truncate().child(row.title))
                        .child(div().small_words().text_color(look.muted).child(row.details)),
                )
                .child(button(("free-here", at), "Remove").name(name).on_click(move |_, window, cx| {
                    let keys = keys.clone();
                    if keys.len() > 1 {
                        ask_to_remove(keys.len(), move |cx| saved::remove(&keys, cx), window, cx);
                    } else {
                        saved::remove(&keys, cx);
                    }
                }))
        });
        div()
            .id("free-up-device")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(u(12.))
            .child(div().body_words().text_color(look.body).child(all))
            .child(
                div().small_words().text_color(look.muted).child("The PC keeps its own copies, and your place stays."),
            )
            .child(div().flex().flex_col().children(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watched_episodes_come_first_and_then_the_biggest_show() {
        let group = |show, title: &str, bytes: &[i64]| Group {
            show,
            title: title.into(),
            cover: String::new(),
            episodes: bytes
                .iter()
                .zip(1..)
                .map(|(bytes, episode)| Stored { show, episode, bytes: *bytes, ..Stored::default() })
                .collect(),
        };
        let groups = || vec![group(1, "Small", &[5]), group(2, "Big", &[10, 20])];
        let told = |rows: Vec<Row>| rows.into_iter().map(|row| (row.title, row.keys)).collect::<Vec<_>>();
        assert_eq!(
            told(rows((vec![(1, 1)], 5), groups())),
            [
                ("Watched episodes".into(), vec![(1, 1)]),
                ("Big".into(), vec![(2, 1), (2, 2)]),
                ("Small".into(), vec![(1, 1)])
            ]
        );
        assert_eq!(told(rows((Vec::new(), 0), groups()))[0].0, "Big");
    }
}
