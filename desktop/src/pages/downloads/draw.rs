use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, App, ClickEvent, Context, DragMoveEvent, Focusable, Role, SharedString, Window, canvas, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::v_virtual_list;
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::scroll::Scrollbar;

use super::board::GROUP;
use super::menus::{self, PARALLEL, paces};
use super::row::{Carried, lane_id};
use super::{Downloads, ROOM, ROOM_WIDE, acts, free, unit};
use crate::actions::{self, Thing};
use crate::frame::CloseTop;
use crate::here::on_the_pc;
use crate::look::{self, Class, Words, u};
use crate::nav;
use crate::pages::library::roll::Tuck;
use crate::parts::button::{button, icon_button};
use crate::parts::card::Tone;
use crate::parts::controls::{Choice, Notice as Told, field, notice, segments, select, skeleton};
use crate::parts::empty::{BROKEN, empty};
use crate::parts::layers::At;
use crate::parts::settle::{arrives, settle, slot};
use crate::parts::{BAR, Space, on_phone};
use crate::rules::activity::downloads_line;
use crate::rules::downloads::{Moment, Notice, NoticeKind, Sort, USE_MOBILE, View, empty_hint, pause_all_hint};
use crate::state::places::{Place, Schedule, Settings, When};
use crate::state::store::{Look, Why};

const HEAD: f32 = 56.;
const MIDDLE_HEAD: f32 = 72.;
const TALL_HEAD: f32 = 80.;
const EDGE: f32 = 72.;
const DRIFT: f32 = 24.;
const ASIDE: f32 = 16.;
const RISES: f32 = 12.;
const SHIELD: f32 = 112.;
const TOP_ROOM: f32 = 280.;
const MORE: &str = "page-more";
pub const CHANGE: &str = "Change";
pub const DOWNLOAD_ANYWAY: &str = "Download anyway";

pub fn answer(words: &str, window: &mut Window, cx: &mut App) {
    match words {
        "Free space" => free::open(window, cx),
        "Network setting" => menus::network(window, cx),
        DOWNLOAD_ANYWAY => acts::download_anyway(cx),
        USE_MOBILE => acts::use_mobile_data(cx),
        _ => {
            let settings = Settings { text: "download queue".into(), ..Settings::default() };
            nav::open(Place::Settings(settings), window, cx);
        }
    }
}

impl Downloads {
    fn has_search(&self) -> bool {
        let (items, line) = (Vec::new(), Vec::new());
        self.searching
            || View {
                items: &items,
                sections: &self.sections,
                holds: &line,
                offers: &[],
                order: None,
                search: &self.words,
                sort: self.sort,
                at_once: 1,
                tidy: Default::default(),
            }
            .has_search()
    }

    fn search(&self, wide: Option<f32>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = cx.weak_entity();
        let own = field("search-downloads", &self.query, "Search downloads").search().on_clear(move |window, cx| {
            page.update(cx, |page, cx| page.clear_words(window, cx)).ok();
        });
        match wide {
            Some(wide) => own.width(wide),
            None => own,
        }
    }

