use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, MouseButton, Pixels, Role, SharedString, Window, canvas, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::v_virtual_list;
use gpui_kit::component::scroll::Scrollbar;

use super::keys::{ask_to_clear, thing_of};
use super::lay::{self, Group, Line, Stop};
use super::{BESIDE, BETWEEN, History};
use crate::actions::{self, about};
use crate::frame::CloseTop;
use crate::images::picture;
use crate::look::{self, Look as Colours, Words, u};
use crate::nav;
use crate::pages::library::views::{self, HEAD, View};
use crate::parts::button::{button, icon_button};
use crate::parts::card::Tone;
use crate::parts::controls::{field, notice, skeleton};
use crate::parts::empty::{BROKEN, empty};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::settle::{settle, slot};
use crate::parts::{BAR, NARROW, Space, icon, ring_inside, tip};
use crate::rules::schedule::history_row;
use crate::server::library::Watched;
use crate::state::places::{Place, Schedule, Watch, When};
use crate::state::store::Look;

const ASIDE: f32 = 16.;
const PICTURE: (f32, f32) = (144., 81.);
const SMALL_PICTURE: (f32, f32) = (112., 63.);

type Seat = Rc<Cell<Bounds<Pixels>>>;

fn measured(seat: &Seat) -> impl IntoElement + use<> {
    let seat = seat.clone();
    canvas(move |bounds, _, _| seat.set(bounds), |_, _, _, _| {}).absolute().inset_0()
}

fn more(id: SharedString, entry: &Watched) -> AnyElement {
    let seat: Seat = Rc::default();
    let own = entry.clone();
    let name = format!("More for episode {} of {}", entry.episode, entry.title);
    let place = seat.clone();
    div()
        .relative()
        .flex_none()
        .child(measured(&seat))
        .child(icon_button(id, "ellipsis", name).on_click(move |_, window, cx| {
            cx.stop_propagation();
            actions::open_menu(&thing_of(&own), At::UnderRight(place.get()), window, cx);
        }))
        .into_any_element()
}

fn asks_menu(entry: &Watched) -> impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static {
    let own = entry.clone();
    move |event, window, cx| {
        cx.stop_propagation();
        actions::open_menu(&thing_of(&own), At::Point(event.position), window, cx);
    }
}

impl History {
    fn head(&self, beside: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let total = self.total();
        let seat: Seat = Rc::default();
        let place = seat.clone();
        let loaded = self.loaded();
        let more = loaded.then(|| {
            div().relative().flex_none().mr(u(-12.)).child(measured(&seat)).child(
                icon_button("page-more", "ellipsis", "History options").opens(false).on_click(move |_, window, cx| {
                    let clear = Item::run("Clear watch history", move |window, cx| ask_to_clear(total, window, cx))
                        .icon("trash")
                        .red()
                        .off((total == 0).then(|| SharedString::from("Nothing to clear")));
                    layers::menu("History", vec![clear], At::UnderRight(place.get()), window, cx);
                }),
            )
        });
        div()
            .h(u(HEAD))
            .flex_none()
            .flex()
            .items_center()
            .child(views::title("Library, History", window, cx))
            .child(views::switcher(View::History))
            .children(beside.then(|| self.tools(cx).flex_row_reverse().mr(u(4.))))
            .children(more)
    }

    fn tools(&self, cx: &mut Context<Self>) -> gpui::Div {
        let page = cx.weak_entity();
        let wide = (self.width() - 96.).clamp(200., 280.);
        let find = field("find-in-history", &self.query, "Find in your history").search().width(wide).on_clear(
            move |window, cx| {
                page.update(cx, |page, cx| page.clear_words(window, cx)).ok();
            },
        );
        let total = self.total();
        let count = (total > 0 && self.text.is_empty()).then(|| views::note(lay::episodes_of(total), cx).flex_none());
        div().flex_none().flex().items_center().gap(u(12.)).child(find).children(count)
    }

