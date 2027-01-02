mod acts;
mod edit;
mod faces;
mod feed;
mod kept;
mod order;
mod queue;
pub mod room;
mod slides;
mod strip;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, Context, Div, Entity, FocusHandle, Focusable, Hsla, KeyDownEvent, Role, ScrollHandle,
    Subscription, Window, div, linear_color_stop, linear_gradient, point, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::scroll::Scrollbar;

pub use self::kept::share as share_layout;

use self::edit::EditSheet;
use self::feed::{Feed, clock};
use self::queue::QueueSheet;
use self::slides::Slides;
use self::strip::{Body, Strip, Way, tall};
use super::Page;
use super::library::views::HEAD;
use crate::look::{self, Words, u};
use crate::nav::{self, Spot, Top};
use crate::pages::settings::pc;
use crate::parts::button::{Button, button, icon_button};
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::layers;
use crate::parts::moves::{Moves, Places};
use crate::parts::{BAR, Space, below, on_phone, rail};
use crate::rules::home::{Layout, Opens, Period, Row};
use crate::rules::search::Query;
use crate::state::places::{Browse, Local, Place, Schedule, Settings, Tab, Watch, When};
use crate::state::tabs::Scroll;
use crate::state::{saved, store, undo};

const TOP: f32 = BAR + 8.;
const FIRST_ROW: f32 = TOP + HEAD + 8.;
const BARE: f32 = 260.;
const NEAR: f32 = 8.;
const MARGIN: f32 = 16.;
const AROUND_CARD: f32 = 4.;
const MOVED: &str = "home-rows";

