#![allow(dead_code)]

mod about;
mod acts;
mod alike;
pub mod bits;
mod carry;
mod cast;
mod covers;
mod credits;
mod download;
mod filler;
mod follow;
mod jump;
mod lead;
mod links;
mod more;
mod note;
mod offers;
mod plan;
mod play;
mod rail;
mod related;
mod seasons;
mod sight;
mod top;
mod whole;

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, ScrollHandle, SharedString,
    Window, div, point, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::scroll::Scrollbar;

use self::about::About;
use self::alike::Alike;
use self::bits::padded;
use self::cast::Cast;
use self::credits::Credits;
use self::follow::{Follow, one};
use self::jump::{Jump, Part, Seen, Stop, TALL, There};
use self::note::Note;
use self::related::Related;
use self::seasons::Seasons;
use self::sight::{Marks, Sight};
use self::top::Top;
use self::whole::{Whole, is_in};
use super::Page;
use super::episodes::Episodes;
use crate::actions::{self, Action, Focus, opens_menu};
use crate::frame::CloseTop;
use crate::look::{self, Words, u};
use crate::nav::{self, Spot};
use crate::parts::button::button;
use crate::parts::controls::skeleton;
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::settle::slot;
use crate::parts::{BAR, Space, below, rail, typing};
use crate::server::fault::Trouble;
use crate::state::places::Place;
use crate::state::store::Look;
use crate::state::tabs::Scroll;

const UNDER: f32 = BAR + TALL + 8.;
const SETTLES: Duration = Duration::from_secs(4);
const STILL: Duration = Duration::from_millis(50);
const GIVES_UP: Duration = Duration::from_millis(400);
const LINE: f32 = 80.;
const END: f32 = 64.;
const AFTER_TOP: f32 = 16.;
const FAR: f32 = 1e7;

struct Aim {
    part: Part,
    until: Instant,
}

struct Back {
    offset: f32,
    row: Option<f32>,
    there: bool,
    until: Instant,
}

impl Back {
    fn wanted(&self, row: Option<f32>) -> f32 {
        self.row.zip(row).map_or(self.offset, |(seen, top)| (top - seen).max(0.))
    }
}

pub struct Show {
    id: i64,
    spot: Spot,
    whole: Entity<Whole>,
    top: Entity<Top>,
    note: Entity<Note>,
    seasons: Entity<Seasons>,
    list: Entity<Episodes>,
    related: Entity<Related>,
    cast: Entity<Cast>,
    credits: Entity<Credits>,
    alike: Entity<Alike>,
    about: Entity<About>,
    line: Entity<Jump>,
    sight: Entity<Sight>,
    follow: Follow,
    marks: Marks,
    scroll: ScrollHandle,
    glide: Glide,
    root: FocusHandle,
    doors: Vec<(Part, FocusHandle)>,
    seen: Seen,
    aim: Option<Aim>,
    back: Option<Back>,
    still: Instant,
}

pub fn next_season(show: i64, window: &Window, cx: &App) -> bool {
    carry::waits(show, window, cx)
}

fn id_of(place: &Place) -> i64 {
    if let Place::Show(id) = place { *id } else { 0 }
}

