use std::collections::BTreeSet;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Role, SharedString, div};
use gpui_kit::TestSupportExt as _;

use super::rows::cover;
use super::{Device, card};
use crate::look::{self, Words, u};
use crate::parts::button::button;
use crate::rules::activity::size;
use crate::rules::library::is_film;
use crate::rules::storage::{ready_to_save, usual_size};
use crate::state::saved::{self, Key};

fn about(episode: i64, film: bool, bytes: Option<i64>) -> String {
    let size = bytes.map(|bytes| format!("about {}", size(bytes)));
    match (film, size) {
        (true, None) => "Film".into(),
        (true, Some(size)) => format!("Film · {size}"),
        (false, None) => format!("Episode {episode}"),
        (false, Some(size)) => format!("Episode {episode} · {size}"),
    }
}

impl Device {
    pub(super) fn ready(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let shows = self.resuming.data(cx).filter(|_| !saved::cut_off(cx))?;
        let here = saved::on_device(cx).filter(|_| saved::takes_more(cx))?;
        let have: BTreeSet<Key> = here.saved.union(&here.saving).copied().collect();
        let sizes: Vec<i64> =
            self.saved.read(cx).groups().iter().flat_map(|group| &group.episodes).map(|one| one.bytes).collect();
        let usual = usual_size(&sizes);
        let ready = ready_to_save(&shows.items, &have);
        if ready.is_empty() {
            return None;
        }
        let look = look::of(cx);
        let rows = ready.into_iter().map(|(show, episode)| {
            let film = is_film(show.format.as_deref(), show.episodes);
            let words = about(episode, film, usual);
            let (id, title) = (show.id, show.title.clone());
            let name = if film { format!("Save {title}") } else { format!("Save episode {episode} of {title}") };
            div()
                .id(SharedString::from(format!("ready-{id}")))
                .role(Role::ListItem)
                .aria_label(SharedString::from(format!("{title}, {words}")))
                .min_h(u(64.))
                .py(u(8.))
                .flex()
                .items_center()
                .gap(u(12.))
                .child(cover(show.cover.as_deref().unwrap_or_default(), (34., 48.), look))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().label_words().text_color(look.text).child(title.clone()))
                        .child(div().truncate().small_words().text_color(look.muted).child(words)),
                )
                .child(
                    button(SharedString::from(format!("save-{id}")), "Save")
                        .icon("save")
                        .name(name)
                        .on_click(move |_, _, cx| saved::save(id, &title, &[episode], cx)),
                )
                .test_support()
        });
        let rows = card(cx).children(rows);
        let title = div().pt(u(24.)).section_words().text_color(look.text).child("Ready to save");
        let line = div().small_words().text_color(look.muted).child("The next episodes of what you're watching.");
        Some(div().child(title).child(line).child(rows).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guess_at_the_size_is_told_as_one() {
        let bytes = 1_300_000_000;
        assert_eq!(about(4, false, Some(bytes)), format!("Episode 4 · about {}", size(bytes)));
        assert_eq!(about(4, false, None), "Episode 4");
        assert_eq!(about(1, true, None), "Film");
    }
}