    fn head(&self, space: Space, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let roomy = matches!(space.class, Class::L | Class::XL);
        let queue = self.told.queue();
        let paused = queue.is_some_and(|queue| queue.paused);
        let line = if self.told.traffic.is_some() {
            downloads_line(&self.sections, unit(self.told.prefs.as_deref()), paused, false)
        } else {
            String::new()
        };
        let can_pause = paused || self.sections.can_pause();
        let (words, hint) = pause_all_hint(paused);
        let pause = can_pause.then(|| {
            let short = if paused { "Resume" } else { "Pause all" };
            let icon = if paused { "play" } else { "pause" };
            let made = if space.narrow() {
                icon_button("pause-all", icon, words)
            } else {
                button("pause-all", if roomy { words } else { short }).icon(icon).name(words)
            };
            made.tip(hint).on_click(cx.listener(move |page, _, _, cx| {
                acts::pause_all(!paused, cx);
                page.rebuild(cx);
            }))
        });
        let now = self.told.at_once();
        let choices: Vec<Choice> =
            paces(now).into_iter().map(|(count, words)| Choice::new(count.to_string(), words)).collect();
        let pace = (!space.narrow() && self.told.prefs.is_some() && self.told.traffic.is_some()).then(|| {
            select("pace", "At once", now.to_string(), choices)
                .on_change(|value, _, cx| acts::set_pref(PARALLEL, value.to_string(), cx))
        });
        let places = self.places.clone();
        let see = canvas(
            move |bounds, _, _| {
                places.borrow_mut().insert(MORE.into(), bounds);
            },
            |_, (), _, _| {},
        );
        let more = div().relative().flex_none().mr(u(-12.)).child(see.absolute().inset_0()).child(
            icon_button("page-more", "ellipsis", "More for downloads").opens(false).on_click(cx.listener(
                |page, _, window, cx| {
                    let own = page.places.borrow().get(MORE).copied().unwrap_or_default();
                    page.page_menu(At::UnderRight(own), window, cx);
                },
            )),
        );
        div()
            .h(u(match (space.narrow(), roomy) {
                (true, _) => TALL_HEAD,
                (_, true) => HEAD,
                _ => MIDDLE_HEAD,
            }))
            .flex_none()
            .flex()
            .items_center()
            .gap(u(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .map(|words| if roomy { words.items_baseline().gap(u(12.)) } else { words.flex_col() })
                    .child(
                        div()
                            .id("page-title")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label("Downloads")
                            .flex_none()
                            .whitespace_nowrap()
                            .title_words()
                            .text_color(look.text)
                            .child("Downloads"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .map(|words| if roomy { words.body_words() } else { words.small_words() })
                            .text_color(look.muted)
                            .child(line),
                    ),
            )
            .when(roomy && self.has_search(), |head| head.child(self.search(Some(260.), cx)))
            .children(pace)
            .children(pause)
            .child(more)
    }

    fn told_why(&self, told: Notice, cx: &mut Context<Self>) -> Told {
        let tone = if told.kind == NoticeKind::NoRoom { Tone::Bad } else { Tone::Wait };
        let buttons = told.buttons.iter().filter(|_| told.kind != NoticeKind::Paused).map(|words| {
            let (words, plain) = (*words, *words == CHANGE);
            let made = button(SharedString::from(format!("notice-{words}")), words);
            let made = if plain { made.plain() } else { made };
            made.on_click(cx.listener(move |page, _, window, cx| {
                answer(words, window, cx);
                page.rebuild(cx);
            }))
        });
        buttons.fold(notice("notice", tone, told.text.clone()), |notice, button| notice.button(button))
    }

    fn stale_words(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let away = matches!(self.watches.traffic.look(cx), Look::Old(_, Why::Away));
        self.not_refreshed(cx).then(|| {
            let words = if away {
                "Yoru can't be reached. This is how downloads were the last time."
            } else {
                "Couldn't refresh downloads. This is how they were the last time."
            };
            notice("not-refreshed", Tone::Wait, words)
                .button(button("refresh", "Try again").on_click(cx.listener(|page, _, _, cx| page.try_again(cx))))
        })
    }

    fn shelf_name(&self) -> &'static str {
        if self.told.host() { concat!("On ", here!()) } else { on_the_pc() }
    }

    pub(super) fn shelf_tools(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let page = cx.weak_entity();
        let sorts = Sort::ALL
            .into_iter()
            .fold(segments("sort", "Sort by", self.sort), |all, sort| all.part(sort, sort.label()))
            .on_change(move |sort, _, cx| {
                page.update(cx, |page, cx| page.set_sort(sort, cx)).ok();
            });
        let sorts = if narrow {
            let sort = icon_button("sort", "arrow-up-down", format!("Sort by {}", self.sort.label())).opens(false);
            sort.on_click(cx.listener(|page, event: &ClickEvent, window, cx| {
                page.sort_menu(At::Point(event.position()), window, cx);
            }))
            .into_any_element()
        } else {
            sorts.into_any_element()
        };
        let nothing = self.pickable().is_empty();
        let picking = self.picked.on;
        let title = self.shelf_name();
        let select = button("select", "Select").icon("square-check");
        div()
            .size_full()
            .pt(u(12.))
            .flex()
            .items_center()
            .gap(u(8.))
            .child(div().flex_1().min_w_0().truncate().section_words().text_color(look.text).child(title))
            .child(sorts)
            .child(
                if narrow { icon_button("select", "square-check", "Select").usual() } else { select }
                    .on(picking)
                    .off(nothing.then(|| SharedString::from("Nothing finished to select")))
                    .on_click(cx.listener(
                        move |page, _, _, cx| {
                            if picking { page.stop_picking(cx) } else { page.start_picking(&[], cx) }
                        },
                    )),
            )
    }

    fn list(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let column = &self.columns[at];
        let name = if at == 0 { "Downloading and waiting" } else { self.shelf_name() };
        let list = v_virtual_list(cx.entity(), ("list", at), column.sizes.clone(), move |page, range, window, cx| {
            page.draw(at, range, window, cx)
        })
        .track_scroll(&column.scroll)
        .size_full();
        div()
            .id(("downloads", at))
            .role(Role::List)
            .aria_label(name)
            .relative()
            .flex_none()
            .h_full()
            .w(u(self.list_width(at) + ASIDE))
            .mr(u(-ASIDE))
            .on_mouse_move(cx.listener(|page, _, _, _| page.still = Some(Instant::now())))
            .on_hover(cx.listener(|page, on: &bool, _, _| {
                if !on {
                    (page.still, page.under) = (None, None);
                }
            }))
            .on_drag_move::<Carried>(cx.listener(move |page, event: &DragMoveEvent<Carried>, window, cx| {
                page.dragged(at, event, window, cx);
            }))
            .child(list)
            .child(column.glide.wheel())
            .child(Scrollbar::vertical(&column.scroll))
            .test_support()
            .into_any_element()
    }

    fn dragged(&mut self, at: usize, event: &DragMoveEvent<Carried>, window: &mut Window, cx: &mut Context<Self>) {
        let (bounds, place) = (event.bounds, event.event.position);
        if !bounds.contains(&place) {
            return;
        }
        let one = window.rem_size() / 16.;
        let push = if place.y < bounds.top() + one * EDGE {
            DRIFT
        } else if place.y > bounds.bottom() - one * EDGE {
            -DRIFT
        } else {
            0.
        };
        if push != 0. {
            self.columns[at].glide.push(push * f32::from(one), cx.entity_id(), window, cx);
        }
        let carried = event.drag(cx).id.clone();
        let over = self.columns[at].lines.iter().find_map(|line| {
            let own = self.places.borrow().get(&line.key).copied()?;
            own.contains(&place).then(|| lane_id(line)).flatten()
        });
        if let Some(over) = over.filter(|over| self.over.as_ref() != Some(over)) {
            self.over = Some(over.clone());
            self.say(Moment::Over, &carried, &over, cx);
        }
    }

    fn picking_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let on = self.picked.on;
        let part = arrives("picking", on, window, cx);
        if on {
            self.bar = Some((self.picked_rows(), self.picked.hidden(&self.pickable())));
        } else if part == 0. {
            self.bar = None;
        }
        let (rows, hidden) = self.bar.clone()?;
        let page = cx.weak_entity();
        let (all, clear, done, ran) = (page.clone(), page.clone(), page.clone(), page);
        let bar = actions::bar(Thing::Downloads(rows), hidden)
            .on_all(move |_, cx| {
                all.update(cx, |page, cx| {
                    let shown = page.pickable();
                    page.picked.all(&shown);
                    page.rebuild(cx);
                })
                .ok();
            })
            .on_clear(move |_, cx| {
                clear
                    .update(cx, |page, cx| {
                        page.picked.clear();
                        page.rebuild(cx);
                    })
                    .ok();
            })
            .on_done(move |_, cx| {
                done.update(cx, |page, cx| page.stop_picking(cx)).ok();
            })
            .on_run(move |_, _, cx| {
                ran.update(cx, |page, cx| page.rebuild(cx)).ok();
            });
        let space = Space::of(window);
        Some(
            div()
                .absolute()
                .left(u(space.left()))
                .right(u(space.class.side()))
                .bottom(u(4. - RISES * (1. - part)))
                .opacity(part)
                .flex()
                .justify_center()
                .child(bar)
                .when(!on, |all| all.child(div().absolute().left_0().right_0().bottom_0().h(u(SHIELD)).occlude())),
        )
    }