impl Show {
    pub fn new(place: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        filler::follow_settings(cx);
        let id = id_of(place);
        let page = cx.entity_id();
        let scroll = ScrollHandle::new();
        let glide = Glide::new(scroll.clone(), Axis::Vertical);
        let follow = Follow::new(scroll.clone(), glide.clone(), page);
        let marks = Marks::default();
        let whole = cx.new(|cx| Whole::new(id, cx));
        let list = cx.new(|cx| Episodes::new(id, spot, window, cx));
        list.update(cx, |list, cx| list.live_in(scroll.clone(), glide.clone(), page, cx));
        let own = cx.weak_entity();
        let go: jump::Go = Rc::new(move |part, window, cx| {
            own.update(cx, |show, cx| show.go(part, window, cx)).ok();
        });
        let episodes = list.clone();
        let choose: download::Choose = Rc::new(move |window, cx| {
            episodes.update(cx, |list, cx| list.choose(window, cx));
        });
        let own = cx.weak_entity();
        let carried = carry::take(id, window, cx);
        let offset = carried.map_or(spot.scroll(cx).offset, |carried| carried.page);
        let open = carried.is_some_and(|carried| carried.open);
        let about = cx.new(|cx| About::new(whole.clone(), follow.clone(), open, cx));
        let seasons = cx.new(|cx| Seasons::new(whole.clone(), about.clone(), marks.clone(), spot, cx));
        if let Some(carried) = carried {
            seasons.update(cx, |seasons, _| seasons.start_at(carried.rail));
        }
        let top = cx.new(|cx| Top::new(whole.clone(), choose, about.clone(), cx));
        let getter = top.read(cx).getter();
        let show = Self {
            id,
            spot,
            top,
            note: cx.new(|cx| Note::new(whole.clone(), getter, cx)),
            seasons,
            list,
            related: cx.new(|cx| Related::new(whole.clone(), cx)),
            cast: cx.new(|cx| Cast::new(whole.clone(), follow.clone(), cx)),
            credits: cx.new(|cx| Credits::new(whole.clone(), follow.clone(), cx)),
            alike: cx.new(|cx| Alike::new(id, cx)),
            about,
            line: cx.new(|cx| Jump::new(whole.clone(), go, cx)),
            sight: cx.new(|_| Sight::new(own, scroll.clone(), marks.clone())),
            whole,
            follow,
            marks,
            scroll,
            glide,
            root: cx.focus_handle(),
            doors: Part::SHOW.map(|part| (part, cx.focus_handle().tab_index(0).tab_stop(false))).to_vec(),
            seen: Seen::default(),
            aim: None,
            back: (offset > 0.).then(|| Back {
                offset,
                row: carried.and_then(|carried| carried.row),
                there: false,
                until: Instant::now() + SETTLES,
            }),
            still: Instant::now(),
        };
        cx.observe(&show.whole, |_, _, cx| cx.notify()).detach();
        cx.observe(&show.note, |_, _, cx| cx.notify()).detach();
        cx.observe(&show.cast, |_, _, cx| cx.notify()).detach();
        cx.observe(&show.alike, |_, _, cx| cx.notify()).detach();
        show
    }

    fn film(&self, cx: &App) -> bool {
        self.whole.read(cx).film(cx)
    }

    fn there(&self, part: Part, cx: &App) -> There {
        match part {
            Part::Seasons => self.seasons.read(cx).there(cx),
            Part::Episodes => There::Yes,
            Part::Related => self.related.read(cx).there(cx),
            Part::Cast => self.cast.read(cx).there(cx),
            Part::Credits => self.credits.read(cx).there(cx),
            Part::Alike => self.alike.read(cx).there(cx),
        }
    }

    fn parts(&self, cx: &App) -> Vec<Part> {
        let shown = |part: &Part| match self.there(*part, cx) {
            There::No => false,
            There::Coming => *part != Part::Seasons && *part != Part::Related,
            There::Yes | There::Failed => true,
        };
        Part::order(self.film(cx)).iter().copied().filter(shown).collect()
    }

    fn stop(&self, part: Part, cx: &App) -> Stop {
        let name = match part {
            Part::Seasons => "Seasons",
            Part::Episodes => "Episodes",
            Part::Related => "Related",
            Part::Cast => "Cast",
            Part::Credits => self.credits.read(cx).title(cx),
            Part::Alike => self.alike.read(cx).title(cx),
        };
        Stop { part, name: SharedString::from(name) }
    }

    fn offset(&self, window: &Window) -> f32 {
        -f32::from(self.scroll.offset().y) / one(window)
    }

    fn glide_to(&self, offset: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.glide.go(-offset.max(0.) * one(window), cx.entity_id(), window, cx);
    }

    fn go(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        self.back = None;
        self.aim = Some(Aim { part, until: Instant::now() + SETTLES });
        self.near(part, cx);
        if window.last_input_was_keyboard()
            && let Some((_, door)) = self.doors.iter().find(|(own, _)| *own == part)
        {
            door.focus(window, cx);
        }
        self.to_aim(window, cx);
        cx.notify();
    }

