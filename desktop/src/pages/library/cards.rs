use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Context, Modifiers, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::moves::Stop;
use super::sift::Line;
use super::{ACROSS, HEADING, Library, RIM, views};
use crate::actions::{self, Action, Show, Thing, about};
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::card::{Tone, cover_card};
use crate::parts::menu::Item;
use crate::parts::rows::episode::tick_box;
use crate::parts::{icon, ring_inside};
use crate::rules::library::{Progress, is_film, play_label, progress, score_text, season_of, status_label};
use crate::rules::schedule::Clock;
use crate::server::library::Shelved;
use crate::server::shows::ListStatus;
use crate::state::places::{Place, Watch};

pub fn started(show: &Shelved, episode: i64) -> bool {
    show.resume.as_ref().is_some_and(|resume| resume.episode == Some(episode) && resume.position > 0.)
}

fn line_of(told: &Progress, plays: bool) -> String {
    match &told.tail {
        Some(tail) if plays => tail.clone(),
        Some(tail) => format!("{} · {tail}", told.lead),
        None => told.lead.clone(),
    }
}

fn under_title(season: &str, status: &str) -> String {
    [season, status].into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" · ")
}

impl Library {
    pub(super) fn draw(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let clock = views::clock();
        range
            .map(|at| {
                let made = match self.roll.lines.get(at).copied() {
                    Some(Line::Head { status, count, folded }) => {
                        self.heading(status, count, folded, false, window, cx)
                    }
                    Some(Line::Covers { from, to }) => div()
                        .w(u(self.room()))
                        .flex()
                        .gap(u(ACROSS))
                        .children((from..to).filter_map(|at| self.card(at, &clock, cx)))
                        .into_any_element(),
                    Some(Line::Row(at)) => self.row(at, &clock, cx).unwrap_or_else(|| div().into_any_element()),
                    Some(Line::End) | None => div().into_any_element(),
                };
                let whole = div().pl(u(RIM)).pt(u(self.lead(at))).child(made).into_any_element();
                match self.roll.lines.get(at) {
                    Some(line) if self.moves.running() => self.moves.put(&self.key_of(line), whole),
                    _ => whole,
                }
            })
            .collect()
    }

    pub(super) fn heading(
        &self,
        status: ListStatus,
        count: usize,
        folded: bool,
        stuck: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look::of(cx).clone();
        let words = status_label(Some(status));
        let here = self.at == Some(Stop::Head(status)) && self.focus.is_focused(window) && !stuck;
        let over = look.control;
        let id = SharedString::from(format!("{}-{}", if stuck { "stuck" } else { "head" }, Place::status_name(status)));
        let press = div()
            .id(id)
            .role(Role::Button)
            .aria_label(SharedString::from(format!("{words}, {count}")))
            .aria_expanded(!folded)
            .h(u(44.))
            .ml(u(-RIM))
            .pl(u(RIM))
            .pr(u(8.))
            .flex()
            .items_center()
            .gap(u(4.))
            .rounded(u(10.))
            .cursor_pointer()
            .hover(move |head| head.bg(over))
            .when(here && window.last_input_was_keyboard(), |head| head.shadow(ring_inside(&look)))
            .on_click(cx.listener(move |page, _, _, cx| page.fold(status, cx)))
            .child(div().section_words().text_color(look.text).child(words))
            .child(icon(if folded { "chevron-down" } else { "chevron-up" }).size(u(18.)).text_color(look.muted))
            .test_support();
        div().h(u(HEADING)).w(u(self.room())).flex().items_center().child(press).into_any_element()
    }

    pub(super) fn select_item(&self, id: i64, cx: &mut Context<Self>) -> Item {
        let page = cx.weak_entity();
        Item::run("Select", move |_, cx| {
            page.update(cx, |page, cx| {
                page.picked.start(Some(id));
                page.at = Some(Stop::Show(id));
                page.rebuild(cx);
            })
            .ok();
        })
        .icon("square-check")
        .keys("Space")
    }

    pub(super) fn press(&mut self, id: i64, held: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        self.at = Some(Stop::Show(id));
        self.lane = moves_lane(self, id);
        let spot = self.spot;
        cx.defer(move |cx| spot.keep("at", &id.to_string(), cx));
        if self.picked.click(&id, held.secondary(cx), held.shift, &self.ids) {
            return self.rebuild(cx);
        }
        nav::open(Place::Show(id), window, cx);
    }

