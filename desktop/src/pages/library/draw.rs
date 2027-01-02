use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, Bounds, Context, Pixels, Role, SharedString, Window, canvas, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::v_virtual_list;
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::scroll::Scrollbar;

use super::sift::{self, Line};
use super::table::HEADER;
use super::views::{self, HEAD, View};
use super::{ACROSS, DIM, HEADING, Library, RIM, line};
use crate::actions::{self, Thing};
use crate::frame::CloseTop;
use crate::frame::glow::glow;
use crate::look::{self, u};
use crate::nav;
use crate::parts::button::{button, icon_button};
use crate::parts::card::Tone;
use crate::parts::controls::{notice, skeleton};
use crate::parts::empty::{BROKEN, empty};
use crate::parts::layers::At;
use crate::parts::settle::{arrives, settle, slot};
use crate::parts::{BAR, Space};
use crate::rules::library::{Step, Tracker, clear_filters, empty as nothing_words, search_whole_list};
use crate::server::browse::Wanted;
use crate::server::library::Shelf;
use crate::server::settings::Tracker as Service;
use crate::server::shows::ListStatus;
use crate::state::places::{Browse, Place, Settings, Tab};
use crate::state::store::Look;

const RISES: f32 = 12.;
const SHIELD: f32 = 112.;

impl Library {
    fn head(&self, bare: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let space = Space::of(window);
        let finds = (!bare && line::roomy(space)).then(|| self.finds(space, cx));
        let finds = finds.map(|finds| div().flex().flex_none().items_center().gap(u(8.)).mr(u(4.)).children(finds));
        let place = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let measured = place.clone();
        let more = div()
            .relative()
            .flex_none()
            .mr(u(-12.))
            .child(canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().size_full())
            .child(icon_button("page-more", "ellipsis", "More for the library").opens(false).on_click(
                cx.listener(move |page, _, window, cx| page.page_menu(At::UnderRight(place.get()), window, cx)),
            ));
        div()
            .h(u(HEAD))
            .flex_none()
            .flex()
            .items_center()
            .child(views::title("Library", window, cx))
            .child(views::switcher(View::Mine))
            .children(finds)
            .child(more)
    }

    fn stale_words(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let again = |cx: &mut Context<Self>| {
            button("refresh", "Try again").on_click(cx.listener(|page, _, _, cx| page.try_again(cx)))
        };
        if let Some(away) = self.not_refreshed(cx) {
            let words = if away {
                "Yoru can't be reached. This is how your list was the last time."
            } else {
                "Couldn't refresh your list. This is how it was the last time."
            };
            return Some(notice("not-refreshed", Tone::Wait, words).button(again(cx)).into_any_element());
        }
        let missing = |look: Look<_>| matches!(look, Look::Failed(_) | Look::Away);
        if self.told.list.is_some() && self.extras.as_ref().is_some_and(|extras| missing(extras.look(cx))) {
            let words = "Some columns and filters couldn't be loaded, so they look empty.";
            return Some(notice("not-all", Tone::Wait, words).button(again(cx)).into_any_element());
        }
        let lost = matches!(self.order.look(cx), Look::Failed(_) | Look::Away);
        (lost && self.told.list.is_some() && sift::server_sifts(&self.place.shelf)).then(|| {
            notice("not-filtered", Tone::Wait, "Couldn't ask for these filters, so the list may show too much.")
                .button(again(cx))
                .into_any_element()
        })
    }

    fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let shelf = self.place.shelf.clone();
        let to = match step {
            Step::SearchWholeList => search_whole_list(&shelf),
            Step::ClearFilters => clear_filters(&shelf),
            Step::AllOfStatus(_) => Shelf { favourites: false, ..shelf },
            Step::GoToWatching => Shelf { status: Some(ListStatus::Current), ..shelf },
            Step::WholeList => Shelf { status: None, ..shelf },
            Step::SearchAniList => {
                let wanted = Wanted { text: shelf.text, ..Wanted::default() };
                nav::open(Place::Browse(Browse { wanted, ..Browse::default() }), window, cx);
                return;
            }
            Step::Browse => {
                nav::open(Place::Browse(Browse::default()), window, cx);
                return;
            }
            Step::ConnectTracker => {
                nav::open(Place::Settings(Settings::on(Tab::Accounts)), window, cx);
                return;
            }
        };
        self.turn(to, window, cx);
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let accounts = self.accounts.data(cx);
        let syncs = self.prefs.data(cx).is_none_or(|prefs| prefs.word("sync.auto") != "false");
        let on = |service: Option<Service>| {
            accounts
                .iter()
                .flat_map(|all| all.iter())
                .find(move |own| own.connected && service.is_none_or(|service| own.provider == service))
        };
        let tracker = match (accounts.as_ref(), on(Some(Service::AniList)), on(None)) {
            (None, ..) => Tracker::Unknown,
            (_, Some(_), _) => Tracker::AniList,
            (_, _, Some(own)) => Tracker::Other { name: &own.name, syncs },
            _ => Tracker::Missing,
        };
        let told = nothing_words(&self.place.shelf, Some(&self.counts), tracker);
        let text = self.place.shelf.text.clone();
        let hint = told.hint.replace("pick Planning", "pick Plan to watch");
        let mut first = told.steps.len() == 1 || told.steps.first() == Some(&Step::ConnectTracker);
        let mut shown = empty(if text.is_empty() { "library" } else { "search" }, told.title);
        if !hint.is_empty() {
            shown = shown.line(hint);
        }
        let clears = told.steps.contains(&Step::ClearFilters);
        for step in told.steps {
            let words = match step {
                Step::SearchAniList => format!("Search all anime for “{text}”"),
                _ => step.label(),
            };
            let made = button(SharedString::from(format!("{step:?}").to_lowercase()), words);
            let made = if std::mem::take(&mut first) { made.main() } else { made };
            shown = shown.button(made.on_click(cx.listener(move |page, _, window, cx| page.step(step, window, cx))));
        }
        if !clears && self.any_set() {
            shown = shown.button(self.clear_all(cx));
        }
        shown.into_any_element()
    }

    fn waits(&self, space: Space, cx: &mut Context<Self>) -> AnyElement {
        let seen = self.list.look(cx);
        let away = matches!(seen, Look::Away);
        if self.failed || away || matches!(seen, Look::Failed(_)) {
            let gone = away || self.failed;
            let line = if gone { "Yoru isn't answering." } else { "Something went wrong while loading." };
            return empty(BROKEN, "Couldn't load your list")
                .line(line)
                .button(
                    button("try-again", "Try again").main().on_click(cx.listener(|page, _, _, cx| page.try_again(cx))),
                )
                .into_any_element();
        }
        let waiting = skeleton("loading");
        let waiting = if self.grid {
            let lanes = space.covers(&self.size, ACROSS);
            waiting.covers(space.column(lanes, ACROSS), lanes * 4)
        } else {
            waiting.rows(56., (32., 48.), 20)
        };
        if !self.sectioned() {
            let above = if self.grid { RIM } else { RIM + HEADER };
            return div().pt(u(above)).child(waiting).into_any_element();
        }
        let head = skeleton("loading-head").block(96., 16.);
        div().child(div().h(u(HEADING)).flex().items_center().child(head)).child(waiting).into_any_element()
    }

    fn stuck(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let seen = self.roll.scrolled();
        if !self.sectioned() || seen <= 0. || self.tuck.on && Space::of(window).flat() {
            return None;
        }
        let at = self.roll.at(seen)?;
        let head = sift::head_over(&self.roll.lines, at)?;
        let Line::Head { status, count, folded } = *self.roll.lines.get(head)? else { return None };
        let next = sift::next_head(&self.roll.lines, at).map(|next| self.roll.top(next) - seen - HEADING);
        let push = next.unwrap_or(0.).min(0.);
        let (page, light) = (look::of(cx).page, glow(look::of(cx), 1.));
        Some(
            div()
                .absolute()
                .top(u(push))
                .left_0()
                .w(u(self.room() + RIM))
                .pl(u(RIM))
                .bg(page)
                .block_mouse_except_scroll()
                .child(light)
                .child(div().relative().child(self.heading(status, count, folded, true, window, cx)))
                .into_any_element(),
        )
    }

    fn body(&self, space: Space, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.told.list.is_none() || self.unsure() {
            return div().flex_1().min_h_0().child(self.waits(space, cx)).into_any_element();
        }
        if self.roll.lines.is_empty() && !self.still_waits() {
            return div().flex_1().min_h_0().child(self.nothing(cx)).into_any_element();
        }
        let list = v_virtual_list(cx.entity(), "shows", self.roll.sizes.clone(), |page, range, window, cx| {
            page.draw(range, window, cx)
        })
        .track_scroll(&self.roll.scroll)
        .size_full();
        let header = (!self.grid).then(|| self.header(cx));
        let fresh = arrives("fresh", !self.still_waits(), window, cx);
        let lit = (DIM + (1. - DIM) * fresh) * self.came();
        let whole = div()
            .id("library-list")
            .role(if self.grid { Role::List } else { Role::Table })
            .aria_label("Your list")
            .relative()
            .flex_1()
            .min_h_0()
            .ml(u(-RIM))
            .mr(u(-space.class.side()))
            .overflow_hidden()
            .child(list)
            .when(lit < 1., |all| all.opacity(lit))
            .children(self.stuck(window, cx))
            .children(self.pull_box(cx))
            .child(self.roll.glide.wheel())
            .child(Scrollbar::vertical(&self.roll.scroll))
            .test_support();
        div().flex_1().min_h_0().flex().flex_col().children(header).child(whole).into_any_element()
    }

    fn bar(&mut self, space: Space, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on = self.picked.on;
        let part = arrives("picking", on, window, cx);
        if on {
            self.bar = Some((self.picked_shows(), self.picked.hidden(&self.ids)));
        } else if part == 0. {
            self.bar = None;
        }
        let (shows, hidden) = self.bar.clone()?;
        let page = cx.weak_entity();
        let run = |act: fn(&mut Self, &mut Context<Self>)| {
            let page = page.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                page.update(cx, |page, cx| act(page, cx)).ok();
            }
        };
        let ran = page.clone();
        let bar = actions::bar(Thing::Shows(shows), hidden)
            .on_all(run(|page, cx| {
                page.picked.all(&page.ids);
                page.rebuild(cx);
            }))
            .on_clear(run(|page, cx| {
                page.picked.clear();
                page.rebuild(cx);
            }))
            .on_done(run(Self::stop_picking))
            .on_run(move |_, _, cx| {
                ran.update(cx, |page, cx| page.rebuild(cx)).ok();
            });
        let made = div()
            .absolute()
            .left(u(space.left()))
            .right(u(space.class.side()))
            .bottom(u(4. - RISES * (1. - part)))
            .opacity(part)
            .flex()
            .justify_center()
            .child(bar)
            .when(!on, |all| all.child(div().absolute().left_0().right_0().bottom_0().h(u(SHIELD)).occlude()));
        Some(made.into_any_element())
    }
}

impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle(window, cx);
        if self.moving() {
            window.request_animation_frame();
        }
        self.end_sizing(cx);
        self.drift(window, cx);
        self.tell_scroll(window, cx);
        views::land(&self.focus, window, cx);
        self.by_keys = self.focus.is_focused(window) && window.last_input_was_keyboard();
        if self.at.is_none() && self.by_keys {
            self.at = self.first_stop();
        }
        let space = Space::of(window);
        let stale = self.stale_words(cx);
        let bar = self.bar(space, window, cx);
        let bare = self.told.list.is_some() && sift::bare(&self.counts, &self.place.shelf);
        let lines = (!bare).then(|| self.lines(space, cx));
        let body = self.body(space, window, cx);
        let folded = self.tuck.on && space.flat();
        let head = (!folded).then(|| self.head(bare, window, cx));
        let own = cx.entity();
        div()
            .id("library-page")
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .on_action(cx.listener(|page, _: &CloseTop, window, cx| page.escape(window, cx)))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|page, event, window, cx| page.pressed(event, window, cx)),
            )
            .child(canvas(|_, _, _| {}, move |_, _, window, _| Self::listen(&own, window)).absolute().size_0())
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
                            .child(self.roll.glide.wheel())
                            .child(settle("head", folded, div().children(head)))
                            .children(lines),
                    )
                    .child(div().flex_none().child(slot("stale", stale.map(|stale| div().pb(u(8.)).child(stale)))))
                    .child(body),
            )
            .children(bar)
            .child(LiveRegion::new("library-spoken", self.spoken.clone()))
    }
}
