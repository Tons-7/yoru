use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, Entity, Pixels, Role, SharedString, Window, canvas, div};
use gpui_kit::TestSupportExt as _;

use super::bits::{BETWEEN, aside, go, link, padded};
use super::follow::Follow;
use super::links;
use super::top::shows_genres;
use super::whole::{Whole, clock};
use crate::look::{self, Class, Words, u};
use crate::parts::button::button;
use crate::parts::{Space, TARGET, motion, ring};
use crate::rules::show::{About as Told, about_rows};
use crate::server::shows::{Facts, Page};

const LABEL: f32 = 88.;
const WIDE: f32 = 1500.;
const MOST: f32 = 1400.;
const UNFOLDS: Duration = Duration::from_millis(260);

pub struct About {
    whole: Entity<Whole>,
    follow: Follow,
    open: bool,
    still: bool,
    tall: Rc<Cell<Pixels>>,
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

fn facts(page: &Page, cx: &App) -> Vec<Div> {
    let facts = &page.facts;
    let value = |label: &str, told: Told| match (label, told, links::season(facts)) {
        (_, Told::Studios, _) => studios(facts, cx).into_any_element(),
        ("Season", Told::Text(words), Some(place)) => {
            div().flex().child(link("season", words, place, cx)).into_any_element()
        }
        (_, Told::Text(words), _) => div().child(words).into_any_element(),
    };
    let rows = about_rows(facts, &clock()).into_iter();
    rows.map(|(label, told)| row(label, value(label, told), cx)).collect()
}

fn sites(page: &Page) -> Vec<impl IntoElement + use<>> {
    let one = |(name, link): (&'static str, String)| {
        button(SharedString::from(format!("site-{name}")), name)
            .icon(if name == "AniList" { "anilist" } else { "myanimelist" })
            .after("external-link")
            .name(format!("Open on {name}"))
            .tip("Opens in your browser")
            .on_click(move |_, _, cx| cx.open_url(&link))
    };
    links::sites(page).into_iter().map(one).collect()
}

impl About {
    pub fn new(whole: Entity<Whole>, follow: Follow, open: bool, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        Self { whole, follow, open, still: true, tall: Rc::default() }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn turn(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.open = !self.open;
        self.still = window.last_input_was_keyboard();
        cx.notify();
    }

    pub fn shown(&self, name: &'static str, window: &mut Window, cx: &mut App) -> f32 {
        let part = motion::here(name, self.open, UNFOLDS, window, cx);
        match (self.still, self.open) {
            (false, _) => part,
            (true, open) => f32::from(u8::from(open)),
        }
    }

    fn whole_story(&self, page: &Page, space: Space, window: &mut Window, cx: &mut App) -> Div {
        let across = match space.class {
            Class::S | Class::M => 1,
            Class::L if space.page < WIDE => 2,
            _ => 3,
        };
        let genres = page.facts.genres.iter().filter(|_| !shows_genres(page, window));
        let genres: Vec<_> = genres.map(|name| genre(name, cx)).collect();
        let sites = sites(page);
        let told = div().max_w(u(MOST)).grid().grid_cols(across).gap_x(u(BETWEEN)).children(facts(page, cx));
        let rows = div()
            .when(!genres.is_empty(), |all| all.child(div().pb(u(4.)).flex().flex_wrap().gap_x(u(8.)).children(genres)))
            .child(told)
            .when(!sites.is_empty(), |all| all.child(div().pt(u(8.)).flex().flex_wrap().gap(u(8.)).children(sites)));
        padded(space).pt(u(4.)).pb(u(8.)).child(self.follow.hold("about-facts", rows, window, cx))
    }
}

impl Render for About {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let whole = div().id("about").role(Role::Region).aria_label("About").relative().w_full();
        let shown = self.shown("about-unfolds", window, cx);
        let page = self.whole.read(cx).page(cx).filter(|_| shown > 0.);
        let Some(page) = page else { return whole };
        let story = self.whole_story(&page, Space::of(window), window, cx);
        let tall = self.tall.clone();
        let measure = canvas(move |bounds, _, _| tall.set(bounds.size.height), |_, _, _, _| {});
        let story = div().relative().w_full().child(story).child(measure.absolute().inset_0());
        if shown >= 1. {
            return whole.child(story);
        }
        let story = div().absolute().top_0().left_0().w_full().opacity(shown).child(story);
        whole.h(self.tall.get() * shown).overflow_hidden().child(story)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_line_starts_a_new_paragraph() {
        assert_eq!(paragraphs("One.\n\n\nTwo\nlines. \n\n"), ["One.", "Two\nlines."]);
        assert!(paragraphs(" \n ").is_empty());
    }
}