pub struct Home {
    spot: Spot,
    feed: Entity<Feed>,
    slides: Entity<Slides>,
    strips: [Entity<Strip>; 8],
    order: Vec<Row>,
    moves: Moves,
    scroll: ScrollHandle,
    glide: Glide,
    focus: FocusHandle,
    restore: Option<f32>,
    told: f32,
    top: Option<Top>,
    landed: String,
    _watching: Vec<Subscription>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lain {
    row: Row,
    top: f32,
    tall: f32,
}

fn lay(rows: impl IntoIterator<Item = (Row, f32)>, start: f32, gap: f32) -> (Vec<Lain>, f32) {
    let mut top = start;
    let mut lain = Vec::new();
    for (row, tall) in rows.into_iter().filter(|(_, tall)| *tall > 0.) {
        lain.push(Lain { row, top, tall });
        top += tall + gap;
    }
    (lain, top)
}

fn key_of(row: Row) -> String {
    format!("{row:?}")
}

fn places(plan: &[Lain]) -> Places {
    plan.iter().map(|it| (key_of(it.row), it.top)).collect()
}

fn drawn(plan: &[Lain], gap: f32, moves: &Moves) -> Vec<(Lain, f32)> {
    let placed: Vec<(f32, f32)> = plan.iter().map(|it| moves.at(&key_of(it.row))).collect();
    let one = |(at, it): (usize, &Lain)| {
        let (far, shown) = placed[at];
        let top = it.top + far;
        let next = plan.get(at + 1).filter(|_| far == 0.);
        let free = next.map_or(it.tall, |next| next.top + placed[at + 1].0 - gap - top);
        (Lain { row: it.row, top, tall: it.tall.min(free.max(0.)) }, shown)
    };
    plan.iter().enumerate().map(one).collect()
}

fn kept_in_place(before: &[Lain], after: &[Lain], seen: f32) -> f32 {
    let anchor = before.iter().find(|it| it.top + it.tall > seen + BAR);
    let moved = anchor.filter(|_| seen > 0.).and_then(|old| {
        let new = after.iter().find(|it| it.row == old.row)?;
        Some(new.top - old.top)
    });
    moved.unwrap_or(0.)
}

fn brought(lain: Lain, seen: f32, height: f32) -> Option<f32> {
    let (above, below) = (lain.top - BAR - MARGIN, lain.top + lain.tall + MARGIN - height);
    if below <= 0. {
        return (seen != 0.).then_some(0.);
    }
    if seen > above {
        Some(above.max(0.))
    } else if seen < below {
        Some(below.min(above))
    } else {
        None
    }
}

fn place_of(opens: Opens) -> Place {
    match opens {
        Opens::OutNow => Place::Schedule(Schedule { view: When::Out, ..Schedule::default() }),
        Opens::ComingUp => Place::Schedule(Schedule { view: When::Coming, ..Schedule::default() }),
        Opens::Browse(query) => browse(*query),
    }
}

fn browse(query: Query) -> Place {
    Place::Browse(Browse { wanted: query.wanted, studio: query.studio_name, page: query.page })
}

#[derive(Clone, Copy)]
enum Held {
    Nowhere,
    Stop(usize),
    Before(usize),
}

impl Held {
    fn next(self, down: bool) -> Option<usize> {
        match (self, down) {
            (Self::Nowhere, _) => Some(0),
            (Self::Stop(at), true) => Some(at + 1),
            (Self::Before(at), true) => Some(at),
            (Self::Stop(at) | Self::Before(at), false) => at.checked_sub(1),
        }
    }
}

fn neighbour(shown: &[Row], row: Row, by: isize) -> Option<Row> {
    let at = shown.iter().position(|known| *known == row)?;
    shown.get(at.checked_add_signed(by)?).copied()
}

fn beside_rail(space: Space, page: Hsla) -> [Div; 2] {
    let fade = linear_gradient(90., linear_color_stop(page, 0.), linear_color_stop(page.opacity(0.), 1.));
    let strip = || div().absolute().top_0().bottom_0();
    [
        strip().left_0().w(u(rail())).bg(page).block_mouse_except_scroll(),
        strip().left(u(rail())).w(u(space.left() - rail() - AROUND_CARD)).bg(fade),
    ]
}

impl Home {
    pub fn new(_: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let feed = cx.new(Feed::new);
        let slides = cx.new(|cx| Slides::new(spot, window, cx));
        let home = cx.weak_entity();
        let strips = Row::ALL.map(|row| cx.new(|cx| Strip::new(row, home.clone(), cx)));
        let focus = cx.focus_handle();
        let scroll = ScrollHandle::new();
        let mut watching = vec![
            cx.observe_in(&feed, window, |home, _, window, cx| home.settle(window, cx)),
            cx.on_focus(&focus, window, |home, window, cx| home.land(window, cx)),
        ];
        let stage = slides.read(cx).whole().clone();
        watching.push(cx.on_focus_in(&stage, window, |home, window, cx| {
            if window.last_input_was_keyboard() {
                home.glide_to(0., window, cx);
            }
        }));
        for strip in &strips {
            let (row, whole) = (strip.read(cx).row, strip.read(cx).whole().clone());
            watching.push(cx.on_focus_in(&whole, window, move |home, window, cx| home.bring(row, window, cx)));
        }
        let restore = Some(spot.scroll(cx).offset).filter(|offset| *offset > 0.);
        let mut home = Self {
            spot,
            feed,
            slides,
            strips,
            order: Vec::new(),
            moves: Moves::default(),
            glide: Glide::new(scroll.clone(), Axis::Vertical),
            scroll,
            focus,
            restore,
            told: 0.,
            top: None,
            landed: String::new(),
            _watching: watching,
        };
        home.settle(window, cx);
        home
    }

    fn strip(&self, row: Row) -> &Entity<Strip> {
        let at = Row::ALL.iter().position(|known| *known == row).unwrap_or(0);
        &self.strips[at]
    }

    fn seen(&self, window: &Window) -> f32 {
        -f32::from(self.scroll.offset().y) * 16. / f32::from(window.rem_size())
    }

    fn see(&self, place: f32, window: &Window) {
        let place = px(-place.max(0.) * f32::from(window.rem_size()) / 16.);
        self.scroll.set_offset(point(px(0.), place));
    }

    fn glide_to(&self, place: f32, window: &mut Window, cx: &mut Context<Self>) {
        let place = -place.max(0.) * f32::from(window.rem_size()) / 16.;
        self.glide.go(place, cx.entity_id(), window, cx);
    }