    fn nothing(&self, cx: &App) -> impl IntoElement + use<> {
        let kept_too = acts::tidy(cx).kept_too;
        empty("download", "Nothing downloaded")
            .line(empty_hint(kept_too))
            .button(button("find-something", "Find something to watch").main().on_click(|_, window, cx| {
                nav::open(Place::Schedule(Schedule { view: When::Out, ..Schedule::default() }), window, cx);
            }))
            .button(button("open-library", "Open Library").on_click(|_, window, cx| {
                nav::open(Place::Library(Default::default()), window, cx);
            }))
    }

    fn no_match(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        empty("search", "No match in your downloads").button(
            button("show-all", "Show all").on_click(cx.listener(|page, _, window, cx| page.clear_words(window, cx))),
        )
    }

    fn list_or(&self, at: usize, words: &'static str, cx: &mut Context<Self>) -> AnyElement {
        if !self.columns[at].lines.is_empty() {
            return self.list(at, cx);
        }
        let look = look::of(cx);
        let words = if self.words.trim().is_empty() { words } else { "No match here." };
        div()
            .flex_none()
            .w(u(self.list_width(at)))
            .pt(u(28.))
            .body_words()
            .text_color(look.muted)
            .child(words)
            .into_any_element()
    }

    fn tucked(&self) -> bool {
        self.tuck.on && !self.picked.on && self.words.is_empty()
    }

