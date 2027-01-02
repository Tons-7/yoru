use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, KeyDownEvent, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::bits::{aside, bone, failed, go, head, padded};
use super::follow::Follow;
use super::jump::There;
use super::rail::{Cut, GAP, Rail};
use super::whole::Whole;
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::card::{CORNER, Tone, badge};
use crate::parts::settle::settle;
use crate::parts::{Space, TARGET, ring, ring_inside, tip};
use crate::rules::library::person_name;
use crate::rules::show::{CAST_MOST, CAST_SHOWN, cast_button, voice_of, voice_words};
use crate::server::shows::{Character, Voice};
use crate::state::fetching::CastOf;
use crate::state::places::Place;
use crate::state::store::{Look, Watch, watch};

const FAILED: &str = "The cast couldn't be loaded.";
const WIDE: f32 = 116.;
const TALL: f32 = 174.;
const FACE: f32 = 36.;

pub struct Cast {
    whole: Entity<Whole>,
    id: i64,
    told: Option<Watch<CastOf>>,
    rail: Rail,
    open: bool,
    follow: Follow,
}

pub fn there(look: &Look<Vec<Character>>) -> There {
    match look {
        Look::Loading => There::Coming,
        Look::Shown(all) | Look::Old(all, _) if all.is_empty() => There::No,
        Look::Shown(_) | Look::Old(..) => There::Yes,
        Look::Failed(_) | Look::Away => There::Failed,
    }
}

fn letter(name: &str, size: f32, cx: &App) -> impl Fn(&mut Window, &mut App) -> gpui::Div + 'static {
    let first = name.chars().next().map(|first| first.to_uppercase().to_string()).unwrap_or_default();
    let ink = look::of(cx).muted;
    move |_, _| {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .title_words()
            .text_size(u(size))
            .line_height(u(size * 1.2))
            .text_color(ink)
            .child(first.clone())
    }
}

pub fn face(id: i64, name: &str, image: &str, under: &str, wide: Option<f32>, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let (over, line) = (look.hover_row, ring_inside(look));
    let url = Some(image).filter(|url| !url.is_empty()).map(|url| SharedString::from(url.to_string()));
    let spoken = if under.is_empty() { name.to_string() } else { format!("{name}, {under}") };
    let row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(6.))
        .min_h(u(TARGET))
        .p(u(4.))
        .pr(u(0.))
        .rounded(u(8.))
        .when_some(wide, |row, wide| row.w(u(wide)))
        .child(
            picture(url)
                .from_top()
                .missing(letter(name, 16., cx))
                .size(u(FACE))
                .flex_none()
                .rounded_full()
                .bg(look.card),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .small_words()
                .text_color(look.body)
                .line_clamp(2)
                .text_ellipsis()
                .child(name.to_string()),
        );
    if id <= 0 {
        return row.into_any_element();
    }
    row.id(("person", id as u64))
        .role(Role::Link)
        .aria_label(SharedString::from(spoken))
        .tab_index(0)
        .cursor_pointer()
        .hover(move |row| row.bg(over))
        .focus_visible(move |row| row.shadow(line))
        .on_click(go(Place::Person(id)))
        .on_aux_click(aside(Place::Person(id)))
        .test_support()
        .into_any_element()
}

fn spoken_by(voice: &Voice, dubbed: bool, cx: &App) -> AnyElement {
    face(voice.id, &voice_words(voice, dubbed), &voice.image, "voice", Some(WIDE + 8.), cx)
}

fn portrait(one: &Character, dubbed: bool, ringed: bool, alone: bool, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let name = person_name(&one.name);
    let main = one.role.eq_ignore_ascii_case("main");
    let url = Some(one.image.as_str()).filter(|url| !url.is_empty()).map(|url| SharedString::from(url.to_string()));
    let spoken = if main { format!("{name}, main character") } else { name.clone() };
    let (ring, over, around) = (ring_inside(look), look.text, ring(look));
    let place = Place::Character(one.id);
    let opens = one.id > 0;
    let art = div()
        .relative()
        .w_full()
        .h(u(TALL))
        .rounded(u(CORNER))
        .bg(look.card)
        .child(picture(url).from_top().missing(letter(&name, 40., cx)).absolute().inset_0().rounded(u(CORNER)))
        .when(main, |art| art.child(div().absolute().left(u(8.)).top(u(8.)).child(badge("Main", Tone::Plain, cx))))
        .when(ringed, |art| art.child(div().absolute().inset_0().rounded(u(CORNER)).shadow(ring)));
    let card = div()
        .id(("character", one.id.unsigned_abs()))
        .role(Role::Link)
        .aria_label(SharedString::from(spoken))
        .w_full()
        .rounded(u(CORNER))
        .text_color(look.text)
        .when(ringed, |card| card.aria_active_descendant())
        .child(art)
        .child(div().pt(u(8.)).label_words().min_h(u(48.)).line_clamp(2).text_ellipsis().child(name.clone()))
        .tooltip(tip(name));
    let card = if opens {
        card.cursor_pointer()
            .hover(move |card| card.text_color(over).opacity(0.9))
            .when(alone, |card| card.tab_index(0).focus_visible(move |card| card.shadow(around)))
            .on_click(go(place.clone()))
            .on_aux_click(aside(place))
    } else {
        card
    };
    div()
        .w(u(WIDE))
        .flex_none()
        .child(card.test_support())
        .children(voice_of(one, dubbed).map(|voice| div().mx(u(-4.)).child(spoken_by(voice, dubbed, cx))))
        .into_any_element()
}

