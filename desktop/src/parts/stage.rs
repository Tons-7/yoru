#![allow(dead_code)]

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Background, Context, Div, Hsla, SharedString, Window, black, div, linear_color_stop, linear_gradient, px,
};

use super::{Space, rail};
use crate::images::{picture, real};
use crate::look::{self, Class, Words, u};
use crate::server::browse::{Card, Drawn};
use crate::server::shows::Page;

const TOP: f32 = 56.;
const EDIT_HOME: f32 = 152.;
const FADE: Duration = Duration::from_millis(700);
const SHORT_FADE: Duration = Duration::from_millis(80);
const WIDE: f32 = 16. / 9.;
const UPRIGHT: f32 = 2. / 3.;
const BANNER_PIXELS: f32 = 400.;
const MOST_STRETCH: f32 = 1.25;
const FILL: f32 = 0.22;
const DIM: f32 = 0.55;
const BELOW: f32 = 0.45;
const BELOW_SMALL: f32 = 0.8;
const BEFORE_TEXT_END: f32 = 0.12;
const AFTER_TEXT_END: f32 = 0.38;
const BAR_SHADE: f32 = 112.;
const BAR_DARK: f32 = 0.7;
const BAR_EVEN: f32 = 0.32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Key,
    Banner,
    Cover,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Art {
    pub kind: Kind,
    pub url: SharedString,
    pub colour: Option<SharedString>,
}

impl Art {
    pub fn best(key: Option<&str>, banner: Option<&str>, cover: Option<&str>, colour: Option<&str>) -> Option<Self> {
        [(Kind::Key, key), (Kind::Banner, banner), (Kind::Cover, cover)]
            .into_iter()
            .find_map(|(kind, url)| Some((kind, url.filter(|url| real(url))?)))
            .map(|(kind, url)| Self {
                kind,
                url: SharedString::from(url.to_string()),
                colour: colour.map(|colour| SharedString::from(colour.to_string())),
            })
    }

    pub fn of_card(card: &Card) -> Option<Self> {
        let cover = card.cover_large.as_deref().filter(|url| real(url)).or(card.cover.as_deref());
        let key = card.art.as_ref().and_then(Drawn::key);
        Self::best(key, card.banner.as_deref(), cover, card.color.as_deref())
    }

    pub fn of_page(page: &Page) -> Option<Self> {
        let (key, facts) = (page.art.as_ref().and_then(Drawn::key), &page.facts);
        Self::best(key, Some(&facts.banner), Some(&facts.cover), Some(&facts.color))
    }

    pub fn ahead(&self, room: Room, window: &Window, cx: &mut App) {
        let place = placed(self.kind, room.sharp(window));
        let side = |length: f32| window.rem_size() * (length / 16.);
        picture(self.url.clone()).made_for(side(place.wide), side(place.tall)).ahead(window, cx);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub class: Class,
    pub width: f32,
    pub height: f32,
    pub buttons: f32,
    pub after: f32,
    pub words: f32,
    pub text_right: f32,
    pub floor: f32,
    aside: f32,
    pixels: f32,
    plain: bool,
}

impl Room {
    pub fn home(space: Space) -> Self {
        let height = match space.class {
            _ if space.height < 640. => 300.,
            Class::S | Class::M => 360.,
            Class::L if space.height < 1000. => 480.,
            Class::XL if space.height >= 1200. => 700.,
            _ => 560.,
        };
        let (buttons, after) = match space.class {
            Class::S | Class::M => (height - 164., height - 100.),
            Class::L => (height - 184., height - 112.),
            Class::XL => (height - 200., height - 112.),
        };
        Self { aside: EDIT_HOME, ..Self::new(space, height, buttons, after, buttons - 12.) }
    }

    pub fn show(space: Space) -> Self {
        let (height, buttons) = match space.class {
            Class::S | Class::M => (372., 268.),
            Class::L if space.page < 1500. => (440., 292.),
            Class::L => (480., 316.),
            Class::XL => (560., 396.),
        };
        Self::new(space, height, buttons, height - 76., height - 88.)
    }

    pub fn new(space: Space, height: f32, buttons: f32, after: f32, floor: f32) -> Self {
        let words = match space.class {
            Class::S | Class::M => space.content.min(480.),
            Class::L => 640.,
            Class::XL => 900.,
        };
        Self {
            class: space.class,
            width: space.page + rail(),
            height,
            buttons,
            after,
            words,
            text_right: space.left() + words,
            floor,
            aside: 0.,
            pixels: 1.,
            plain: false,
        }
    }