    fn inside(&self, cx: &mut Context<Self>) -> AnyElement {
        let middle = |it: AnyElement| div().flex_1().min_h_0().w_full().child(it).into_any_element();
        if self.told.traffic.is_none() {
            let look = self.watches.traffic.look(cx);
            let away = matches!(look, Look::Away);
            if !self.failed && !away && !matches!(look, Look::Failed(_)) {
                let rows = skeleton("loading").rows(88., (124., 70.), 8).cards(0.);
                return middle(div().pt(u(GROUP)).w(u(self.list_width(0))).child(rows).into_any_element());
            }
            let line = if away { "Yoru isn't answering." } else { "Something went wrong while loading." };
            let again = cx.listener(|page, _, _, cx| page.try_again(cx));
            let empty = empty(BROKEN, "Couldn't load downloads")
                .line(line)
                .button(button("try-again", "Try again").main().on_click(again));
            return middle(empty.into_any_element());
        }
        let beside = self.beside();
        let width = if self.two_columns() { ROOM_WIDE } else { ROOM };
        let room = beside.then(|| {
            div()
                .id("room")
                .flex_none()
                .w(u(width))
                .h_full()
                .pt(u(20.))
                .pb(u(self.below))
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
                .child(self.room.clone())
        });
        let none = self.columns.iter().all(|column| column.lines.is_empty());
        let main = if self.nothing_here() && none {
            div().flex_1().min_w_0().child(self.nothing(cx)).into_any_element()
        } else if none {
            div().flex_1().min_w_0().child(self.no_match(cx)).into_any_element()
        } else if self.two_columns() {
            let both = [(0, "Nothing is downloading."), (1, "Nothing finished yet.")];
            let both = both.map(|(at, words)| self.list_or(at, words, cx));
            div().flex_1().min_w_0().h_full().flex().gap(u(self.gap())).children(both).into_any_element()
        } else {
            div().flex_1().min_w_0().h_full().child(self.list(0, cx)).into_any_element()
        };
        let away = self.room.read(cx).away(cx).is_some();
        let said = away || self.notice().is_some_and(|told| told.kind == NoticeKind::NoRoom);
        let slim = (!beside && !said && !self.tucked()).then(|| self.room.read(cx).slim(self.narrow(), cx)).flatten();
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(div().flex_none().child(slot("slim", slim.map(|slim| div().py(u(8.)).child(slim)))))
            .child(div().flex_1().min_h_0().flex().gap(u(self.gap())).child(main).children(room))
            .into_any_element()
    }
}

impl Render for Downloads {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle(window, cx);
        if self.columns.iter().any(|column| column.moves.running()) {
            window.request_animation_frame();
        }
        if std::mem::take(&mut self.free_up) {
            window.defer(cx, free::open);
        }
        self.here = self.on_this_device(cx);
        if self.here {
            return self.device_page(window, cx);
        }
        if self.at.is_none() && self.focus.is_focused(window) && window.last_input_was_keyboard() {
            self.at = self.first_stop();
        }
        let space = Space::of(window);
        let roomy = matches!(space.class, Class::L | Class::XL);
        let loaded = self.told.traffic.is_some();
        let away = self.room.read(cx).away(cx);
        let told = match away {
            Some(words) => Some(notice("drive-away", Tone::Bad, words)),
            None => self.notice().map(|told| self.told_why(told, cx)),
        };
        let stale = self.stale_words(cx);
        let search = (!roomy && loaded && self.has_search()).then(|| self.search(None, cx));
        let bar = self.picking_bar(window, cx);
        let spoken = LiveRegion::new("downloads-spoken", self.spoken.clone());
        let (seen, last) = self.columns[0].gone_down(f32::from(window.rem_size()) / 16.);
        let typing = !on_phone() && self.query.focus_handle(cx).is_focused(window);
        self.tuck = if space.low() && !self.two_columns() && !typing {
            let long = last >= TOP_ROOM;
            self.tuck.follow(seen, if self.tuck.on || !long { last } else { f32::MAX })
        } else {
            Tuck::open(seen)
        };
        let tucked = self.tucked();
        let top = div().when(!tucked, |top| {
            top.child(self.head(space, cx))
                .children(self.sides(cx))
                .child(slot("told", told.map(|told| div().pb(u(8.)).child(told))))
                .child(slot("stale", stale.map(|stale| div().pb(u(8.)).child(stale))))
                .child(slot("search", search.map(|search| div().pb(u(8.)).child(search))))
        });
        div()
            .id("downloads-page")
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
                        div()
                            .relative()
                            .flex_none()
                            .children((!self.two_columns()).then(|| self.columns[0].glide.wheel()))
                            .child(settle("top", tucked, top)),
                    )
                    .child(self.inside(cx)),
            )
            .children(bar)
            .child(spoken)
            .into_any_element()
    }
}