    fn draw(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look::of(cx).clone();
        let wide = self.width();
        let keys = range.clone().map(|at| self.roll.lines.get(at).map(Line::key).unwrap_or_default());
        range
            .map(|at| match self.roll.lines.get(at) {
                Some(Line::Day(words)) => div()
                    .h(u(lay::HEAD))
                    .pt(u(12.))
                    .id(("day", at))
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(SharedString::from(words.clone()))
                    .strong_words()
                    .text_color(look.muted)
                    .child(SharedString::from(words.clone()))
                    .into_any_element(),
                Some(Line::Show(group)) => self.show(at, group, wide, &look, cx),
                Some(Line::Episode { own, of, last }) => {
                    let here = self.at == Some(Stop::Episode(of.clone(), own.ep_key.clone()));
                    self.episode(at, own, here, *last, &look)
                }
                Some(Line::More) => {
                    let grey = skeleton("more-history").rows(96., PICTURE, 1);
                    div().w(u(wide)).child(grey).into_any_element()
                }
                Some(Line::End) | None => div().into_any_element(),
            })
            .zip(keys)
            .map(|(row, key)| self.moves.put(&key, row))
            .collect()
    }

    fn show(&self, at: usize, group: &Group, wide: f32, look: &Colours, cx: &mut Context<Self>) -> AnyElement {
        let latest = &group.latest;
        let row = history_row(latest, &views::clock());
        let slim = wide < NARROW;
        let size = if slim { SMALL_PICTURE } else { PICTURE };
        let id = latest.anime_id;
        let here = self.by_keys && self.at == Some(Stop::Show(group.key.clone()));
        let (over, key) = (look.hover_row, group.key.clone());
        let art = latest.thumb.clone().or(latest.cover.clone()).map(SharedString::from);
        let whole = latest.thumb.clone().and(latest.cover.clone()).map(SharedString::from);
        let watch = Watch::new(id, latest.episode);
        let share = (row.percent / 100.) as f32;
        let plate = div()
            .id("picture")
            .group("plate")
            .role(Role::Button)
            .aria_label(SharedString::from(row.spoken.clone()))
            .tooltip(tip(format!("Play episode {}", latest.episode)))
            .relative()
            .flex_none()
            .w(u(size.0))
            .h(u(size.1))
            .rounded(u(8.))
            .overflow_hidden()
            .bg(look.control)
            .cursor_pointer()
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                nav::play(watch.clone(), window, cx);
            })
            .child(picture(art).large(whole).at(0.5, 0.2).size_full().rounded(u(8.)))
            .child(
                div().absolute().left(u(8.)).bottom(u(10.)).child(
                    div()
                        .size(u(28.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui::black().opacity(0.6))
                        .group_hover("plate", |face| face.bg(gpui::black().opacity(0.85)))
                        .child(icon("play").size(u(14.)).text_color(gpui::white())),
                ),
            )
            .when(share > 0., |plate| {
                plate.child(
                    div().absolute().left_0().right_0().bottom_0().h(u(4.)).bg(gpui::black().opacity(0.5)).child(
                        div().h_full().w(gpui::relative(share.max(0.04))).bg(if row.done {
                            look.good_mark
                        } else {
                            look.accent
                        }),
                    ),
                )
            })
            .test_support();
        let title = SharedString::from(latest.title.clone());
        let words = div()
            .flex_1()
            .min_w_0()
            .child(
                div().flex().child(
                    div()
                        .id("title")
                        .role(Role::Link)
                        .aria_label(title.clone())
                        .min_w_0()
                        .strong_words()
                        .text_color(look.text)
                        .truncate()
                        .cursor_pointer()
                        .hover(|title| title.underline())
                        .on_click(move |event: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            nav::open_as(Place::Show(id), nav::how(event, cx), window, cx);
                        })
                        .child(title)
                        .test_support(),
                ),
            )
            .child(div().pt(u(2.)).small_words().text_color(look.body).truncate().child(group.line.clone()))
            .when(!group.next.is_empty(), |words| {
                let ink = if group.done { look.good } else { look.muted };
                words.child(div().pt(u(2.)).small_words().text_color(ink).truncate().child(group.next.clone()))
            });
        let play = group.play.clone().filter(|_| !slim).map(|(episode, words)| {
            let name = format!("{words} of {}", latest.title);
            button("play-next", words).icon("play").name(name).on_click(move |_, window, cx| {
                cx.stop_propagation();
                nav::play(Watch::new(id, episode), window, cx);
            })
        });
        let (opens, chevron) = (group.opens(), if group.open { "chevron-up" } else { "chevron-down" });
        let sign = opens.then(|| icon(chevron).size(u(18.)).text_color(look.muted));
        let spoken = format!("{}, {}", latest.title, group.line);
        let line = div()
            .id("line")
            .role(if opens { Role::Button } else { Role::Link })
            .aria_label(SharedString::from(spoken))
            .when(opens, |line| line.aria_expanded(group.open))
            .w_full()
            .h(u(96.))
            .pl(u(8.))
            .pr(u(8.))
            .flex()
            .items_center()
            .gap(u(if slim { 8. } else { 16. }))
            .map(|line| if group.open { line.rounded_t(u(12.)) } else { line.rounded(u(12.)) })
            .bg(look.float)
            .when(look.outline > 0., |line| line.border_1().border_color(look.line))
            .when(here, |line| line.aria_active_descendant().shadow(ring_inside(look)))
            .hover(move |line| line.bg(over))
            .cursor_pointer()
            .on_click(cx.listener(move |page, event: &ClickEvent, window, cx| {
                page.at = Some(Stop::Show(key.clone()));
                if opens {
                    page.turn_open(&key, cx);
                } else {
                    nav::open_as(Place::Show(id), nav::how(event, cx), window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Right, asks_menu(latest))
            .child(plate)
            .child(words)
            .children(play)
            .child(more("more".into(), latest))
            .when(!slim || opens, |line| {
                line.child(div().flex_none().w(u(if slim { 18. } else { 28. })).children(sign))
            })
            .test_support();
        div().id(("group", at)).w(u(wide)).child(about(thing_of(latest), line)).into_any_element()
    }

    fn episode(&self, at: usize, own: &Watched, here: bool, last: bool, look: &Colours) -> AnyElement {
        let wide = self.width();
        let slim = wide < NARROW;
        let row = history_row(own, &views::clock());
        let over = look.hover_row;
        let watch = Watch::new(own.anime_id, own.episode);
        let ink = if row.done { look.good } else { look.muted };
        let bar = if row.done { look.good_mark } else { look.accent };
        let share = (row.percent / 100.) as f32;
        div()
            .id(("episode", at))
            .role(Role::Button)
            .aria_label(SharedString::from(row.spoken.clone()))
            .w(u(wide))
            .h(u(lay::EPISODE))
            .pl(u(if slim { 12. } else { 24. }))
            .pr(u(8.))
            .flex()
            .items_center()
            .gap(u(if slim { 10. } else { 16. }))
            .border_t_1()
            .border_color(look.line)
            .bg(look.float)
            .when(last, |line| line.rounded_b(u(12.)))
            .when(here && self.by_keys, |line| line.aria_active_descendant().shadow(ring_inside(look)))
            .hover(move |line| line.bg(over))
            .cursor_pointer()
            .on_click(move |_, window, cx| nav::play(watch.clone(), window, cx))
            .on_mouse_down(MouseButton::Right, asks_menu(own))
            .child(icon("play").size(u(16.)).text_color(look.muted))
            .child(
                div()
                    .flex_none()
                    .w(u(if slim { 86. } else { 120. }))
                    .label_words()
                    .text_color(look.text)
                    .child(format!("Episode {}", own.episode)),
            )
            .when(!slim, |line| {
                line.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(u(4.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(look.control)
                        .child(div().h_full().w(gpui::relative(share)).bg(bar)),
                )
            })
            .child(
                div()
                    .map(|all| if slim { all.flex_1().min_w_0() } else { all.flex_none().w(u(150.)) })
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .small_words()
                    .text_color(ink)
                    .when(row.done, |all| all.child(icon("check").size(u(14.)).text_color(ink)))
                    .child(row.words),
            )
            .child(div().flex_none().w(u(64.)).small_words().text_color(look.muted).child(row.time))
            .child(more("more".into(), own))
            .test_support()
            .into_any_element()
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let seen = self.pages.first().map(|page| page.look(cx));
        if !self.loaded() {
            let away = matches!(seen, Some(Look::Away));
            if !self.failed && !away && !matches!(seen, Some(Look::Failed(_))) {
                let rows = skeleton("loading").rows(lay::SHOW - 8., PICTURE, 6).cards(0.);
                return div().pt(u(lay::HEAD)).w(u(self.width())).child(rows).into_any_element();
            }
            let gone = away || self.failed;
            let line = if gone { "Yoru isn't answering." } else { "Something went wrong while loading." };
            return empty(BROKEN, "Couldn't load your history")
                .line(line)
                .button(
                    button("try-again", "Try again").main().on_click(cx.listener(|page, _, _, cx| page.try_again(cx))),
                )
                .into_any_element();
        }
        if self.all.is_empty() && !self.more_there() {
            return empty("clock", "Nothing watched in Yoru yet")
                .line("Episodes you play show up here, with where you left off.")
                .button(button("just-aired", "See what just aired").main().on_click(|_, window, cx| {
                    let out = Schedule { view: When::Out, ..Schedule::default() };
                    nav::open(Place::Schedule(out), window, cx);
                }))
                .into_any_element();
        }
        if !self.roll.lines.iter().any(|line| matches!(line, Line::Show(_))) && !self.more_there() {
            return empty("search", "No match in your history")
                .line("Only shows you played here are in it.")
                .button(
                    button("show-all", "Show all")
                        .main()
                        .on_click(cx.listener(|page, _, window, cx| page.clear_words(window, cx))),
                )
                .into_any_element();
        }
        let list = v_virtual_list(cx.entity(), "history", self.roll.sizes.clone(), |page, range, window, cx| {
            page.draw(range, window, cx)
        })
        .track_scroll(&self.roll.scroll)
        .size_full();
        div()
            .id("history-list")
            .role(Role::List)
            .aria_label("Your history")
            .relative()
            .size_full()
            .child(list)
            .child(self.roll.glide.wheel())
            .child(Scrollbar::vertical(&self.roll.scroll))
            .test_support()
            .into_any_element()
    }
}

impl Render for History {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle(window, cx);
        self.tell_scroll(cx);
        if self.moves.running() {
            window.request_animation_frame();
        }
        views::land(&self.focus, window, cx);
        self.by_keys = self.focus.is_focused(window) && window.last_input_was_keyboard();
        if self.at.is_none() && self.by_keys {
            self.at = self.first_stop();
        }
        let space = Space::of(window);
        let beside = self.beside();
        self.time.update(cx, |time, _| (time.narrow, time.flat) = (!beside, space.flat()));
        let stale = self.not_refreshed(cx).map(|away| {
            let words = if away {
                "Yoru can't be reached. This is how your history was the last time."
            } else {
                "Couldn't refresh your history. This is how it was the last time."
            };
            notice("not-refreshed", Tone::Wait, words)
                .button(button("refresh", "Try again").on_click(cx.listener(|page, _, _, cx| page.try_again(cx))))
        });
        let first = self.pages.first().map(|page| page.look(cx));
        let waits = !self.loaded() && !self.failed && !matches!(first, Some(Look::Away | Look::Failed(_)));
        let something = !self.all.is_empty();
        let time = self.time.clone();
        let (over, aside) = if beside { (None, Some(time)) } else { (Some(time), None) };
        let aside = aside.filter(|_| something || waits);
        let across = if aside.is_some() { self.width() } else { space.content };
        let shown = self.more_there() || self.roll.lines.iter().any(|line| matches!(line, Line::Show(_)));
        let extra = match aside.is_some() {
            _ if !self.loaded() || !shown => 0.,
            true => ASIDE,
            false => space.class.side(),
        };
        let body = self.body(cx);
        let folded = self.tuck.on;
        let top = div().when(!folded, |top| {
            top.child(self.head(something && beside, window, cx))
                .when((something || waits) && !beside, |all| all.child(self.tools(cx).pb(u(8.))))
                .children(over.map(|time| {
                    let there = time.read(cx).there(cx);
                    settle("time-slot", there, div().pb(u(8.)).child(time)).by_itself()
                }))
        });
        div()
            .id("history-page")
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .on_action(cx.listener(|page, _: &CloseTop, window, cx| page.escape(window, cx)))
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .size_full()
                    .pt(u(BAR + 8.))
                    .pl(u(space.left()))
                    .pr(u(space.class.side()))
                    .flex()
                    .flex_col()
                    .child(
                        div().relative().flex_none().child(self.roll.glide.wheel()).child(settle("top", folded, top)),
                    )
                    .child(div().flex_none().child(slot("stale", stale.map(|stale| div().pb(u(8.)).child(stale)))))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .gap(u(BETWEEN - extra))
                            .child(div().flex_none().h_full().w(u(across + extra)).child(body))
                            .children(aside.map(|time| {
                                div()
                                    .id("time-column")
                                    .flex_none()
                                    .w(u(BESIDE))
                                    .h_full()
                                    .pt(u(12.))
                                    .pb(u(12. + self.below))
                                    .overflow_y_scroll()
                                    .restrict_scroll_to_axis()
                                    .child(time)
                            })),
                    ),
            )
    }
}
