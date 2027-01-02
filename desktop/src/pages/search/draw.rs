use gpui::prelude::*;
use gpui::{AnyElement, Context, Hsla, MouseButton, MouseDownEvent, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::input::{MoveDown, MovePageDown, MovePageUp, MoveRight, MoveUp};

use super::Search;
use super::rows::{Group, Row, What};
use crate::actions::{Thing, clock, open_menu};
use crate::images::picture;
use crate::look::{self, Class, Look, Words, u};
use crate::nav;
use crate::parts::button::{button, icon_button, spinner};
use crate::parts::controls::field;
use crate::parts::layers::{self, At};
use crate::parts::{Space, TARGET, icon, on_phone};
use crate::rules::keys::as_written_here;

const SHOW_ROW: f32 = 76.;
const LINE_ROW: f32 = 48.;
const COVER: (f32, f32) = (42., 63.);

struct Ink {
    text: Hsla,
    quiet: Hsla,
}

fn ink(look: &Look, here: bool) -> Ink {
    if look.plain && here {
        Ink { text: look.on_accent, quiet: look.on_accent }
    } else {
        Ink { text: look.text, quiet: look.muted }
    }
}

fn turned(on: bool, ink: &Ink, look: &Look) -> impl IntoElement + use<> {
    let (back, dot) = if on { (look.accent, look.on_accent) } else { (look.control_hover, ink.quiet) };
    div()
        .flex_none()
        .w(u(36.))
        .h(u(20.))
        .p(u(3.))
        .rounded_full()
        .bg(back)
        .border_1()
        .border_color(if on { look.on_accent.opacity(0.4) } else { look.edge })
        .flex()
        .items_center()
        .when(on, |all| all.justify_end())
        .child(div().size(u(12.)).rounded_full().bg(dot))
}

impl Search {
    fn head(&self, at: usize, group: &Group, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx);
        div()
            .id(("head", at))
            .flex_none()
            .h(u(if group.clears { TARGET } else { 32. }))
            .px(u(12.))
            .flex()
            .items_center()
            .justify_between()
            .child(div().min_w_0().truncate().small_words().text_color(look.muted).child(group.title.clone()))
            .when(group.clears, |head| {
                head.child(
                    button("clear-recent", "Clear")
                        .plain()
                        .name("Clear recent searches")
                        .on_click(cx.listener(|search, _, _, cx| search.drop_recent(None, cx))),
                )
            })
            .into_any_element()
    }

    fn sign(row: &Row, look: &Look, ink: &Ink) -> AnyElement {
        let What::Anime(show) = &row.what else {
            return icon(row.icon).flex_none().size(u(18.)).text_color(ink.quiet).into_any_element();
        };
        let cover = show.cover.clone().map(SharedString::from);
        picture(cover)
            .colour(show.colour.clone().map(SharedString::from))
            .flex_none()
            .w(u(COVER.0))
            .h(u(COVER.1))
            .rounded(u(6.))
            .bg(look.control)
            .into_any_element()
    }

    fn tail(&self, at: usize, row: &Row, look: &Look, ink: &Ink, cx: &mut Context<Self>) -> Option<AnyElement> {
        match &row.what {
            What::Setting { on: Some(on), .. } => Some(turned(*on, ink, look).into_any_element()),
            What::Choose { on: true, .. } => {
                Some(icon("check").flex_none().size(u(18.)).text_color(ink.text).into_any_element())
            }
            What::Recent(text) => {
                let text = text.clone();
                let forget = icon_button(("forget", at), "x", format!("Forget “{text}”"))
                    .on_click(cx.listener(move |search, _, _, cx| search.drop_recent(Some(&text), cx)));
                Some(forget.into_any_element())
            }
            What::Anime(show) => {
                let (episode, _) = show.play(&clock())?;
                let (words, name) = if show.film() {
                    ("Play".to_string(), format!("Play {}", show.title))
                } else {
                    (format!("Ep {episode}"), format!("Play {}, episode {episode}", show.title))
                };
                let what = row.what.clone();
                let play = button(("play", at), words).icon("play").name(name).on_click(cx.listener(
                    move |search, _, window, cx| {
                        cx.stop_propagation();
                        search.play(&what, window, cx);
                    },
                ));
                Some(play.into_any_element())
            }
            _ if !row.keys.is_empty() && !on_phone() => {
                Some(div().flex_none().tiny_words().text_color(ink.quiet).child(row.keys.clone()).into_any_element())
            }
            _ => None,
        }
    }

    fn row(&self, at: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let here = self.at.as_ref() == Some(&row.key);
        let ink = ink(&look, here);
        let state = match &row.what {
            What::Setting { on: Some(true), .. } => ", on",
            What::Setting { on: Some(false), .. } => ", off",
            What::Choose { on: true, .. } => ", chosen",
            _ => "",
        };
        let name = if row.note.is_empty() {
            format!("{}{state}", row.words)
        } else {
            format!("{}{state}, {}", row.words, row.note)
        };
        let tail = self.tail(at, row, &look, &ink, cx);
        let words = if row.tall() {
            div()
                .flex_1()
                .min_w_0()
                .child(div().strong_words().truncate().text_color(ink.text).child(row.words.clone()))
                .child(div().pt(u(2.)).body_words().truncate().text_color(ink.quiet).child(row.note.clone()))
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(u(10.))
                .child(
                    div()
                        .min_w_0()
                        .label_words()
                        .text_size(u(15.))
                        .truncate()
                        .text_color(ink.text)
                        .child(row.words.clone()),
                )
                .child(
                    div().flex_1().min_w(u(60.)).body_words().truncate().text_color(ink.quiet).child(row.note.clone()),
                )
        };
        let (key, what) = (row.key.clone(), row.what.clone());
        div()
            .id(("row", at))
            .role(Role::ListBoxOption)
            .aria_label(name)
            .aria_selected(here)
            .when(here, |row| row.aria_active_descendant())
            .flex_none()
            .h(u(if row.tall() { SHOW_ROW } else { LINE_ROW }))
            .pl(u(12.))
            .pr(u(if matches!(row.what, What::Recent(_)) { 0. } else { 12. }))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(8.))
            .cursor_pointer()
            .when(here, |row| {
                row.bg(match () {
                    () if look.plain => look.accent,
                    () if look.hover_row == look.float => look.control,
                    () => look.hover_row,
                })
            })
            .on_mouse_move(cx.listener(move |search, _, _, cx| search.mark(&key, cx)))
            .on_click(cx.listener(move |search, event, window, cx| {
                let how = nav::how(event, cx);
                search.go(what.clone(), how, window, cx);
            }))
            .when_some(self.menu_of(row), |all, thing| {
                all.on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    open_menu(&thing, At::Point(event.position), window, cx);
                })
            })
            .child(Self::sign(row, &look, &ink))
            .child(words)
            .children(tail)
            .test_support()
            .into_any_element()
    }

    fn menu_of(&self, row: &Row) -> Option<Thing> {
        let What::Anime(show) = &row.what else {
            return None;
        };
        self.magnet.is_none().then(|| Thing::from((**show).clone()))
    }

    fn note(&self, at: usize, group: &Group, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx);
        div()
            .id(("note", at))
            .role(Role::Status)
            .aria_label(group.note.clone())
            .flex_none()
            .min_h(u(TARGET))
            .px(u(12.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(10.))
            .small_words()
            .text_color(look.muted)
            .when(group.busy, |all| all.child(spinner("searching", 16., look.muted)))
            .child(group.note.clone())
            .when(group.again, |all| {
                all.child(button("again", "Try again").on_click(cx.listener(|search, _, _, cx| search.ask_again(cx))))
            })
            .test_support()
            .into_any_element()
    }

    fn above(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = look::of(cx);
        let (words, colour) = match (&self.busy, &self.trouble) {
            (Some(words), _) => (words.clone(), look.muted),
            (None, Some((words, _))) => (words.clone(), look.bad),
            _ => return None,
        };
        let again = self.trouble.as_ref().filter(|_| self.busy.is_none()).map(|(_, what)| what.clone());
        let line = div()
            .id("link-news")
            .role(Role::Status)
            .aria_label(words.clone())
            .flex_none()
            .min_h(u(TARGET))
            .px(u(20.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(10.))
            .small_words()
            .text_color(colour)
            .when(self.busy.is_some(), |all| all.child(spinner("opening", 16., look.muted)))
            .child(words)
            .children(again.map(|what| {
                button("link-again", "Try again").on_click(cx.listener(move |search, _, window, cx| {
                    search.go(what.clone(), crate::state::tabs::How::Here, window, cx)
                }))
            }))
            .test_support();
        Some(line.into_any_element())
    }

    fn for_magnet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = look::of(cx);
        let magnet = self.magnet.as_ref()?;
        let name = if magnet.name.is_empty() { "Magnet link".to_string() } else { magnet.name.clone() };
        let line = div()
            .flex_none()
            .h(u(TARGET))
            .pl(u(20.))
            .pr(u(8.))
            .flex()
            .items_center()
            .gap(u(12.))
            .child(icon("package").flex_none().size(u(18.)).text_color(look.muted))
            .child(div().flex_1().min_w_0().small_words().truncate().text_color(look.body).child(name))
            .child(icon_button("no-magnet", "x", "Leave this magnet").on_click(cx.listener(
                |search, _, window, cx| {
                    search.magnet = None;
                    search.words.update(cx, |words, cx| words.set_placeholder(super::HINT, window, cx));
                    search.fill("", window, cx);
                },
            )));
        Some(line.into_any_element())
    }

    fn hints(&self, look: &Look) -> impl IntoElement + use<> {
        let enter = match self.marked().map(|row| &row.what) {
            Some(What::Anime(_)) if self.magnet.is_none() => "Enter open   Shift Enter play   Ctrl Enter new tab",
            Some(What::Setting { on: Some(_), .. }) => "Enter switch   → open the setting",
            Some(What::Play(..)) => "Enter play",
            Some(What::Choose { .. } | What::Use(..)) => "Enter choose",
            Some(What::Fetch(..)) => "Enter download",
            Some(What::Do(deed)) if !deed.goes => "Enter do it",
            Some(What::Seen(..) | What::Act(..)) => "Enter do it",
            Some(What::Recent(_)) => "Enter search again",
            Some(_) => "Enter open",
            None => "Enter see all results",
        };
        let words = match self.list().next() {
            None => "",
            Some(_) if self.typed_nothing() => "↑ ↓ choose",
            Some(_) => enter,
        };
        div()
            .flex_none()
            .h(u(36.))
            .px(u(20.))
            .flex()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(look.line)
            .tiny_words()
            .text_color(look.quiet)
            .child(as_written_here(words))
            .child("Esc close")
    }

    fn typed_nothing(&self) -> bool {
        self.marked().is_none() && self.groups.iter().all(|group| group.title != "All anime" && !group.busy)
    }

    fn timed(&mut self, window: &Window) {
        let Some(pressed) = self.pressed.take().filter(|_| cfg!(feature = "driver")) else {
            return;
        };
        let rows = self.list().count();
        println!("search: {rows} rows ready {:?} after the key", pressed.elapsed());
        window.on_next_frame(move |_, _| println!("search: on screen {:?} after the key", pressed.elapsed()));
    }
}

