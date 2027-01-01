use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Div, ElementId, Font, FontWeight, Hsla, IndentAdjustment,
    LineFragment, MouseButton, Pixels, Role, SharedString, Stateful, Window, canvas, div, point, px, relative,
};
use gpui_kit::TestSupportExt as _;

use super::flight;
use super::layers::{self, At};
use super::menu::Item;
use super::{TARGET, icon, on_phone, tip};
use crate::images::picture;
use crate::look::{self, Look, Words, u};

pub const CORNER: f32 = 8.;
const LEAST_PLACE: f32 = 0.04;
const LIFT: f32 = 6.;
const BESIDE: f32 = 28.;
const TIGHT: f32 = 130.;
const LOW: f32 = 90.;

type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type Menu = Rc<dyn Fn(&mut Window, &mut App) -> Vec<Item>>;
type Hover = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Cover,
    Wide,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Accent,
    Good,
    Wait,
    Bad,
    Air,
}

impl Tone {
    pub fn colour(self, cx: &App) -> Hsla {
        let look = look::of(cx);
        match self {
            Self::Plain => gpui::white(),
            Self::Accent => look.accent_text,
            Self::Good => look.good,
            Self::Wait => look.wait,
            Self::Bad => look.bad,
            Self::Air => look.air,
        }
    }
}

#[derive(IntoElement)]
pub struct Card {
    id: ElementId,
    shape: Shape,
    title: SharedString,
    season: SharedString,
    line: SharedString,
    line_tone: Tone,
    score: Option<(SharedString, bool)>,
    image: Option<SharedString>,
    large: Option<SharedString>,
    poster: Option<SharedString>,
    colour: Option<SharedString>,
    badge: Option<(SharedString, Tone)>,
    play: Option<(SharedString, Click)>,
    place: Option<f32>,
    done: bool,
    mark: Option<(bool, Click)>,
    seen: bool,
    width: f32,
    current: bool,
    open: Option<Click>,
    aside: Option<Click>,
    menu: Option<Menu>,
    hover: Option<Hover>,
    under: Option<AnyElement>,
    leaves: flight::Art,
    spot: Rc<Cell<Bounds<Pixels>>>,
}

fn card(id: ElementId, shape: Shape, title: SharedString, width: f32) -> Card {
    Card {
        id,
        shape,
        title,
        season: SharedString::default(),
        line: SharedString::default(),
        line_tone: Tone::Plain,
        score: None,
        image: None,
        large: None,
        poster: None,
        colour: None,
        badge: None,
        play: None,
        place: None,
        done: false,
        mark: None,
        seen: false,
        width,
        current: false,
        open: None,
        aside: None,
        menu: None,
        hover: None,
        under: None,
        leaves: flight::Art::default(),
        spot: Rc::default(),
    }
}

pub fn cover_card(id: impl Into<ElementId>, title: impl Into<SharedString>, width: f32) -> Card {
    card(id.into(), Shape::Cover, title.into(), width)
}

pub fn wide_card(id: impl Into<ElementId>, title: impl Into<SharedString>, width: f32) -> Card {
    card(id.into(), Shape::Wide, title.into(), width)
}

pub fn cover_height(width: f32) -> f32 {
    width * 1.5 + 8. + 40. + 2. + 18.
}

pub fn season_height(width: f32) -> f32 {
    cover_height(width) + 2. + 18.
}

pub fn wide_height(width: f32) -> f32 {
    width * 9. / 16. + 8. + 20. + 2. + 18.
}

impl Card {
    pub fn season(self, season: impl Into<SharedString>) -> Self {
        Self { season: season.into(), ..self }
    }

    pub fn line(self, line: impl Into<SharedString>) -> Self {
        Self { line: line.into(), ..self }
    }

    pub fn line_tone(self, line_tone: Tone) -> Self {
        Self { line_tone, ..self }
    }

    pub fn score(self, score: impl Into<SharedString>, own: bool) -> Self {
        Self { score: Some((score.into(), own)), ..self }
    }

    pub fn image(self, image: impl Into<Option<SharedString>>) -> Self {
        Self { image: image.into(), ..self }
    }

