use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, Axis, Bounds, Context, ElementId, Entity, FocusHandle, Focusable, Pixels, Role,
    ScrollHandle, SharedString, Subscription, Task, Window, canvas, div, point, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::Scrollbar;

use super::bits::{gone, input, small, stack, told, typed, write};
use super::draw::{self, How};
use super::facts::{Entry, Ground, Shown};
use super::follow::Follow;
use super::side::{HINT, Side, Told};
use super::table::{GROUPS, Group};
use super::{act, live, own};
use crate::look::{self, Class, Words, u};
use crate::nav::{self, Spot, Top};
use crate::pages::Page;
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::{setting_group, setting_row, skeleton};
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::settle::{Beneath as _, Settle, settle, slot, under};
use crate::parts::{BAR, Space, below, motion, on_phone};
use crate::rules::options::{Kind, newer};
use crate::server::live::Reach;
use crate::state::places::{self, Place, Tab};
use crate::state::store::{self, Look};
use crate::state::tabs::Scroll;

const CHANGED: &str = "changed";
const SEEN: &str = "settings.new_seen";
const REST: Duration = Duration::from_millis(300);
const MARKED: Duration = Duration::from_millis(2500);
const LIST: f32 = 240.;
const LIST_M: f32 = 200.;
const ABOVE: f32 = 120.;
const INSIDE: f32 = 16.;
const APART: f32 = 32.;
const MOST: f32 = 820.;
const ONLY_HERE: &str = concat!("Only on ", here!(), ".");
const AWAY: &str = "Yoru isn't answering. Settings can be changed as soon as it is back.";

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    List,
    Tab(Tab),
    Changed,
    Found(String),
}

fn changed_ones() -> places::Settings {
    places::Settings { row: CHANGED.into(), ..places::Settings::default() }
}

fn view_of(place: &places::Settings, whole: bool) -> View {
    let text = place.text.trim();
    if !text.is_empty() {
        return View::Found(text.into());
    }
    if place.tab.is_none() && place.row == CHANGED {
        return View::Changed;
    }
    let holds = |group: &&Group| group.rows.iter().any(|named| named.id == place.row);
    let tab = GROUPS.iter().find(holds).map(|group| group.tab).or(place.tab);
    match tab {
        Some(tab) => View::Tab(tab),
        None if whole => View::List,
        None => View::Tab(Tab::Playback),
    }
}

fn wanted(view: &View, limited: bool) -> Vec<Tab> {
    match view {
        View::Tab(Tab::New) | View::Changed | View::Found(_) => Tab::ALL.to_vec(),
        View::List => vec![Tab::Computer],
        View::Tab(tab) if limited && *tab != Tab::Downloads => vec![*tab, Tab::Computer, Tab::Downloads],
        View::Tab(tab) => vec![*tab, Tab::Computer],
    }
}

fn by_tab(shown: &[Shown], keep: impl Fn(&Entry) -> bool, whole: bool) -> Vec<(Tab, Vec<Part>)> {
    let mut all: Vec<(Tab, Vec<Part>)> = Vec::new();
    for group in shown {
        let rows: Vec<Entry> = group.rows.iter().filter(|row| keep(row)).cloned().collect();
        let only_there = group.only_there.clone().filter(|_| whole);
        if rows.is_empty() && only_there.is_none() {
            continue;
        }
        let part = Part { group: group.group, about: group.about.clone(), only_there, rows };
        match all.last_mut().filter(|(tab, _)| *tab == group.group.tab) {
            Some((_, parts)) => parts.push(part),
            None => all.push((group.group.tab, vec![part])),
        }
    }
    all
}

struct Part {
    group: &'static Group,
    about: SharedString,
    only_there: Option<SharedString>,
    rows: Vec<Entry>,
}

fn all_on_this_pc(rows: &[&Entry]) -> bool {
    rows.len() > 1 && rows.iter().all(|row| row.this_pc)
}

fn spare(content: f32, list: f32, gap: f32) -> f32 {
    ((content - list - gap - MOST) / 2.).max(0.)
}