impl Cast {
    pub fn new(whole: Entity<Whole>, follow: Follow, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        let id = whole.read(cx).id;
        Self { whole, id, told: None, rail: Rail::new(cx), open: false, follow }
    }

    pub fn near(&mut self, cx: &mut Context<Self>) {
        if self.told.is_none() {
            self.told = Some(watch(CastOf(self.id), cx));
            cx.notify();
        }
    }

    pub fn refresh(&self, cx: &mut Context<Self>) {
        if let Some(told) = &self.told {
            told.again(cx);
        }
    }

    fn look(&self, cx: &App) -> Look<Vec<Character>> {
        self.told.as_ref().map_or(Look::Loading, |told| told.look(cx))
    }

    fn told(&self, cx: &App) -> Option<Arc<Vec<Character>>> {
        self.look(cx).data().cloned()
    }

    pub fn there(&self, cx: &App) -> There {
        there(&self.look(cx))
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rail.focus.is_focused(window) {
            return;
        }
        if self.rail.key(event, cx.entity_id(), window, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let id = self.told(cx).and_then(|all| all.get(self.rail.at).map(|one| one.id)).filter(|id| *id > 0);
        let enter = event.keystroke.key == "enter" && !event.keystroke.modifiers.modified();
        if let Some(id) = id.filter(|_| enter) {
            cx.stop_propagation();
            nav::open(Place::Character(id), window, cx);
        }
    }

    fn grid(&self, all: &[Character], space: Space, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let dubbed = self.whole.read(cx).dubbed(cx);
        let columns = Cut::fixed(WIDE, space).whole.max(1);
        let mut rows = Vec::new();
        for (at, line) in all[..all.len().min(CAST_MOST)].chunks(columns).enumerate() {
            let cards: Vec<_> = line.iter().map(|one| portrait(one, dubbed, false, true, cx)).collect();
            let row = div().flex().items_start().gap(u(GAP)).children(cards);
            rows.push(self.follow.hold(("cast-row", at), row, window, cx));
        }
        padded(space).py(u(4.)).flex().flex_col().gap(u(GAP)).children(rows)
    }
}

impl Render for Cast {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let whole = div();
        match self.there(cx) {
            There::No => return whole,
            There::Coming => {
                let one = || div().flex().flex_col().gap(u(8.)).child(bone(WIDE, TALL, cx)).child(bone(84., 14., cx));
                let some = (0..Cut::fixed(WIDE, space).whole).map(|_| one());
                return whole
                    .child(head("Cast", "", div(), space, cx))
                    .child(padded(space).py(u(4.)).h(u(TALL + 108.)).flex().gap(u(GAP)).children(some));
            }
            There::Failed => {
                let view = cx.entity();
                let again = move |cx: &mut App| view.update(cx, |cast, cx| cast.refresh(cx));
                return whole.child(head("Cast", "", div(), space, cx)).child(failed(
                    "cast-again",
                    FAILED,
                    again,
                    space,
                    cx,
                ));
            }
            There::Yes => {}
        }
        let Some(all) = self.told(cx) else { return whole };
        let more = cast_button(all.len(), self.open).map(|words| {
            button("all-cast", words).plain().opens(self.open).on_click(cx.listener(|cast, _, _, cx| {
                cast.open = !cast.open;
                cx.notify();
            }))
        });
        if self.open {
            let grid = self.grid(&all, space, window, cx);
            let grid = settle("cast-fold", true, grid);
            return whole.child(head("Cast", "", div().children(more), space, cx)).child(grid);
        }
        self.rail.fill(all.len().min(CAST_SHOWN));
        let dubbed = self.whole.read(cx).dubbed(cx);
        let rail = self.rail.clone();
        let tools = div().flex().flex_none().items_center().children(more).child(rail.arrows(window, cx));
        let row = rail.draw(
            "Cast",
            Cut::fixed(WIDE, space),
            Self::key,
            |at, on, window, cx| portrait(&all[at], dubbed, on && window.last_input_was_keyboard(), false, cx),
            window,
            cx,
        );
        whole.child(head("Cast", "", tools, space, cx)).child(settle("cast-fold", false, row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_cast_is_left_out_and_a_failed_one_says_so() {
        assert_eq!(there(&Look::Shown(Arc::new(Vec::new()))), There::No);
        assert_eq!(there(&Look::Shown(Arc::new(vec![Character::default()]))), There::Yes);
        assert_eq!(there(&Look::Away), There::Failed);
        assert_eq!(there(&Look::Loading), There::Coming);
    }
}