impl Render for Search {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.learn(cx);
        self.timed(window);
        let look = look::of(cx).clone();
        let groups = std::mem::take(&mut self.groups);
        let mut lines: Vec<AnyElement> = Vec::new();
        let mut count = 0;
        for (at, group) in groups.iter().enumerate() {
            if !group.title.is_empty() {
                lines.push(self.head(at, group, cx));
            }
            for row in &group.rows {
                lines.push(self.row(count, row, cx));
                count += 1;
            }
            if !group.note.is_empty() {
                lines.push(self.note(at, group, cx));
            }
        }
        self.groups = groups;
        let some = !lines.is_empty();
        div()
            .id("search-panel")
            .key_context("YoruSearch")
            .capture_action(cx.listener(|search, _: &MoveDown, _, cx| {
                search.step(true, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|search, _: &MoveUp, _, cx| {
                search.step(false, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|search, _: &MovePageDown, _, cx| {
                search.step_group(true, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|search, _: &MovePageUp, _, cx| {
                search.step_group(false, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|search, _: &MoveRight, window, cx| {
                if search.across(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child({
                let words = field("search-words", &self.words, "Search").search().tall();
                let leave = on_phone().then(|| {
                    icon_button("search-back", "arrow-left", "Back").on_click(|_, window, cx| {
                        layers::close_search(window, cx);
                    })
                });
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(4.))
                    .p(u(8.))
                    .children(leave)
                    .child(div().flex_1().min_w_0().child(words))
            })
            .children(self.for_magnet(cx))
            .children(self.above(cx))
            .when(some, |all| {
                all.child(
                    div()
                        .id("found")
                        .role(Role::ListBox)
                        .aria_label("Results")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(&self.scroll)
                        .flex()
                        .flex_col()
                        .px(u(8.))
                        .pb(u(8.))
                        .children(lines),
                )
            })
            .when(Space::of(window).class != Class::S && !on_phone(), |all| all.child(self.hints(&look)))
    }
}