    pub fn large(self, large: impl Into<Option<SharedString>>) -> Self {
        Self { large: large.into(), ..self }
    }

    pub fn poster(self, poster: impl Into<Option<SharedString>>) -> Self {
        Self { poster: poster.into(), ..self }
    }

    pub fn colour(self, colour: impl Into<Option<SharedString>>) -> Self {
        Self { colour: colour.into(), ..self }
    }

    pub fn badge(self, words: impl Into<SharedString>, tone: Tone) -> Self {
        Self { badge: Some((words.into(), tone)), ..self }
    }

    pub fn play(
        self,
        words: impl Into<SharedString>,
        click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { play: Some((words.into(), Rc::new(click))), ..self }
    }

    pub fn place(self, place: impl Into<Option<f32>>) -> Self {
        Self { place: place.into(), ..self }
    }

    pub fn done(self, done: bool) -> Self {
        Self { done, ..self }
    }

    pub fn mark(self, on: bool, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { mark: Some((on, Rc::new(click))), ..self }
    }

    pub fn seen(self, seen: bool) -> Self {
        Self { seen, ..self }
    }

    pub fn current(self, current: bool) -> Self {
        Self { current, ..self }
    }

    pub fn on_open(self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { open: Some(Rc::new(click)), ..self }
    }

    pub fn on_aside(self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { aside: Some(Rc::new(click)), ..self }
    }

    pub fn on_hover(self, hover: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        Self { hover: Some(Rc::new(hover)), ..self }
    }

    pub fn menu(self, menu: impl Fn(&mut Window, &mut App) -> Vec<Item> + 'static) -> Self {
        Self { menu: Some(Rc::new(menu)), ..self }
    }

    pub fn under(self, under: impl IntoElement) -> Self {
        Self { under: Some(under.into_any_element()), ..self }
    }

    fn cover(&self) -> bool {
        self.shape == Shape::Cover
    }

    fn picture_height(&self) -> f32 {
        if self.cover() { self.width * 1.5 } else { self.width * 9. / 16. }
    }

    fn filled(&self) -> Option<(f32, bool)> {
        if self.done {
            return Some((1., true));
        }
        self.place.filter(|place| *place > 0.).map(|place| (place, false))
    }

    fn spoken(&self) -> SharedString {
        let badge = self.badge.as_ref().map(|(words, _)| words.clone()).unwrap_or_default();
        let score = self.score.as_ref().map(|(score, own)| {
            let whose = if *own { "your score" } else { "score" };
            SharedString::from(format!("{whose} {score}"))
        });
        let parts = [self.title.clone(), badge, self.line.clone(), score.unwrap_or_default()];
        let said: Vec<&str> = parts.iter().map(SharedString::as_ref).filter(|words| !words.is_empty()).collect();
        said.join(", ").into()
    }
}

pub fn badge(words: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    let look = look::of(cx);
    div()
        .h(u(22.))
        .px(u(8.))
        .flex()
        .items_center()
        .rounded(u(6.))
        .bg(if look.plain { look.page } else { gpui::black().opacity(0.72) })
        .tiny_words()
        .whitespace_nowrap()
        .text_color(if look.plain { look.text } else { tone.colour(cx) })
        .child(words.into())
}

fn filled_line(place: f32, colour: Hsla) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(u(4.))
        .bg(gpui::black().opacity(0.5))
        .child(div().h_full().w(relative(place.clamp(LEAST_PLACE, 1.))).bg(colour))
}

pub fn place_line(place: f32, cx: &App) -> impl IntoElement + use<> {
    filled_line(place, look::of(cx).accent)
}

fn two_lines(title: &SharedString, width: f32, window: &Window) -> (SharedString, Option<SharedString>) {
    let one = f32::from(window.rem_size()) / 16.;
    let font = Font { weight: FontWeight::MEDIUM, ..window.text_style().font() };
    let mut wrapper = window.text_system().line_wrapper(font, px(14. * one));
    let fragments = [LineFragment::text(title)];
    let end = wrapper.wrap_line(&fragments, px(width * one), IndentAdjustment::NoIndent).next();
    match end.and_then(|end| title.split_at_checked(end.ix)) {
        Some((first, rest)) if !rest.trim().is_empty() => {
            let (first, rest) = number_with_its_word(first.trim_end(), rest.trim());
            (first.to_string().into(), Some(rest.into()))
        }
        _ => (title.clone(), None),
    }
}