pub struct Settings {
    spot: Spot,
    place: places::Settings,
    view: View,
    whole: bool,
    lost: bool,
    before: Option<places::Settings>,
    ground: Entity<Ground>,
    side: Rc<Side>,
    search: Entity<InputState>,
    waiting: Option<Task<()>>,
    pieces: HashMap<&'static str, AnyView>,
    unfolded: HashSet<&'static str>,
    scroll: ScrollHandle,
    beside: ScrollHandle,
    listed: Option<View>,
    glide: Glide,
    follow: Follow,
    restore: Option<f32>,
    kept: f32,
    top: Option<Top>,
    marked: Option<String>,
    landing: bool,
    unmark: Option<Task<()>>,
    focus: FocusHandle,
    _ears: [Subscription; 3],
    _keyed: Subscription,
}

impl Settings {
    pub fn new(place: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        live::follow(cx);
        let place = match place {
            Place::Settings(place) => place.clone(),
            _ => places::Settings::default(),
        };
        let whole = Space::of(window).class == Class::S;
        let view = view_of(&place, whole);
        let ground = Ground::new(&wanted(&view, false), cx);
        let search = input(HINT, place.text.clone(), window, cx);
        let ears = [
            cx.observe(&ground, |page: &mut Self, _, cx| {
                page.want(cx);
                cx.notify();
            }),
            cx.subscribe_in(&search, window, |page: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => page.rest(window, cx),
                InputEvent::PressEnter { .. } => page.seek(window, cx),
                _ => {}
            }),
            cx.observe_window_activation(window, |page, window, cx| {
                if window.is_window_active() {
                    page.look_again(cx);
                }
            }),
        ];
        let keyed = cx.observe_keystrokes(|page, event, window, cx| {
            if event.keystroke.key == "tab" {
                page.follow_focus(window, cx);
            }
        });
        let scroll = ScrollHandle::new();
        let glide = Glide::new(scroll.clone(), Axis::Vertical);
        let follow = Follow::new(scroll.clone(), glide.clone());
        ground.update(cx, |ground, _| ground.follow = Some(follow.clone()));
        let marked = GROUPS.iter().flat_map(|group| group.rows).any(|row| row.id == place.row);
        Self {
            spot,
            view,
            whole,
            lost: false,
            before: None,
            ground,
            side: Rc::new(Side::new(cx)),
            search,
            waiting: None,
            pieces: HashMap::new(),
            unfolded: HashSet::new(),
            beside: ScrollHandle::new(),
            listed: None,
            glide,
            follow,
            scroll,
            restore: Some(spot.scroll(cx).offset).filter(|offset| *offset > 0.),
            kept: 0.,
            top: None,
            landing: marked,
            marked: marked.then(|| place.row.clone()),
            unmark: None,
            place,
            focus: cx.focus_handle(),
            _ears: ears,
            _keyed: keyed,
        }
    }

    pub fn side(&self) -> Rc<Side> {
        self.side.clone()
    }

    fn want(&mut self, cx: &mut Context<Self>) {
        let prefs = self.ground.read(cx).prefs.data(cx);
        let limited = prefs.is_some_and(|prefs| !prefs.word("downloads.adapter").is_empty());
        let tabs = wanted(&self.view, limited);
        self.ground.update(cx, |ground, cx| ground.want(&tabs, cx));
    }

    fn look_again(&mut self, cx: &mut Context<Self>) {
        let ground = self.ground.read(cx);
        let (accounts, profile, firewall, peers, startup) = (
            ground.accounts.as_ref().map(|watch| watch.slot().clone()),
            ground.profile.is_some(),
            ground.firewall.is_some(),
            ground.peers.is_some(),
            ground.startup.is_some(),
        );
        if accounts.is_none() && !profile && !firewall && !peers && !startup {
            return;
        }
        self.ground.update(cx, |ground, cx| {
            if let Some(accounts) = &ground.accounts {
                accounts.again(cx);
            }
            if let Some(profile) = &ground.profile {
                profile.again(cx);
            }
            if let Some(firewall) = &ground.firewall {
                firewall.again(cx);
            }
            if let Some(peers) = &ground.peers {
                peers.again(cx);
            }
            if let Some(startup) = &ground.startup {
                startup.again(cx);
            }
        });
    }

    fn show(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view == view {
            return;
        }
        let typing = matches!((&self.view, &view), (View::Found(_), View::Found(_)));
        match self.view {
            View::Tab(tab) => self.before = Some(places::Settings::on(tab)),
            View::Changed => self.before = Some(changed_ones()),
            _ => {}
        }
        self.view = view;
        if !typing {
            self.pieces.retain(|id, _| *id == "auto-download-preview");
            self.follow.forget();
            own::forget_words(cx);
        }
        self.scroll.set_offset(point(px(0.), px(0.)));
        (self.restore, self.kept) = (None, 0.);
        self.want(cx);
        cx.notify();
    }

    fn go(&mut self, place: places::Settings, window: &mut Window, cx: &mut Context<Self>) {
        let push = self.whole && self.view == View::List;
        let place = Place::Settings(place);
        window.defer(cx, move |window, cx| {
            if push {
                nav::open(place, window, cx);
            } else {
                nav::change(place, window, cx);
            }
        });
    }

    pub fn choose(&mut self, tab: Option<Tab>, window: &mut Window, cx: &mut Context<Self>) {
        self.waiting = None;
        let place = match tab {
            Some(tab) => places::Settings::on(tab),
            None => changed_ones(),
        };
        self.go(place, window, cx);
    }

    fn rest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rest = cx.background_executor().timer(REST);
        self.waiting = Some(cx.spawn_in(window, async move |page, cx| {
            rest.await;
            let _ = page.update_in(cx, |page, window, cx| page.seek(window, cx));
        }));
    }

    fn seek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.waiting = None;
        let text = typed(&self.search, cx);
        if text == self.place.text.trim() {
            return;
        }
        let place = match (text.is_empty(), self.whole, self.before.clone()) {
            (false, ..) => places::Settings { text, ..places::Settings::default() },
            (_, false, Some(before)) => before,
            _ => places::Settings::default(),
        };
        let place = Place::Settings(place);
        window.defer(cx, move |window, cx| nav::change(place, window, cx));
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        write(&self.search, "", window, cx);
        self.seek(window, cx);
        cx.notify();
    }

    fn new_from(&self, cx: &App) -> Option<String> {
        self.ground.read(cx).news_from(cx)
    }

    fn told(&self, cx: &App) -> Told {
        let ground = self.ground.read(cx);
        let groups = ground.groups(cx);
        let rows = || groups.iter().flat_map(|shown| &shown.rows);
        let from = self.new_from(cx);
        let unseen = self.unseen(cx);
        let from = from.filter(|_| unseen || self.view == View::Tab(Tab::New));
        let news = from.map_or(0, |from| rows().filter(|row| newer(row.since, &from)).count());
        Told {
            view: self.view.clone(),
            changed: rows().filter(|row| row.changed).count(),
            news,
            unseen: news > 0 && unseen,
            whole: self.whole,
            tight: false,
        }
    }

    fn unseen(&self, cx: &App) -> bool {
        let ground = self.ground.read(cx);
        let (since, prefs) = (ground.since.data(cx), ground.prefs.data(cx));
        since.zip(prefs).is_some_and(|(since, prefs)| prefs.word(SEEN) != since.current)
    }

    fn piece(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        if let Some(piece) = self.pieces.get(entry.id) {
            return Some(piece.clone());
        }
        let piece = draw::piece(entry, &self.ground, window, cx)?;
        self.pieces.insert(entry.id, piece.clone());
        Some(piece)
    }

    fn mark(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx);
        let (landing, view) = (self.landing, cx.weak_entity());
        div()
            .absolute()
            .inset_0()
            .rounded(u(12.))
            .border_2()
            .border_color(look.accent)
            .child(
                canvas(
                    move |bounds, window, _| {
                        if landing {
                            let view = view.clone();
                            window.on_next_frame(move |window, cx| {
                                let _ = view.update(cx, |page, cx| page.land(bounds, window, cx));
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .size_full(),
            )
            .into_any_element()
    }

    fn land(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.landing) {
            return;
        }
        let one = f32::from(window.rem_size()) / 16.;
        let place = f32::from(self.scroll.offset().y) - f32::from(bounds.top()) + ABOVE * one;
        self.glide.go(place, cx.entity_id(), window, cx);
        let rest = cx.background_executor().timer(MARKED);
        self.unmark = Some(cx.spawn(async move |page, cx| {
            rest.await;
            let _ = page.update(cx, |page, cx| {
                page.marked = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn fold(&self, part: &Part, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let title = part.group.title;
        let page = cx.weak_entity();
        let row = setting_row(SharedString::from(format!("fold-{title}")), title).help(part.about.clone()).folds(
            open,
            move |_, cx| {
                let _ = page.update(cx, |page, cx| {
                    if !page.unfolded.remove(title) {
                        page.unfolded.insert(title);
                    }
                    cx.notify();
                });
            },
        );
        setting_group("").rows([row]).into_any_element()
    }

    fn group(&mut self, part: Part, back: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let folds = part.group.folds && matches!(self.view, View::Tab(tab) if tab == part.group.tab);
        if folds {
            if part.rows.iter().any(|row| self.landing && self.marked.as_deref() == Some(row.id)) {
                self.unfolded.insert(part.group.title);
            }
            if !self.unfolded.contains(part.group.title) {
                return settle(part.group.title, false, self.fold(&part, false, cx)).into_any_element();
            }
        }
        let come = match folds {
            true => motion::here(ElementId::from(part.group.title), true, motion::QUICK, window, cx),
            false => 1.,
        };
        let from = self.new_from(cx);
        let (panels, plain): (Vec<_>, Vec<_>) =
            part.rows.iter().partition(|row| row.title == part.group.title && matches!(row.kind, Kind::Panel));
        let here = !folds && matches!(self.view, View::Tab(_)) && all_on_this_pc(&plain);
        let abouts = std::iter::once(&part.about).chain(panels.iter().map(|entry| &entry.about));
        let abouts = abouts.filter(|words| !words.is_empty()).map(|words| words.to_string());
        let abouts = abouts.chain(here.then(|| ONLY_HERE.to_string())).collect::<Vec<_>>();
        let panels: Vec<_> = panels
            .into_iter()
            .map(|entry| {
                let piece = self.piece(entry, window, cx);
                let marked = self.marked.as_deref() == Some(entry.id);
                let mark = marked.then(|| self.mark(cx));
                draw::panel(entry, &self.ground, piece, cx).children(mark).test_support()
            })
            .collect();
        let rows: Vec<_> = plain
            .into_iter()
            .map(|entry| {
                let piece = self.piece(entry, window, cx);
                let new = from.as_ref().is_some_and(|from| newer(entry.since, from)) && self.unseen(cx);
                let row = draw::row(entry, &self.ground, piece, How { back, new }, cx);
                let row = if here { row.this_pc(false) } else { row };
                if self.marked.as_deref() == Some(entry.id) { row.beneath(self.mark(cx)) } else { row }
            })
            .collect();
        let key = SharedString::from(format!("group-{}", part.group.rows.first().map_or("", |row| row.id)));
        let there = part.only_there.clone().map(|words| small(words, cx));
        let head = if folds {
            self.fold(&part, true, cx)
        } else {
            stack()
                .gap(u(2.))
                .child(div().strong_words().text_color(look::of(cx).text).child(part.group.title))
                .when(!abouts.is_empty(), |all| all.child(small(abouts.join(" "), cx)))
                .into_any_element()
        };
        let whole = stack().id(key).role(Role::Group).aria_label(part.group.title).child(head).child(
            stack()
                .opacity(come)
                .children(panels)
                .when(!rows.is_empty(), |all| all.child(setting_group("").rows(rows)))
                .children(there),
        );
        if folds { settle(part.group.title, true, whole).into_any_element() } else { whole.into_any_element() }
    }

    fn groups(&mut self, parts: Vec<Part>, back: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        parts.into_iter().map(|part| self.group(part, back, window, cx)).collect()
    }

    fn tabs(
        &mut self,
        all: Vec<(Tab, Vec<Part>)>,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut made = Vec::with_capacity(all.len());
        for (tab, parts) in all {
            let title = tab.title();
            let open = button(SharedString::from(format!("open-{}", tab.word())), title)
                .plain()
                .after("chevron-right")
                .name(format!("Open {title}"))
                .on_click(cx.listener(move |page, _, window, cx| {
                    page.choose(Some(tab), window, cx);
                    if !page.whole {
                        page.side().focus(&View::Tab(tab), window, cx);
                    }
                }));
            let open = div().flex().ml(u(-16.)).child(open);
            if back {
                let rows = self.changed_rows(parts, window, cx);
                made.push(stack().gap(u(4.)).child(open).child(rows).into_any_element());
                continue;
            }
            let groups = self.groups(parts, false, window, cx);
            made.push(stack().gap(u(INSIDE)).child(open).children(groups).into_any_element());
        }
        made
    }

    fn changed_rows(&mut self, parts: Vec<Part>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = parts.iter().flat_map(|part| &part.rows).map(|entry| {
            let piece = self.piece(entry, window, cx);
            draw::row(entry, &self.ground, piece, How { back: true, new: false }, cx).under(false)
        });
        let rows: Vec<_> = rows.collect();
        setting_group("").rows(rows).into_any_element()
    }

    fn news_head(&self, from: &str, cx: &mut Context<Self>) -> AnyElement {
        let unseen = self.unseen(cx);
        let seen = cx.listener(|page: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let since = page.ground.read(cx).since.data(cx);
            if let Some(since) = since {
                act::save_pref(SEEN, SEEN, &since.current, cx);
            }
        });
        let words = "New options in the updates since the version you had. Set them here or in their own tabs.";
        stack()
            .child(div().strong_words().text_color(look::of(cx).text).child(format!("Since {from}")))
            .child(small(words, cx))
            .child(
                div().flex().child(
                    button("seen", if unseen { "Seen them" } else { "Seen" })
                        .off((!unseen).then(|| "You have seen them".into()))
                        .on_click(seen),
                ),
            )
            .beneath(under("answer", 8., own::fault(SEEN, cx).map(|why| told("seen-failed", Tone::Bad, why, cx))))
            .into_any_element()
    }

    fn problem(&self, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let ground = self.ground.read(cx);
        let look = ground.prefs.look(cx);
        if look.data().is_some() {
            return None;
        }
        let again = |cx: &mut Context<Self>| {
            button("again", "Try again").main().on_click(cx.listener(|page, _, _, cx| {
                page.ground.update(cx, |ground, cx| ground.again(cx));
            }))
        };
        Some(match look {
            Look::Failed(fault) => {
                let made = empty("cloud-off", "That didn't load").line(fault.words.clone());
                vec![made.button(again(cx)).into_any_element()]
            }
            Look::Away => {
                let made = empty("cloud-off", "Yoru isn't answering").button(again(cx));
                let made = super::pc::away().into_iter().fold(made, |made, words| made.line(words));
                let ways = super::pc::allow().into_iter().chain(super::pc::anew()).chain(super::pc::alone());
                vec![ways.fold(made, |made, way| made.button(way)).into_any_element()]
            }
            _ => {
                let tall = [3., 4., 2.].into_iter().map(|rows| rows * 56.).enumerate();
                tall.map(|(at, tall)| skeleton(("settings-loading", at)).block(None, tall).into_any_element()).collect()
            }
        })
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if let Some(problem) = self.problem(cx) {
            return problem;
        }
        let lost = gone(cx).is_some();
        if std::mem::replace(&mut self.lost, lost) && !lost {
            cx.defer(own::reached);
        }
        self.shown(window, cx)
    }

    fn away(&self, cx: &App) -> Settle {
        let here = self.ground.read(cx).prefs.look(cx).data().is_some();
        let away = self.lost && self.view != View::List && here;
        let words = match store::here(cx).read(cx).reach() {
            Reach::Shut(fault) => fault.words.clone(),
            _ => AWAY.into(),
        };
        slot("away-slot", away.then(|| div().pb(u(APART)).child(told("away", Tone::Wait, words, cx))))
    }

    fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let groups = self.ground.read(cx).groups(cx);
        match self.view.clone() {
            View::List => Vec::new(),
            View::Tab(Tab::New) => {
                let Some(from) = self.new_from(cx) else {
                    return vec![empty("sparkles", "Nothing is new here since your update.").into_any_element()];
                };
                let all = by_tab(&groups, |row| newer(row.since, &from), false);
                let mut made = vec![self.news_head(&from, cx)];
                made.extend(self.tabs(all, false, window, cx));
                made
            }
            View::Tab(tab) => {
                let all = by_tab(&groups, |row| row.tab == tab, true);
                let parts = all.into_iter().find(|(one, _)| *one == tab).map(|(_, parts)| parts).unwrap_or_default();
                self.groups(parts, false, window, cx)
            }
            View::Changed => {
                let all = by_tab(&groups, |row| row.changed, false);
                if all.is_empty() {
                    let made = empty("check", "Nothing is changed.").line("Every setting is as Yoru came.");
                    return vec![made.into_any_element()];
                }
                self.tabs(all, true, window, cx)
            }
            View::Found(text) => {
                let found = self.ground.read(cx).find(&text, cx);
                let all = by_tab(&found, |_| true, true);
                if all.is_empty() {
                    let clear = cx.listener(|page: &mut Self, _: &gpui::ClickEvent, window, cx| {
                        page.clear(window, cx);
                        page.search.update(cx, |search, cx| search.focus(window, cx));
                    });
                    let made = empty("search", format!("No setting matches “{text}”."));
                    let made = made.button(button("clear-search", "Clear search").on_click(clear));
                    return vec![made.into_any_element()];
                }
                self.tabs(all, false, window, cx)
            }
        }
    }

    fn title(&self) -> SharedString {
        match &self.view {
            View::List => "Settings".into(),
            View::Tab(tab) => tab.title().into(),
            View::Changed => "Changed by you".into(),
            View::Found(text) => format!("Settings for “{text}”").into(),
        }
    }

    fn follow_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (follow, focus, view) = (self.follow.clone(), self.focus.clone(), cx.entity_id());
        window.on_next_frame(move |window, cx| follow.show(&focus, view, window, cx));
    }

    fn follow_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self.ground.read(cx).prefs.data(cx).is_some();
        if ready && let Some(offset) = self.restore.take() {
            self.scroll.set_offset(point(px(0.), px(-offset * f32::from(window.rem_size()) / 16.)));
        }
        let seen = -f32::from(self.scroll.offset().y) * 16. / f32::from(window.rem_size());
        let (spot, top) = (self.spot, Top { stage: false, scrolled: seen > 8. });
        if self.restore.is_none() && self.kept != seen {
            self.kept = seen;
            cx.defer(move |cx| spot.scrolled_to(Scroll { row: 0, offset: seen }, cx));
        }
        if self.top != Some(top) {
            self.top = Some(top);
            cx.defer(move |cx| spot.top(top, cx));
        }
    }

    fn resized(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let whole = Space::of(window).class == Class::S;
        if whole != self.whole {
            self.whole = whole;
            let view = view_of(&self.place, whole);
            cx.defer_in(window, move |page, _, cx| page.show(view, cx));
        }
    }
}

impl Focusable for Settings {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for Settings {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.glide.clone()]
    }

    fn changed(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        let Place::Settings(place) = place else { return };
        if self.place == *place {
            return;
        }
        self.place = place.clone();
        if typed(&self.search, cx) != place.text.trim() {
            write(&self.search, place.text.clone(), window, cx);
        }
        let marked = GROUPS.iter().flat_map(|group| group.rows).any(|row| row.id == place.row);
        self.marked = marked.then(|| place.row.clone());
        self.landing = marked;
        self.show(view_of(place, self.whole), cx);
        cx.notify();
    }

    fn shown_again(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        self.changed(place, window, cx);
        self.look_again(cx);
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.ground.update(cx, |ground, cx| ground.again(cx));
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let moved = self.scroll.offset().y < px(0.);
        if moved {
            self.glide.go(0., cx.entity_id(), window, cx);
        }
        moved
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.resized(window, cx);
        self.follow_scroll(window, cx);
        let look = look::of(cx).clone();
        let space = Space::of(window);
        let mut told = self.told(cx);
        told.tight = !on_phone() && !self.whole && space.height - BAR - below(cx) < told.tall() + 40.;
        let list = if space.class == Class::M { LIST_M } else { LIST };
        let gap = if space.class == Class::M { 24. } else { 48. };
        let beside = !self.whole;
        let spare = if beside { spare(space.content, list, gap) } else { 0. };
        if beside && self.listed.as_ref() != Some(&self.view) {
            self.listed = Some(self.view.clone());
            let one = window.rem_size() / 16.;
            let room = space.height - BAR - below(cx) - 22.;
            let to = told.moved(-self.beside.offset().y / one, room);
            self.beside.set_offset(point(px(0.), -one * to));
        }
        let (left, side) = (space.left() + spare, space.class.side() + spare);
        let listed = self.view == View::List;
        let searches = self.whole && matches!(self.view, View::Found(_));
        let title = self.title();
        let part = match &self.view {
            View::Found(_) => SharedString::from("found"),
            _ => title.clone(),
        };
        let come = motion::here(ElementId::from(part), true, motion::QUICK, window, cx);
        let list_back = (self.whole && !listed).then(|| {
            let back = button("all-settings", "All settings").plain().icon("chevron-left").on_click(cx.listener(
                |page, _, window, cx| {
                    page.waiting = None;
                    write(&page.search, "", window, cx);
                    let place = Place::Settings(places::Settings::default());
                    window.defer(cx, move |window, cx| {
                        let came = nav::tabs(window, cx, |tabs| {
                            let came = tabs.open().behind().next().is_some_and(|(_, entry)| entry.place == place);
                            came && tabs.step(-1)
                        });
                        if came != Some(true) {
                            nav::change(place, window, cx);
                        }
                    });
                },
            ));
            div().flex().ml(u(-16.)).pt(u(8.)).child(back)
        });
        let head = div().h(u(56.)).mt(u(8.)).w_full().flex().items_center().child(
            div()
                .id("settings-title")
                .role(Role::Heading)
                .aria_label(title.clone())
                .min_w_0()
                .truncate()
                .title_words()
                .text_color(look.text)
                .child(title)
                .test_support(),
        );
        let body = self.body(window, cx);
        let side_list = self.side.clone();
        let inside = if listed {
            stack().gap(u(0.)).child(side_list.draw(&self.search, &told, cx))
        } else {
            let field = searches.then(|| {
                let page = cx.entity();
                crate::parts::controls::field("settings-search", &self.search, HINT)
                    .icon("search")
                    .clears()
                    .on_clear(move |window, cx| page.update(cx, |page, cx| page.clear(window, cx)))
            });
            let field = field.map(|field| div().pb(u(APART)).child(field));
            stack().gap(u(0.)).children(field).child(self.away(cx)).child(stack().gap(u(APART)).children(body))
        };
        let from = if beside { left + list + gap } else { left };
        let column = div()
            .max_w(u(MOST))
            .w_full()
            .min_w_0()
            .pt(u(BAR))
            .pb(u(64. + below(cx)))
            .flex()
            .flex_col()
            .opacity(come)
            .children(list_back)
            .child(head)
            .child(div().w_full().pt(u(8.)).child(inside));
        let lists = beside.then(|| {
            div()
                .id("settings-list")
                .absolute()
                .left(u(left))
                .top(u(BAR))
                .bottom_0()
                .w(u(list))
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(&self.beside)
                .pt(u(14.))
                .pb(u(24. + below(cx)))
                .child(side_list.draw(&self.search, &told, cx))
        });
        div()
            .id("settings")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .children(lists)
            .child(
                div()
                    .absolute()
                    .left(u(from - 8.))
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .child(
                        div()
                            .id("settings-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&self.scroll)
                            .pl(u(8.))
                            .pr(u(side))
                            .child(div().w_full().flex().justify_center().child(column)),
                    )
                    .child(self.glide.wheel())
                    .child(Scrollbar::vertical(&self.scroll)),
            )
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(tab: Option<Tab>, row: &str, text: &str) -> places::Settings {
        places::Settings { tab, row: row.into(), text: text.into() }
    }

    #[test]
    fn a_place_opens_the_right_part() {
        assert_eq!(view_of(&at(None, "", ""), false), View::Tab(Tab::Playback));
        assert_eq!(view_of(&at(None, "", ""), true), View::List);
        assert_eq!(view_of(&at(Some(Tab::Sound), "", ""), true), View::Tab(Tab::Sound));
        assert_eq!(view_of(&at(None, "changed", ""), true), View::Changed);
        assert_eq!(view_of(&at(None, "cache.budget_bytes", ""), true), View::Tab(Tab::Storage));
        assert_eq!(view_of(&at(Some(Tab::Sound), "", " night "), false), View::Found("night".into()));
    }

    #[test]
    fn only_what_a_part_needs_is_asked_for() {
        assert_eq!(wanted(&View::Tab(Tab::Sound), false), [Tab::Sound, Tab::Computer]);
        assert_eq!(wanted(&View::Tab(Tab::Sound), true), [Tab::Sound, Tab::Computer, Tab::Downloads]);
        assert_eq!(wanted(&View::Changed, false).len(), Tab::ALL.len());
    }

    #[test]
    fn a_row_opens_the_part_it_is_in_now() {
        assert_eq!(view_of(&at(Some(Tab::Language), "display.theme", ""), false), View::Tab(Tab::Appearance));
        assert_eq!(view_of(&at(Some(Tab::Downloads), "release-sites", ""), false), View::Tab(Tab::Quality));
    }

    #[test]
    fn the_page_stands_in_the_middle_with_even_room_on_both_sides() {
        assert_eq!(spare(1627., 240., 48.), 259.5);
        assert_eq!(spare(1000., 240., 48.), 0.);
    }
}