    fn plan(&self, space: Space, cx: &App) -> (Vec<Lain>, f32) {
        let start = if self.slides.read(cx).there() { room::of(space).after } else { FIRST_ROW };
        let rows = self.order.iter().map(|row| (*row, tall(*row, self.strip(*row).read(cx).view(), space)));
        lay(rows, start, space.class.between_blocks())
    }

    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let space = Space::of(window);
        let (before, _) = self.plan(space, cx);
        let (slides, waiting, rows, next) = self.feed.read_with(cx, |feed, _| {
            let page = feed.page();
            (page.slides.clone(), page.waiting, page.rows.clone(), page.next_today.clone())
        });
        self.order = rows.iter().map(|(row, _)| *row).collect();
        self.slides.update(cx, |own, cx| own.fill(slides, waiting, cx));
        for (row, view) in rows {
            self.strip(row).clone().update(cx, |strip, cx| strip.fill(view, cx));
        }
        if let Some((day, at)) = next.filter(|(day, _)| *day != self.landed) {
            self.landed = day;
            self.strip(Row::Airing).clone().update(cx, |strip, cx| strip.land_on(at, cx));
        }
        let (after, _) = self.plan(space, cx);
        let seen = self.seen(window);
        let shift = kept_in_place(&before, &after, seen);
        if shift != 0. {
            self.see(seen + shift, window);
        }
        if cx.reduce_motion() || window.last_input_was_keyboard() {
            self.moves.stop();
        } else {
            self.moves.start(&places(&before), &places(&after), self.seen(window) - seen);
        }
        if self.focus.is_focused(window) {
            self.land(window, cx);
        }
        cx.notify();
    }

    fn land(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if layers::any(window, cx) {
            return;
        }
        let space = Space::of(window);
        let (plan, _) = self.plan(space, cx);
        let bottom = self.seen(window) + space.height;
        let near = plan.iter().any(|it| it.row == Row::UpNext && it.top < bottom);
        let strip = self.strip(Row::UpNext).read(cx);
        if near && strip.takes_focus() {
            strip.focus_handle(cx).focus(window, cx);
        }
    }

    pub fn bring(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        if !window.last_input_was_keyboard() {
            return;
        }
        let space = Space::of(window);
        let (plan, _) = self.plan(space, cx);
        let Some(lain) = plan.into_iter().find(|it| it.row == row) else { return };
        if let Some(place) = brought(lain, self.seen(window), space.height - below(cx)) {
            self.glide_to(place, window, cx);
        }
    }

    fn step(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut stops: Vec<(Option<Row>, FocusHandle)> = Vec::new();
        let mut here = Held::Nowhere;
        let slides = self.slides.read(cx);
        if slides.there() {
            if slides.whole().contains_focused(window, cx) {
                here = Held::Stop(0);
            }
            stops.push((None, slides.main().clone()));
        }
        for row in &self.order {
            let strip = self.strip(*row).read(cx);
            let (holds, takes) = (strip.whole().contains_focused(window, cx), strip.takes_focus());
            if holds {
                here = if takes { Held::Stop(stops.len()) } else { Held::Before(stops.len()) };
            }
            if takes {
                stops.push((Some(*row), strip.focus_handle(cx)));
            }
        }
        let Some((row, stop)) = here.next(down).and_then(|to| stops.get(to)) else { return false };
        stop.focus(window, cx);
        match *row {
            Some(row) => self.bring(row, window, cx),
            None => self.glide_to(0., window, cx),
        }
        true
    }

    fn play_first(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((show, episode)) = self.feed.read(cx).page().first else { return false };
        nav::play(Watch::new(show, episode), window, cx);
        true
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if press.modifiers.modified() {
            return;
        }
        let space = Space::of(window);
        let (page, seen) = ((space.height - BAR) * 0.85, self.seen(window));
        let place = match press.key.as_str() {
            "pagedown" => Some(seen + page),
            "pageup" => Some(seen - page),
            "home" => Some(0.),
            "end" => Some(self.plan(space, cx).1),
            _ => None,
        };
        let done = match press.key.as_str() {
            "down" => self.step(true, window, cx),
            "up" => self.step(false, window, cx),
            "p" => self.play_first(window, cx),
            _ => place.is_some(),
        };
        if let Some(place) = place {
            self.glide_to(place, window, cx);
        }
        if done {
            cx.stop_propagation();
        }
    }