fn number_with_its_word<'a>(first: &'a str, rest: &str) -> (&'a str, String) {
    let lonely = rest.len() <= 4 && rest.chars().all(|letter| letter.is_ascii_digit() || "IVX".contains(letter));
    match first.rsplit_once(' ') {
        Some((before, word)) if lonely => (before.trim_end(), format!("{word} {rest}")),
        _ => (first, rest.to_string()),
    }
}

fn picture_ring() -> Vec<BoxShadow> {
    let line = |colour: Hsla, wide: f32| BoxShadow {
        color: colour,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(wide),
        inset: false,
    };
    vec![line(gpui::black(), 4.), line(gpui::white(), 3.)]
}

fn small_button(id: &'static str, name: SharedString, click: Click) -> Stateful<Div> {
    div().id(id).group("small").role(Role::Button).aria_label(name).flex().flex_none().cursor_pointer().on_click(
        move |event, window, cx| {
            cx.stop_propagation();
            click(event, window, cx);
        },
    )
}

fn on_picture() -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(gpui::black().opacity(0.6))
        .text_color(gpui::white())
        .group_hover("small", |face| face.bg(gpui::black().opacity(0.85)))
}

fn mark_button(on: bool, title: &str, click: Click, look: &Look) -> impl IntoElement + use<> {
    let (words, sign) = if on { ("On your list", "bookmark-fill") } else { ("Add to your list", "bookmark") };
    let ink = if on && !look.plain { look.accent_text } else { gpui::white() };
    let name = if on { format!("{words}. Change it, {title}") } else { format!("{words}, {title}") };
    small_button("mark", name.into(), click)
        .absolute()
        .top_0()
        .right_0()
        .size(u(TARGET))
        .items_center()
        .justify_center()
        .tooltip(tip(words))
        .child(on_picture().size(u(32.)).child(icon(sign).size(u(16.)).text_color(ink)))
        .test_support()
}

fn play_button(words: SharedString, title: &str, cover: bool, click: Click) -> impl IntoElement + use<> {
    let sign = icon("play").size(u(if cover { 14. } else { 18. })).text_color(gpui::white());
    let face = if cover {
        on_picture()
            .h(u(32.))
            .pl(u(10.))
            .pr(u(12.))
            .gap(u(6.))
            .tiny_words()
            .text_color(gpui::white())
            .child(sign)
            .child(words.clone())
    } else {
        on_picture().size(u(TARGET)).child(sign)
    };
    let name = format!("{words}, {title}");
    small_button("play", name.into(), click)
        .absolute()
        .left_0()
        .bottom(u(LIFT))
        .p(u(if cover { 6. } else { 8. }))
        .child(face)
        .test_support()
}