    fn card(&self, at: usize, clock: &Clock, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = *self.ids.get(at)?;
        let Some(show) = self.show(id) else {
            return Some(div().w(u(self.wide)).into_any_element());
        };
        let look = look::of(cx).clone();
        let told = progress(show, clock);
        let name = season_of(&show.title, show.format.as_deref());
        let status = if self.says_status() { status_label(show.status.or(Some(ListStatus::Other))) } else { "" };
        let status = if show.status.is_none() { "" } else { status };
        let picking = self.picked.on;
        let line = line_of(&told, !picking && told.next.is_some());
        let page = cx.weak_entity();
        let thing = Thing::Show(Show::from(show).spot("library"));
        let mut card = cover_card(("show", id as u64), name.name, self.wide)
            .season(under_title(name.season.as_deref().unwrap_or_default(), status))
            .line(line)
            .line_tone(if told.fresh { Tone::Air } else { Tone::Plain })
            .image(show.cover.clone().map(SharedString::from))
            .colour(show.color.clone().map(SharedString::from))
            .place((told.percent > 0.).then_some((told.percent / 100.) as f32))
            .done(told.done)
            .current(self.at == Some(Stop::Show(id)))
            .on_open(cx.listener(move |page, event: &ClickEvent, window, cx| {
                page.press(id, event.modifiers(), window, cx);
            }));
        if show.score > 0 {
            card = card.score(score_text(show.score), true);
        }
        if !picking {
            let (menu, mark) = (thing.clone(), thing.clone());
            let select = move |cx: &mut gpui::App| page.update(cx, |page, cx| page.select_item(id, cx)).ok();
            card = card
                .on_aside(move |event, window, cx| {
                    nav::open_as(Place::Show(id), nav::how(event, cx), window, cx);
                })
                .mark(show.status.is_some(), move |_, window, cx| actions::run(Action::Status, &mark, window, cx))
                .menu(move |window, cx| {
                    let mut items = actions::menu_for(&menu, window, cx);
                    items.extend(select(cx));
                    items
                });
            if let Some(next) = told.next {
                let words = play_label(next, started(show, next), is_film(show.format.as_deref(), show.episodes));
                card = card.play(words, move |_, window, cx| nav::play(Watch::new(id, next), window, cx));
            }
        }
        let on = self.picked.has(&id);
        let whole = div()
            .relative()
            .flex_none()
            .w(u(self.wide))
            .child(if picking { card.into_any_element() } else { about(thing, card).into_any_element() })
            .when(on, |all| {
                let line = div().absolute().top_0().left_0().w(u(self.wide)).h(u(self.wide * 1.5));
                let line = line.rounded(u(8.)).border_2().border_color(look.accent).bg(look.tint_strong);
                let inner = div().size_full().rounded(u(6.)).border_1().border_color(gpui::black().opacity(0.55));
                all.child(line.child(inner))
            })
            .when(picking, |all| all.child(div().absolute().top(u(10.)).left(u(10.)).child(tick_box(on, &look))));
        Some(whole.into_any_element())
    }
}

fn moves_lane(page: &Library, id: i64) -> usize {
    super::moves::place_of(&page.roll.lines, &page.ids, Stop::Show(id)).map_or(0, |place| place.lane)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_episode_is_said_once_on_a_card_with_a_play_button() {
        let told = |tail: Option<&str>| Progress {
            lead: "Ep 8 next".into(),
            tail: tail.map(String::from),
            ..Progress::default()
        };
        assert_eq!(line_of(&told(Some("2 new")), true), "2 new");
        assert_eq!(line_of(&told(Some("out Jan 8")), false), "Ep 8 next · out Jan 8");
        assert_eq!((line_of(&told(None), true), line_of(&told(None), false)), ("Ep 8 next".into(), "Ep 8 next".into()));
    }

    #[test]
    fn the_second_line_leaves_out_what_is_not_there() {
        assert_eq!(under_title("Season 2", "Watching"), "Season 2 · Watching");
        assert_eq!((under_title("", "Watching"), under_title("", "")), ("Watching".into(), String::new()));
    }
}
