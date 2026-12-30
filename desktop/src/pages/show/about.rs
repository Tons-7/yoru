use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, Entity, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::bits::{BETWEEN, aside, go, head, link, padded, third};
use super::follow::Follow;
use super::jump::There;
use super::links;
use super::top::Shown;
use super::whole::{Whole, clock};
use crate::look::{self, Class, Words, u};
use crate::parts::Space;
use crate::parts::button::button;
use crate::parts::{TARGET, ring};
use crate::rules::show::{About as Told, about_rows, synopsis};
use crate::server::shows::{Facts, Page};

const LABEL: f32 = 128.;
const LINE: f32 = 720.;

pub struct About {
    whole: Entity<Whole>,
    follow: Follow,
}

pub fn paragraphs(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut fresh = true;
    for line in text.lines().map(str::trim) {
        match all.last_mut().filter(|_| !fresh) {
            _ if line.is_empty() => {}
            Some(last) => {
                last.push('\n');
                last.push_str(line);
            }
            None => all.push(line.to_string()),
        }
        fresh = line.is_empty();
    }
    all
}

fn genre(name: &str, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let place = links::genre(name);
    let (over, ring) = (look.control_hover, ring(look));
    div()
        .id(SharedString::from(format!("genre-{name}")))
        .group("genre")
        .role(Role::Link)
        .aria_label(SharedString::from(format!("{name}, find more")))
        .h(u(TARGET))
        .flex()
        .flex_none()
        .items_center()
        .rounded(u(10.))
        .tab_index(0)
        .cursor_pointer()
        .focus_visible(move |it| it.shadow(ring))
        .on_click(go(place.clone()))
        .on_aux_click(aside(place))
        .child(
            div()
                .h(u(32.))
                .px(u(12.))
                .flex()
                .items_center()
                .rounded(u(8.))
                .bg(look.control)
                .label_words()
                .text_color(look.control_text)
                .group_hover("genre", move |it| it.bg(over))
                .child(name.to_string()),
        )
        .test_support()
        .into_any_element()
}

fn studios(facts: &Facts, cx: &App) -> Div {
    let all = facts.studios.iter().enumerate().map(|(at, studio)| match links::studio(studio) {
        Some(place) => link(("studio", at), studio.name.clone(), place, cx).into_any_element(),
        None => div().child(studio.name.clone()).into_any_element(),
    });
    div().flex().flex_wrap().gap_x(u(16.)).gap_y(u(4.)).children(all)
}

fn row(label: &'static str, value: impl IntoElement, cx: &App) -> Div {
    let look = look::of(cx);
    div()
        .flex()
        .items_start()
        .gap(u(16.))
        .py(u(6.))
        .body_words()
        .child(div().w(u(LABEL)).flex_none().text_color(look.muted).child(label))
        .child(div().flex_1().min_w_0().text_color(look.text).child(value))
}

fn told_above(label: &str, shown: Shown) -> bool {
    match label {
        "Season" => shown.season,
        "Length" => shown.length,
        _ => false,
    }
}

fn facts(page: &Page, shown: Shown, cx: &App) -> Vec<Div> {
    let facts = &page.facts;
    let value = |label: &str, told: Told| match (label, told, links::season(facts)) {
        (_, Told::Studios, _) => studios(facts, cx).into_any_element(),
        ("Season", Told::Text(words), Some(place)) => {
            div().flex().child(link("season", words, place, cx)).into_any_element()
        }
        (_, Told::Text(words), _) => div().child(words).into_any_element(),
    };
    let rows = about_rows(facts, &clock()).into_iter().filter(|(label, _)| !told_above(label, shown));
    rows.map(|(label, told)| row(label, value(label, told), cx)).collect()
}

fn sites(page: &Page) -> Vec<impl IntoElement + use<>> {
    let one = |(name, link): (&'static str, String)| {
        button(SharedString::from(format!("site-{name}")), name)
            .after("external-link")
            .name(format!("Open on {name}"))
            .tip("Opens in your browser")
            .on_click(move |_, _, cx| cx.open_url(&link))
    };
    links::sites(page).into_iter().map(one).collect()
}

impl About {
    pub fn new(whole: Entity<Whole>, follow: Follow, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        Self { whole, follow }
    }

    pub fn there(&self, cx: &App) -> There {
        if self.whole.read(cx).page(cx).is_some() { There::Yes } else { There::Coming }
    }
}

impl Render for About {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let look = look::of(cx).clone();
        let Some(page) = self.whole.read(cx).page(cx) else { return div() };
        let two = space.class >= Class::L;
        let text = paragraphs(&synopsis(&page.facts.description));
        let none = text.is_empty().then(|| div().text_color(look.muted).child("No description yet."));
        let story = div()
            .max_w(u(LINE))
            .flex()
            .flex_col()
            .gap(u(12.))
            .pt(u(6.))
            .body_words()
            .line_height(u(22.))
            .text_color(look.body)
            .children(text)
            .children(none);
        let episodes = self.whole.read(cx).episodes(cx);
        let shown = Shown::of(&page, episodes.as_ref().map_or(&[], |list| &list.items), window);
        let genres: Vec<_> = page.facts.genres.iter().filter(|_| !shown.genres).map(|name| genre(name, cx)).collect();
        let sites = sites(&page);
        let third = third(space);
        let told = div().children(facts(&page, shown, cx));
        let told = if third.is_some() { told.grid().grid_cols(2).gap_x(u(BETWEEN)) } else { told };
        let rows = div()
            .child(told)
            .when(!genres.is_empty(), |all| all.child(div().pt(u(8.)).flex().flex_wrap().gap_x(u(8.)).children(genres)))
            .when(!sites.is_empty(), |all| all.child(div().pt(u(8.)).flex().flex_wrap().gap(u(8.)).children(sites)));
        let rows = self.follow.hold("about-facts", rows, window, cx);
        let side = |it: Div| div().map(|side| if two { side.flex_1().min_w_0() } else { side.w_full() }).child(it);
        let story = match third {
            Some(wide) => div().flex_none().w(u(wide)).child(story),
            None => side(story),
        };
        div().child(head("About", "", div(), space, cx)).child(
            padded(space)
                .flex()
                .gap(u(if two { BETWEEN } else { 16. }))
                .when(!two, |both| both.flex_col())
                .child(story)
                .child(side(rows)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_top_shows_is_left_out() {
        let shown = Shown { season: true, ..Shown::default() };
        assert!(told_above("Season", shown));
        assert!(!told_above("Length", shown) && !told_above("Source", shown));
    }

    #[test]
    fn a_blank_line_starts_a_new_paragraph() {
        assert_eq!(paragraphs("One.\n\n\nTwo\nlines. \n\n"), ["One.", "Two\nlines."]);
        assert!(paragraphs(" \n ").is_empty());
    }
}