fn more_button(title: SharedString, menu: Menu, look: &Look) -> impl IntoElement + use<> {
    let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let measured = place.clone();
    let over = look.control;
    let name = SharedString::from(format!("More for {title}"));
    let click = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
        let items = menu(window, cx);
        layers::menu(title.clone(), items, At::UnderRight(place.get()), window, cx);
    };
    small_button("more", name, Rc::new(click))
        .relative()
        .mt(u(-12.))
        .mr(u(-12.))
        .size(u(TARGET))
        .items_center()
        .justify_center()
        .tooltip(tip("More"))
        .child(canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().inset_0())
        .child(
            div()
                .size(u(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .group_hover("small", move |face| face.bg(over))
                .child(icon("ellipsis").size(u(18.)).text_color(look.muted)),
        )
        .test_support()
}

impl Card {
    fn tight(&self) -> bool {
        on_phone() && self.cover() && self.width < TIGHT
    }

    fn art(&mut self, look: &Look) -> AnyElement {
        let cover = self.cover();
        let title = self.title.clone();
        let letter = title.chars().next().map(|first| first.to_uppercase().to_string()).unwrap_or_default();
        let ink = look.muted;
        let missing = move |_: &mut Window, _: &mut App| {
            div()
                .size_full()
                .p(u(12.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(u(8.))
                .text_color(ink)
                .child(div().title_words().text_size(u(40.)).line_height(u(48.)).child(SharedString::from(letter)))
                .when(cover, |all| {
                    all.child(div().small_words().text_center().line_clamp(3).text_ellipsis().child(title))
                })
        };
        let seen = self.seen;
        let whole = |art: crate::images::Picture| {
            art.absolute().inset_0().rounded(u(CORNER)).when(seen, |art| art.opacity(0.6))
        };
        let poster = self.poster.take().filter(|_| self.image.is_none());
        if let Some(poster) = poster {
            return div()
                .absolute()
                .inset_0()
                .child(whole(picture(poster.clone()).colour(self.colour.take()).soft()))
                .child(whole(picture(poster).whole()).missing(missing))
                .into_any_element();
        }
        let art = picture(self.image.take()).large(self.large.take()).colour(self.colour.take());
        let art = if cover { art } else { art.at(0.5, 0.2) };
        whole(art).missing(missing).into_any_element()
    }

    fn plate(&mut self, ring: bool, look: &Look, cx: &mut App) -> impl IntoElement + use<> {
        let cover = self.cover();
        let filled = self.filled();
        let title = self.title.clone();
        let click = if cover { self.open.clone() } else { self.play.as_ref().map(|(_, play)| play.clone()) };
        let (art, spot) = (self.leaves.clone(), self.spot.clone());
        let name = match (&self.play, cover) {
            (Some((words, _)), false) => format!("{words}, {title}"),
            _ => format!("Open {title}"),
        };
        let crowded = self.tight() && self.badge.is_some();
        let mark = self.mark.take().filter(|(on, _)| !self.tight() || *on && !crowded);
        let mark = mark.map(|(on, click)| mark_button(on, &title, click, look));
        let play = self.play.take().map(|(words, click)| play_button(words, &title, cover, click));
        let over_play = play.is_some() && mark.is_none() && !cover && self.picture_height() < LOW;
        let edge = if look.plain { look.accent } else { look.accent_text.opacity(0.5) };
        let rest = if look.plain { look.line } else { gpui::white().opacity(0.08) };
        let line = |(place, done): (f32, bool)| {
            let line = filled_line(place, if done { look.good_mark } else { look.accent });
            div().absolute().inset_0().rounded(u(CORNER)).overflow_hidden().child(line)
        };
        div()
            .id("picture")
            .group("card")
            .role(if cover { Role::Link } else { Role::Button })
            .aria_label(SharedString::from(name))
            .relative()
            .w_full()
            .h(u(self.picture_height()))
            .rounded(u(CORNER))
            .bg(look.card)
            .when(ring, |plate| plate.shadow(picture_ring()))
            .when_some(click, |plate, click| {
                let measured = spot.clone();
                let measure = canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().inset_0();
                plate.cursor_pointer().when(cover, |plate| plate.child(measure)).on_click(move |event, window, cx| {
                    if cover {
                        flight::lift(art.clone(), spot.get(), window, cx);
                    }
                    click(event, window, cx);
                })
            })
            .child(self.art(look))
            .children(filled.map(line))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(u(CORNER))
                    .border_1()
                    .border_color(rest)
                    .group_hover("card", move |line| line.border_color(edge)),
            )
            .children(self.badge.take().map(|(words, tone)| {
                let place = div().absolute().top(u(8.)).child(badge(words, tone, cx));
                if over_play { place.right(u(8.)) } else { place.left(u(8.)) }
            }))
            .children(play)
            .children(mark)
            .test_support()
    }

    fn words(&mut self, look: &Look, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let cover = self.cover();
        let ink = if self.line_tone == Tone::Plain { look.muted } else { self.line_tone.colour(cx) };
        let (art, spot) = (self.leaves.clone(), self.spot.clone());
        let score = self.score.take().map(|(score, own)| {
            let ink = if own { look.accent_text } else { look.wait };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(4.))
                .text_color(ink)
                .child(icon("star-fill").size(u(12.)).text_color(ink))
                .child(score)
        });
        let beside = self.menu.is_some() && !self.tight();
        let (first, rest) = if cover {
            two_lines(&self.title, self.width - if beside { BESIDE } else { 0. }, window)
        } else {
            (self.title.clone(), None)
        };
        let season = self.season.clone();
        let (upper, lower) = if season.is_empty() { (None, score) } else { (score, None) };
        let row = |words: SharedString, ink: Hsla| {
            let words = div().flex_1().min_w_0().truncate().text_color(ink).child(words);
            div().pt(u(2.)).flex().items_center().gap(u(8.)).small_words().child(words)
        };
        div()
            .id("words")
            .role(Role::Link)
            .aria_label(self.title.clone())
            .w_full()
            .when_some(self.open.clone(), |words, open| {
                words.cursor_pointer().on_click(move |event, window, cx| {
                    if cover {
                        flight::lift(art.clone(), spot.get(), window, cx);
                    }
                    open(event, window, cx);
                })
            })
            .child(
                div()
                    .label_words()
                    .text_color(look.text)
                    .when(cover && season.is_empty(), |title| title.min_h(u(40.)))
                    .child(div().when(beside, |line| line.pr(u(BESIDE - 2.))).truncate().child(first))
                    .children(rest.map(|rest| div().truncate().child(rest))),
            )
            .when(!season.is_empty(), |words| words.child(row(season, look.muted).children(upper)))
            .when(!self.line.is_empty() || lower.is_some(), |words| {
                words.child(row(self.line.clone(), ink).children(lower))
            })
            .test_support()
    }
}

impl RenderOnce for Card {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        self.leaves = flight::Art { url: self.image.clone(), large: self.large.clone() };
        let ring = self.current && window.last_input_was_keyboard();
        let title = self.title.clone();
        let spoken = self.spoken();
        let menu = self.menu.clone();
        let more = self.menu.clone().filter(|_| !self.tight());
        let more = more.map(|menu| more_button(title.clone(), menu, &look));
        let plate = self.plate(ring, &look, cx);
        let words = self.words(&look, window, cx);
        div()
            .id(self.id)
            .role(Role::ListItem)
            .aria_label(spoken)
            .when(self.current, |card| card.aria_active_descendant())
            .w(u(self.width))
            .flex_none()
            .flex()
            .flex_col()
            .when_some(self.hover, |card, hover| card.on_hover(move |on, window, cx| hover(on, window, cx)))
            .when_some(self.aside, |card, aside| {
                card.on_aux_click(move |event, window, cx| {
                    if event.is_middle_click() {
                        aside(event, window, cx);
                    }
                })
            })
            .when_some(menu, |card, menu| {
                card.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    let items = menu(window, cx);
                    layers::menu(title.clone(), items, At::Point(event.position), window, cx);
                })
            })
            .child(plate)
            .child(
                div()
                    .relative()
                    .pt(u(8.))
                    .child(words)
                    .children(more.map(|more| div().absolute().top(u(8.)).right_0().child(more))),
            )
            .children(self.under)
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_reads_as_one_line() {
        let card = cover_card("a", "Frieren", 150.).line("Ep 7 next · 3 new").badge("New Ep 9", Tone::Air);
        assert_eq!(card.spoken(), "Frieren, New Ep 9, Ep 7 next · 3 new");
        assert_eq!(wide_card("b", "Bleach", 200.).score("8.5", true).spoken(), "Bleach, your score 8.5");
    }

    #[test]
    fn a_number_never_stands_alone_on_the_second_line() {
        assert_eq!(number_with_its_word("Black Clover Season", "2"), ("Black Clover", "Season 2".into()));
        assert_eq!(number_with_its_word("Overlord", "IV"), ("Overlord", "IV".into()));
        assert_eq!(number_with_its_word("Even the Student", "Council"), ("Even the Student", "Council".into()));
    }

    #[test]
    fn a_finished_show_has_a_full_line_and_an_unstarted_one_none() {
        assert_eq!(cover_card("a", "A", 150.).filled(), None);
        assert_eq!(cover_card("a", "A", 150.).place(0.).filled(), None);
        assert_eq!(cover_card("a", "A", 150.).place(0.3).filled(), Some((0.3, false)));
        assert_eq!(cover_card("a", "A", 150.).place(0.3).done(true).filled(), Some((1., true)));
    }
}