    fn to_aim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(aim) = &self.aim else { return };
        if Instant::now() < aim.until
            && let Some(top) = self.marks.top(aim.part)
        {
            self.glide_to(top - UNDER, window, cx);
        }
    }

    fn near(&self, part: Part, cx: &mut Context<Self>) {
        match part {
            Part::Cast => self.cast.update(cx, |cast, cx| cast.near(cx)),
            Part::Alike => self.alike.update(cx, |alike, cx| alike.near(cx)),
            _ => {}
        }
    }

    pub fn hand_moved(&mut self) {
        (self.aim, self.back) = (None, None);
    }

    fn drop_old_aim(&mut self) {
        self.aim.take_if(|aim| Instant::now() >= aim.until);
    }

    pub fn sees(&mut self, seen: Seen, offset: f32, cx: &mut Context<Self>) {
        for part in &seen.near {
            self.near(*part, cx);
        }
        if self.arrived() {
            self.spot.scrolled_to(Scroll { row: 0, offset }, cx);
        }
        self.drop_old_aim();
        let current = self.aim.as_ref().map(|aim| aim.part).or(seen.current);
        let seen = Seen { current, ..seen };
        if self.seen != seen {
            self.seen = seen;
            cx.notify();
        }
    }

    pub fn moved(&mut self, part: Part, by: f32, window: &mut Window, cx: &mut Context<Self>) {
        if self.back.is_some() {
            return self.put_back(window, cx);
        }
        self.drop_old_aim();
        if self.aim.is_some() {
            return self.to_aim(window, cx);
        }
        if self.seen.stuck && self.seen.current == Some(part) {
            let now = self.scroll.offset();
            self.scroll.set_offset(point(now.x, now.y - px(by * one(window))));
            cx.notify();
        }
    }

    fn put_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.marks.top(Part::Seasons);
        let coming = self.seasons.read(cx).there(cx) == There::Coming;
        self.still = Instant::now();
        let Some(back) = &mut self.back else { return };
        let late = Instant::now() > back.until;
        if !(late && back.there) {
            let wanted = back.wanted(row) * one(window);
            let most = f32::from(self.scroll.max_offset().y);
            let now = self.scroll.offset();
            self.scroll.set_offset(point(now.x, px(-wanted.min(most))));
            back.there |= most >= wanted && (back.row.is_none() || row.is_some() || !coming);
        }
        if late || (back.there && back.row.is_none()) {
            self.back = None;
        }
        cx.notify();
    }

    fn settled(&self, cx: &App) -> bool {
        if self.back.as_ref().is_none_or(|back| back.row.is_none()) {
            return self.arrived();
        }
        let still = self.still.elapsed();
        let there = self.arrived() && still > STILL || still > GIVES_UP;
        there && self.note.read(cx).knows(cx)
    }

    fn arrived(&self) -> bool {
        self.back.as_ref().is_none_or(|back| back.there)
    }

    fn step(&self, key: &str, window: &Window) -> Option<f32> {
        let tall = Space::of(window).height - BAR - TALL - LINE;
        match key {
            "pagedown" => Some(tall),
            "pageup" => Some(-tall),
            "down" => Some(LINE),
            "up" => Some(-LINE),
            "home" => Some(-FAR),
            "end" => Some(FAR),
            _ => None,
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        let held = press.modifiers;
        let (bare, main) = (!held.modified(), held.secondary(cx) && !held.alt && !held.shift);
        if typing(window) && !matches!(press.key.as_str(), "pagedown" | "pageup") && !(main && press.key == "f") {
            return;
        }
        if let Some(step) = self.step(&press.key, window).filter(|_| bare) {
            self.hand_moved();
            cx.stop_propagation();
            return self.glide.push(-step * one(window), cx.entity_id(), window, cx);
        }
        if self.whole.read(cx).page(cx).is_none() {
            return;
        }
        let film = self.film(cx);
        let top = self.top.clone();
        match press.key.as_str() {
            "enter" if bare && self.root.is_focused(window) => play::press(&self.whole, window, cx),
            "p" if bare => play::press(&self.whole, window, cx),
            "l" if bare => top.update(cx, |top, cx| top.list(Focus::Status, window, cx)),
            "r" if bare => top.update(cx, |top, cx| top.list(Focus::Score, window, cx)),
            "d" if held.shift && !held.control && !held.alt => top.update(cx, |top, cx| top.download(window, cx)),
            "f" if main && !film => {
                self.go(Part::Episodes, window, cx);
                self.list.update(cx, |list, cx| list.find(window, cx));
            }
            _ if opens_menu(press) => top.update(cx, |top, cx| top.more(window, cx)),
            "a" if bare => acts::run(Action::Alert, &self.whole, window, cx),
            "w" | "u" | "f" | "a" | "i" | "c" => {
                let thing = acts::thing(&self.whole, cx);
                if !thing.is_some_and(|thing| actions::key(&thing, press, window, cx)) {
                    return;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn body(&self, part: Part, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let held: AnyElement = match part {
            Part::Episodes => {
                return padded(Space::of(window)).child(self.list.clone()).into_any_element();
            }
            Part::Cast => return self.cast.clone().into_any_element(),
            Part::Credits => return self.credits.clone().into_any_element(),
            Part::Seasons => self.seasons.clone().into_any_element(),
            Part::Related => self.related.clone().into_any_element(),
            Part::Alike => self.alike.clone().into_any_element(),
        };
        self.follow.hold(("part", part as usize), held, window, cx).into_any_element()
    }

    fn part(&self, part: Part, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let door = self.doors.iter().find(|(own, _)| *own == part).map(|(_, door)| door.clone());
        let body = self.body(part, window, cx);
        let page = cx.weak_entity();
        div()
            .relative()
            .children(door.map(|door| div().absolute().top_0().left_0().size(px(1.)).track_focus(&door)))
            .child(self.marks.mark(part, self.follow.clone(), page))
            .child(body)
    }

    fn gone(&self, cx: &App) -> Option<AnyElement> {
        if self.id == 0 {
            return Some(nowhere("Unknown anime"));
        }
        let whole = self.whole.read(cx);
        if matches!(whole.look(cx), Look::Failed(fault) if fault.trouble == Trouble::Missing) {
            return Some(nowhere("That page does not exist."));
        }
        let unnamed = whole.known(cx).title.is_empty();
        self.broken(cx).filter(|_| unnamed)
    }

    fn broken(&self, cx: &App) -> Option<AnyElement> {
        let look = self.whole.read(cx).look(cx);
        let words = match &look {
            Look::Failed(fault) => fault.words.clone(),
            Look::Away => "Yoru isn't answering.".into(),
            _ => return None,
        };
        let whole = self.whole.clone();
        let again = button("page-again", "Try again")
            .main()
            .icon("refresh-cw")
            .on_click(move |_, _, cx| whole.update(cx, |whole, cx| whole.refresh(cx)));
        Some(empty("cloud-off", "That didn't load").line(words).button(again).into_any_element())
    }
}

fn nowhere(title: &'static str) -> AnyElement {
    empty("circle-question-mark", title)
        .line("The link may be old, or the show was removed.")
        .button(button("go-home", "Go home").main().on_click(|_, window, cx| {
            nav::open(Place::Home, window, cx);
        }))
        .button(button("search-anime", "Search anime").icon("search").on_click(|_, window, cx| {
            nav::open(Place::Browse(Default::default()), window, cx);
        }))
        .into_any_element()
}

impl Focusable for Show {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.top.focus_handle(cx)
    }
}

impl Page for Show {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.glide.clone()]
    }

    fn to_end(&mut self, bottom: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.hand_moved();
        self.glide.far(if bottom { f32::MIN } else { 0. }, cx.entity_id(), window, cx);
    }

    fn changed(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        if id_of(place) != self.id {
            *self = Self::new(place, self.spot, window, cx);
            cx.notify();
        }
    }

    fn shown_again(&mut self, _: &Place, _: &mut Window, cx: &mut Context<Self>) {
        self.seasons.update(cx, |seasons, cx| seasons.settled(cx));
    }

    fn ready(&self, cx: &App) -> bool {
        let whole = self.whole.read(cx);
        whole.ready(cx) && is_in(&whole.seasons(cx)) && self.settled(cx)
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.whole.update(cx, |whole, cx| whole.refresh(cx));
        self.cast.update(cx, |cast, cx| cast.refresh(cx));
        self.alike.update(cx, |alike, cx| alike.refresh(cx));
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let away = self.offset(window) > 8.;
        if away {
            self.hand_moved();
            self.glide_to(0., window, cx);
        }
        away
    }
}

impl Render for Show {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let whole = div()
            .id("show")
            .relative()
            .size_full()
            .track_focus(&self.root)
            .on_action(cx.listener(|show, _: &CloseTop, window, cx| {
                if !show.list.update(cx, |list, cx| list.escape(window, cx)) {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(|show, event, window, cx| show.key(event, window, cx)));
        if let Some(gone) = self.gone(cx) {
            let own = self.focus_handle(cx);
            let gone = div().size_full().track_focus(&own).pt(u(BAR + 24.)).pl(u(space.left())).child(gone);
            return whole.child(gone).test_support();
        }
        let known = self.whole.read(cx).known(cx);
        if !known.title.is_empty() {
            self.spot.call(&known.title, known.cover.as_deref().unwrap_or_default(), cx);
        }
        let room = plan::room(space);
        let broken = self.broken(cx).map(|broken| padded(space).child(broken));
        let ready = is_in(&self.whole.read(cx).look(cx)) && broken.is_none();
        let parts = if ready { self.parts(cx) } else { Vec::new() };
        let stops: Vec<Stop> = parts.iter().map(|part| self.stop(*part, cx)).collect();
        let current = self.seen.current.filter(|part| parts.contains(part)).or(parts.first().copied());
        self.line.update(cx, |line, cx| line.show(stops, current, cx));
        self.sight.update(cx, |sight, cx| sight.lay(parts.clone(), room.after, cx));
        let stuck = self.seen.stuck && ready;
        let said = ready && self.note.read(cx).says(cx).is_some();
        let between = u(space.class.between_blocks());
        let note = ready.then(|| slot("note", said.then(|| div().pb(between).child(self.note.clone()))));
        let mut blocks: Vec<AnyElement> = Vec::new();
        if self.whole.read(cx).is_slow(cx) {
            let words = "Still loading. The catalogue is slow to answer.";
            let line = div().id("slow").role(gpui::Role::Status).aria_label(words);
            let line = line.body_words().text_color(look::of(cx).muted).child(words);
            let rows = skeleton("rows-grey").rows(92., (136., 76.), 4);
            blocks.push(padded(space).flex().flex_col().gap(u(16.)).child(line).child(rows).into_any_element());
        }
        blocks.extend(parts.iter().map(|part| self.part(*part, window, cx).into_any_element()));
        let stage = self.follow.hold("stage", self.top.clone(), window, cx);
        let told = ready.then(|| self.about.clone());
        let top = div().relative().w_full().child(self.follow.root()).child(stage).children(broken).children(told);
        let content = top.child(
            div()
                .pt(u(AFTER_TOP))
                .pb(u(END + below(cx)))
                .children(note)
                .child(div().flex().flex_col().gap(between).children(blocks)),
        );
        let page = look::of(cx).page;
        whole
            .child(
                div()
                    .id("show-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .child(content),
            )
            .child(self.glide.wheel())
            .child(self.sight.clone())
            .when(stuck, |it| {
                let front = div().absolute().top(u(BAR)).left(u(rail())).right_0().h(u(TALL)).bg(page);
                it.child(front.child(self.line.clone()))
            })
            .child(Scrollbar::vertical(&self.scroll))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_season_keeps_the_seasons_row_where_it_was_clicked() {
        let back = |row| Back { offset: 300., row, there: false, until: Instant::now() };
        assert_eq!(back(Some(150.)).wanted(Some(520.)), 370.);
        assert_eq!(back(Some(150.)).wanted(Some(100.)), 0.);
        assert_eq!(back(Some(150.)).wanted(None), 300.);
        assert_eq!(back(None).wanted(Some(520.)), 300.);
    }
}