    pub fn text_to(self, text_right: f32) -> Self {
        Self { text_right, ..self }
    }

    fn sharp(self, window: &Window) -> Self {
        Self { pixels: window.scale_factor() * f32::from(window.rem_size()) / 16., ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    left: f32,
    top: f32,
    wide: f32,
    tall: f32,
}

fn placed(kind: Kind, room: Room) -> Place {
    let right = |wide: f32, tall: f32, top: f32, side: f32| Place { left: room.width - side - wide, top, wide, tall };
    if kind == Kind::Cover && (room.class != Class::S || room.plain) {
        let tall = (room.height - 144.).min(room.floor - TOP).max(0.);
        let side = if room.class <= Class::M { 24. } else { 64. };
        return right(tall * UPRIGHT, tall, TOP, side + room.aside);
    }
    if room.plain {
        let free = (room.width - room.text_right - room.aside - 48.).max(0.);
        let tall = (room.floor - TOP).min(free / WIDE).max(0.);
        return right(tall * WIDE, tall, TOP, 24. + room.aside);
    }
    if room.class == Class::S {
        return Place { left: 0., top: 0., wide: room.width, tall: room.height };
    }
    let wide = (room.height * WIDE).min(room.width);
    let tall = match kind {
        Kind::Banner => room.height.min(BANNER_PIXELS * MOST_STRETCH / room.pixels),
        _ => room.height,
    };
    right(wide, tall, 0., 0.)
}

fn stops(place: Place, text_right: f32) -> (f32, f32) {
    let end = ((text_right - place.left) / place.wide.max(1.)).clamp(0., 1.);
    ((end - BEFORE_TEXT_END).max(0.), (end + AFTER_TEXT_END).min(1.))
}

fn across(from: Hsla, at: f32, to: Hsla, until: f32) -> Background {
    linear_gradient(90., linear_color_stop(from, at), linear_color_stop(to, until))
}

fn upward(colour: Hsla, until: f32) -> Background {
    linear_gradient(0., linear_color_stop(colour, 0.), linear_color_stop(colour.opacity(0.), until))
}

fn at(place: Place) -> Div {
    div().absolute().left(u(place.left)).top(u(place.top)).w(u(place.wide)).h(u(place.tall))
}

fn mix(same: bool, shown: f32) -> (f32, f32) {
    if same { (1., shown) } else { ((1. - 2. * shown).max(0.), (2. * shown - 1.).max(0.)) }
}

fn over() -> Div {
    div().absolute().inset_0()
}

fn layer(arts: &[(&Art, f32)], room: Room, cx: &App) -> Option<Div> {
    let look = look::of(cx);
    let (page, clear) = (look.page, look.page.opacity(0.));
    let kind = arts.first()?.0.kind;
    let place = placed(kind, room);
    let upright = kind == Kind::Cover && room.class != Class::S;
    if room.plain {
        let images = arts.iter().map(|(art, shown)| over().opacity(*shown).child(picture(art.url.clone()).size_full()));
        return Some(over().child(at(place).children(images)));
    }
    let start = (room.text_right / room.width).clamp(0., 0.95);
    let fills = arts.iter().enumerate().filter_map(|(at, (art, shown))| {
        let colour = look::cover_colour(art.colour.as_deref())?;
        let strength = FILL * shown * arts.get(at + 1).map_or(1., |(_, next)| 1. - next);
        Some(over().bg(across(colour.opacity(0.), start, colour.opacity(strength), 1.)))
    });
    let tall = if upright { room.height } else { place.tall };
    let behind =
        div().absolute().left_0().top_0().w_full().h(u(tall)).children(fills).child(over().bg(upward(page, BELOW)));
    let whole = over().child(behind);
    if upright {
        let cards = arts.iter().map(|(art, shown)| {
            let card = picture(art.url.clone()).size_full().colour(art.colour.clone()).rounded(u(12.));
            at(place).rounded(u(12.)).shadow(look.lifted()).opacity(*shown).child(card)
        });
        return Some(whole.children(cards));
    }
    let images = arts.iter().map(|(art, shown)| {
        over().opacity(*shown).child(picture(art.url.clone()).size_full().bg(gpui::transparent_black()))
    });
    let shade = if room.class == Class::S {
        over().bg(page.opacity(DIM))
    } else {
        let (full, gone) = stops(place, room.text_right);
        over().bg(across(page, full, clear, gone))
    };
    let below = upward(page, if room.class == Class::S { BELOW_SMALL } else { BELOW });
    Some(whole.child(at(place).overflow_hidden().children(images).child(shade).child(over().bg(below))))
}

fn above(room: Room) -> Option<Div> {
    let (dark, clear) = (black().opacity(BAR_DARK), black().opacity(0.));
    let shade = linear_gradient(180., linear_color_stop(dark, BAR_EVEN), linear_color_stop(clear, 1.));
    (!room.plain).then(|| div().absolute().left_0().right_0().top_0().h(u(BAR_SHADE)).bg(shade))
}

pub struct Scene {
    art: Option<Art>,
    before: Option<Art>,
    room: Option<Room>,
    since: Instant,
}

impl Scene {
    pub fn new() -> Self {
        Self { art: None, before: None, room: None, since: Instant::now() }
    }

    pub fn show(&mut self, art: Option<Art>, room: Room, cx: &mut Context<Self>) {
        if self.room != Some(room) {
            self.room = Some(room);
            cx.notify();
        }
        if self.art != art {
            self.before = std::mem::replace(&mut self.art, art);
            self.since = Instant::now();
            cx.notify();
        }
    }

    fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) -> f32 {
        if self.before.is_none() {
            return 1.;
        }
        let time = if cx.reduce_motion() { SHORT_FADE } else { FADE };
        let part = self.since.elapsed().as_secs_f32() / time.as_secs_f32();
        if part >= 1. {
            self.before = None;
            return 1.;
        }
        window.request_animation_frame();
        part * part * (3. - 2. * part)
    }
}

impl Render for Scene {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown(window, cx);
        let plain = look::of(cx).plain;
        let room = self.room.map(|room| Room { plain, ..room.sharp(window) });
        let (old, new) = (self.before.as_ref(), self.art.as_ref());
        let same = old.is_none() || old.map(|art| art.kind) == new.map(|art| art.kind);
        let (leaving, coming) = mix(same, shown);
        let arts = [old.map(|art| (art, leaving)), new.map(|art| (art, coming))];
        let arts: Vec<_> = arts.into_iter().flatten().filter(|(_, shown)| *shown > 0.).collect();
        div()
            .absolute()
            .left_0()
            .top_0()
            .w_full()
            .h(u(room.map_or(0., |room| room.height)))
            .overflow_hidden()
            .children(room.and_then(|room| layer(&arts, room, cx)))
            .children(room.and_then(above))
    }
}

pub fn words_box(space: Space, room: Room) -> Div {
    div()
        .absolute()
        .left(u(space.left()))
        .top(u(TOP))
        .h(u((room.buttons - TOP).max(0.)))
        .w(u(room.words))
        .flex()
        .flex_col()
        .justify_end()
}

pub fn buttons_box(space: Space, room: Room) -> Div {
    div().absolute().left(u(space.left())).top(u(room.buttons)).h(u(48.)).flex().items_center().gap(u(8.))
}

pub fn chip(words: impl Into<SharedString>, colour: Hsla, cx: &App) -> Div {
    let look = look::of(cx);
    div()
        .h(u(24.))
        .px(u(8.))
        .flex()
        .flex_none()
        .items_center()
        .rounded(u(6.))
        .bg(look.card)
        .when(look.plain, |chip| chip.border(px(1.)).border_color(look.line))
        .label_words()
        .text_color(colour)
        .child(words.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::theme::{Colour, Palette, Theme, contrast};

    const WINDOWS: [(f32, f32); 4] = [(900., 700.), (1360., 860.), (1707., 1067.), (2560., 1440.)];

    fn home(width: f32, height: f32) -> Room {
        Room::home(Space::new(width, height))
    }

    #[test]
    fn the_bar_stays_readable_on_white_art_in_every_theme() {
        let left = ((1. - BAR_DARK) * 255.).round() as u8;
        let shaded = Colour { r: left, g: left, b: left, a: 1. };
        for theme in Theme::ALL {
            let palette = Palette::of(theme, None, false, false);
            for ink in [palette.base_300, palette.accent_300] {
                assert!(contrast(ink, shaded) >= 3., "{theme:?} {}", contrast(ink, shaded));
            }
        }
        assert!(BAR_SHADE * BAR_EVEN >= 34.);
    }

    #[test]
    fn pictures_of_two_shapes_are_never_seen_together() {
        for step in 0..=10 {
            let (old, new) = mix(false, step as f32 / 10.);
            assert!(old == 0. || new == 0., "{step}");
        }
        assert_eq!((mix(false, 0.), mix(false, 1.)), ((1., 0.), (0., 1.)));
        assert_eq!((mix(true, 0.), mix(true, 1.)), ((1., 0.), (1., 1.)));
    }

    #[test]
    fn the_stage_stands_as_designed() {
        for (width, height, stage, buttons, after) in [
            (900., 700., 360., 196., 260.),
            (1360., 860., 480., 296., 368.),
            (1707., 1067., 560., 376., 448.),
            (2560., 1440., 700., 500., 588.),
            (2560., 1100., 560., 360., 448.),
            (900., 600., 300., 136., 200.),
        ] {
            let room = home(width, height);
            assert_eq!((room.height, room.buttons, room.after), (stage, buttons, after), "{width} x {height}");
        }
    }

    #[test]
    fn key_art_is_whole_and_ends_at_the_right_edge() {
        for (width, height, wide) in [(900., 700., 640.), (1360., 860., 853.), (2560., 1440., 1244.)] {
            let place = placed(Kind::Key, home(width, height));
            assert!((place.wide - wide).abs() < 1., "{}", place.wide);
            assert!((place.left + place.wide - width).abs() < 0.1);
            assert!((place.wide / place.tall - WIDE).abs() < 0.01);
        }
    }

    #[test]
    fn a_banner_is_never_stretched_far() {
        let room = Room { pixels: 1.5, ..home(1360., 860.) };
        assert!(placed(Kind::Banner, room).tall * 1.5 <= 500.1);
        assert_eq!(placed(Kind::Banner, home(1360., 860.)).tall, 480.);
    }

    #[test]
    fn a_cover_stays_beside_the_text_and_above_the_buttons_on_home() {
        for (width, height) in WINDOWS {
            let room = home(width, height);
            let place = placed(Kind::Cover, room);
            assert!(place.top + place.tall <= room.buttons, "{width}");
            assert!(place.left >= room.text_right, "{width}: {} {}", place.left, room.text_right);
        }
    }

    #[test]
    fn the_shade_is_full_where_text_stands() {
        for (width, height) in WINDOWS {
            let room = home(width, height);
            let (full, gone) = stops(placed(Kind::Key, room), room.text_right);
            assert!((0. ..=1.).contains(&full) && full < gone && gone <= 1.);
        }
        assert_eq!(stops(Place { left: 500., top: 0., wide: 500., tall: 300. }, 100.), (0., 0.38));
    }

    #[test]
    fn a_contrast_theme_puts_the_picture_beside_the_text() {
        let room = Room { plain: true, ..home(1360., 860.) };
        for kind in [Kind::Key, Kind::Banner, Kind::Cover] {
            let place = placed(kind, room);
            assert!(place.left >= room.text_right && place.top + place.tall <= room.buttons, "{kind:?}");
        }
    }

    #[test]
    fn the_first_real_picture_is_taken() {
        let kind = |key, banner, cover| Art::best(key, banner, cover, None).map(|art| art.kind);
        assert_eq!(kind(Some("/a"), Some("b"), Some("c")), Some(Kind::Key));
        assert_eq!(kind(None, Some("b"), Some("c")), Some(Kind::Banner));
        assert_eq!(kind(None, Some(""), Some("c")), Some(Kind::Cover));
        assert_eq!(kind(None, None, Some("https://x/questionmark_23.gif")), None);
    }

    #[test]
    fn the_servers_picture_leads_only_when_it_is_key_art() {
        let kind = |kind: &str| {
            let art = Drawn { url: "/api/art/1?v=a".into(), kind: kind.into() };
            let card = Card { banner: Some("https://x/b.jpg".into()), art: Some(art.clone()), ..Card::default() };
            let page = Page { art: Some(art), ..Page::default() };
            (Art::of_card(&card).map(|art| art.kind), Art::of_page(&page).map(|art| art.kind))
        };
        assert_eq!(kind("key"), (Some(Kind::Key), Some(Kind::Key)));
        assert_eq!(kind("banner"), (Some(Kind::Banner), None));
    }
}