    fn layout(&self, cx: &App) -> Layout {
        self.feed.read(cx).layout(cx)
    }

    pub fn opens(&self, row: Row, cx: &App) -> bool {
        row.opens(self.feed.read(cx).period(), &clock()).is_some()
    }

    pub fn open_row(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(opens) = row.opens(self.feed.read(cx).period(), &clock()) {
            nav::open(place_of(opens), window, cx);
        }
    }

    pub fn open_alerts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        nav::open(Place::Settings(Settings::on(Tab::Notifications)), window, cx);
    }

    pub fn start(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        let place = match way {
            Way::Account => Place::Settings(Settings::on(Tab::Accounts)),
            Way::Folder => Place::Local(Local::default()),
            Way::Popular => browse(Query::sorted("popular")),
        };
        nav::open(place, window, cx);
    }

    pub fn turn(&mut self, period: Period, cx: &mut Context<Self>) {
        self.feed.update(cx, |feed, cx| feed.turn(period, cx));
    }

    pub fn again(&mut self, row: Row, cx: &mut Context<Self>) {
        self.feed.update(cx, |feed, cx| feed.again(row, cx));
    }

    pub fn fold(&mut self, row: Row, on: bool, cx: &mut Context<Self>) {
        kept::change(|layout| layout.fold(row, on), cx);
    }

    pub fn hide(&mut self, row: Row, cx: &mut Context<Self>) {
        if kept::change(|layout| layout.show(row, false), cx) {
            let back = move |cx: &mut App| {
                kept::change(|layout| layout.show(row, true), cx);
            };
            undo::offer(format!("{} is off on every device", row.title()), MOVED, back, cx);
        }
    }

    pub fn shift(&mut self, row: Row, by: isize, cx: &mut Context<Self>) {
        let drawn = |row: &&Row| self.strip(**row).read(cx).view().body != Body::Nothing;
        let shown: Vec<Row> = self.order.iter().filter(drawn).copied().collect();
        if let Some(other) = neighbour(&shown, row, by) {
            self.drop_on(row, other, cx);
        }
    }

    pub fn drop_on(&mut self, moved: Row, on: Row, cx: &mut Context<Self>) {
        let order = self.layout(cx).order;
        let place = |row: Row| order.iter().position(|known| *known == row);
        let (Some(from), Some(to)) = (place(moved), place(on)) else { return };
        if kept::change(|layout| _ = layout.move_to(moved, to), cx) {
            let back = move |cx: &mut App| {
                kept::change(|layout| _ = layout.move_to(moved, from), cx);
            };
            let way = if to < from { "up" } else { "down" };
            undo::offer(format!("{} moved {way}", moved.title()), MOVED, back, cx);
        }
    }

    pub fn edit_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = cx.new(EditSheet::new);
        layers::sheet("Edit Home", sheet, window, cx);
    }

    pub fn edit_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = cx.new(QueueSheet::new);
        layers::sheet("Up next", sheet, window, cx);
    }

    fn tell_frame(&mut self, staged: bool, seen: f32, cx: &mut Context<Self>) {
        let (spot, top) = (self.spot, Top { stage: staged, scrolled: seen > NEAR });
        if self.top.replace(top) != Some(top) {
            cx.defer(move |cx| spot.top(top, cx));
        }
        if (self.told - seen).abs() > 0.5 {
            self.told = seen;
            cx.defer(move |cx| spot.scrolled_to(Scroll { row: 0, offset: seen }, cx));
        }
    }

    fn put_back(&mut self, end: f32, space: Space, window: &Window, cx: &App) {
        let Some(place) = self.restore else { return };
        let waits = self.strips.iter().any(|strip| strip.read(cx).view().body == Body::Grey);
        if place + space.height <= end + below(cx) || !waits {
            self.see(place, window);
            self.restore = None;
        }
    }

    fn edit_button(&self, cx: &mut Context<Self>) -> Button {
        let (sign, name) = ("sliders-horizontal", "Edit Home");
        let edit = if on_phone() {
            icon_button("edit-home-button", sign, name).backed()
        } else {
            button("edit-home-button", name).icon(sign)
        };
        edit.on_click(cx.listener(|home, _, window, cx| home.edit_home(window, cx)))
    }

    fn top_line(&self, staged: bool, bare: bool, space: Space, cx: &mut Context<Self>) -> Div {
        let ink = look::of(cx).text;
        let title = (!staged).then(|| {
            div()
                .id("page-title")
                .role(Role::Heading)
                .aria_level(1)
                .aria_label("Home")
                .title_words()
                .text_color(ink)
                .child("Home")
        });
        let edit = (!bare).then(|| self.edit_button(cx).backed());
        div()
            .absolute()
            .top(u(TOP))
            .right(u(space.class.side()))
            .h(u(HEAD))
            .flex()
            .items_center()
            .when(!staged, |line| line.left(u(space.left())).justify_between())
            .children(title)
            .children(edit)
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.feed.read(cx).page().away {
            let again = button("try", "Try again").main().on_click(|_, _, cx| {
                crate::start::wake_phone(cx);
                store::try_again(cx);
            });
            let words = pc::away().unwrap_or_else(|| "Your rows come back as soon as it does.".into());
            let some = saved::own(cx).is_some_and(|saved| saved.read(cx).count() > 0);
            let kept = some.then(|| {
                button("saved", "Saved episodes").on_click(|_, window, cx| {
                    crate::actions::open_device_list(window, cx);
                })
            });
            let told = empty("cloud-off", "Yoru isn't answering.").line(words).button(again);
            let told = kept.into_iter().fold(told, |told, saved| told.button(saved));
            let ways = pc::allow().into_iter().chain(pc::anew()).chain(pc::alone());
            return ways.fold(told, |told, way| told.button(way)).into_any_element();
        }
        let words = if self.order.is_empty() { "Every row is off." } else { "Nothing to show right now." };
        empty("house", words).button(self.edit_button(cx).main()).into_any_element()
    }
}

impl Focusable for Home {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for Home {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.glide.clone()]
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.feed.update(cx, |feed, cx| feed.refresh(cx));
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let away = self.seen(window) > NEAR;
        if away {
            self.glide_to(0., window, cx);
        }
        away
    }
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let staged = self.slides.read(cx).there();
        let (plan, end) = self.plan(space, cx);
        self.put_back(end, space, window, cx);
        let seen = self.seen(window);
        self.tell_frame(staged, seen, cx);
        let gone = seen > room::of(space).after;
        self.slides.update(cx, |slides, _| slides.scrolled_away(gone));
        let (from, until) = (seen - space.height, seen + 2. * space.height);
        let moving = self.moves.running();
        if moving {
            window.request_animation_frame();
        }
        let rows: Vec<_> = drawn(&plan, space.class.between_blocks(), &self.moves)
            .iter()
            .filter(|(it, _)| {
                let near = it.top < until && it.top + it.tall > from;
                near || self.strip(it.row).read(cx).whole().contains_focused(window, cx)
            })
            .map(|(it, shown)| {
                let strip = self.strip(it.row).clone();
                let place = div().absolute().left_0().top(u(it.top)).w_full().h(u(it.tall)).child(strip);
                place.when(moving, |all| all.opacity(*shown).overflow_hidden())
            })
            .collect();
        let bare = plan.is_empty() && !staged;
        let nothing = bare.then(|| div().absolute().left(u(space.left())).top(u(end)).child(self.nothing(cx)));
        let top = self.top_line(staged, bare, space, cx);
        let whole = if bare { end + BARE } else { end } + below(cx);
        let stage = staged.then(|| div().absolute().left_0().top_0().w_full().child(self.slides.clone()));
        div()
            .id("home")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|home, event, window, cx| home.key(event, window, cx)))
            .relative()
            .size_full()
            .child(
                div()
                    .id("home-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(u(whole))
                            .children(stage)
                            .child(top)
                            .children(rows)
                            .children(nothing),
                    ),
            )
            .children(beside_rail(space, look::of(cx).page))
            .child(self.glide.wheel())
            .child(Scrollbar::vertical(&self.scroll))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_without_anything_take_no_room() {
        let (plan, end) = lay([(Row::UpNext, 200.), (Row::ForYou, 0.), (Row::Season, 300.)], 368., 28.);
        let told: Vec<_> = plan.iter().map(|it| (it.row, it.top)).collect();
        assert_eq!(told, [(Row::UpNext, 368.), (Row::Season, 596.)]);
        assert_eq!(end, 924.);
    }

    #[test]
    fn a_row_that_comes_above_moves_nothing_in_view() {
        let rows = |for_you: f32| lay([(Row::UpNext, 200.), (Row::ForYou, for_you), (Row::Season, 300.)], 100., 28.).0;
        assert_eq!(kept_in_place(&rows(0.), &rows(250.), 400.), 278.);
        assert_eq!(kept_in_place(&rows(0.), &rows(250.), 0.), 0.);
        assert_eq!(kept_in_place(&rows(250.), &rows(0.), 700.), -278.);
    }

    #[test]
    fn a_row_that_opens_shows_no_more_than_the_next_one_leaves_free() {
        let plan = |up_next: f32| lay([(Row::UpNext, up_next), (Row::Season, 300.)], 100., 28.).0;
        let still = drawn(&plan(200.), 28., &Moves::default());
        assert!(still.iter().map(|(it, _)| *it).eq(plan(200.)));
        let mut moves = Moves::default();
        moves.start(&places(&plan(44.)), &places(&plan(200.)), 0.);
        let first = drawn(&plan(200.), 28., &moves);
        assert!(first[0].0.tall < 200. && first[1].0.top < 328.);
    }

    #[test]
    fn a_focused_row_comes_wholly_into_view() {
        let row = |top: f32| Lain { row: Row::Season, top, tall: 300. };
        assert_eq!(brought(row(368.), 0., 860.), None);
        assert_eq!(brought(row(368.), 200., 860.), Some(0.));
        assert_eq!(brought(row(900.), 0., 860.), Some(356.));
        assert_eq!(brought(row(900.), 400., 860.), None);
        assert_eq!(brought(row(900.), 1000., 860.), Some(836.));
    }

    #[test]
    fn a_row_moves_past_the_next_one_that_is_shown() {
        let shown = [Row::UpNext, Row::Airing, Row::Season];
        assert_eq!(neighbour(&shown, Row::Airing, 1), Some(Row::Season));
        assert_eq!(neighbour(&shown, Row::Airing, -1), Some(Row::UpNext));
        assert_eq!(neighbour(&shown, Row::UpNext, -1), None);
        assert_eq!(neighbour(&shown, Row::Season, 1), None);
    }

    #[test]
    fn a_row_without_cards_lies_between_its_neighbours() {
        assert_eq!((Held::Nowhere.next(true), Held::Nowhere.next(false)), (Some(0), Some(0)));
        assert_eq!((Held::Stop(1).next(true), Held::Stop(1).next(false)), (Some(2), Some(0)));
        assert_eq!((Held::Before(2).next(true), Held::Before(2).next(false)), (Some(2), Some(1)));
        assert_eq!(Held::Before(0).next(false), None);
    }

    #[test]
    fn headings_open_the_right_pages() {
        let now = clock();
        let place = |row: Row, period| row.opens(period, &now).map(place_of);
        assert_eq!(place(Row::UpNext, Period::Today), None);
        assert!(matches!(place(Row::Released, Period::Today), Some(Place::Schedule(it)) if it.view == When::Out));
        assert!(matches!(place(Row::Airing, Period::Today), Some(Place::Schedule(it)) if it.view == When::Coming));
        let sort = |period| match place(Row::TopTen, period) {
            Some(Place::Browse(it)) => it.wanted.sort,
            _ => String::new(),
        };
        assert_eq!((sort(Period::Week), sort(Period::AllTime)), ("trending".into(), "popular".into()));
    }
}
