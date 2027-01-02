mod attention;
mod bar;
mod chips;
mod cover;
mod dock;
mod ends;
pub mod glow;
pub mod menus;
mod rail;
mod room;
mod slide;
mod swap;
mod tabs;
mod video;

use std::cell::Cell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, ExternalPaths, FocusHandle, Focusable as _, KeyBinding, KeyDownEvent,
    MouseButton, NavigationDirection, ScrollHandle, Subscription, Task, Window, actions, deferred, div,
};

use self::attention::Attention;
use self::chips::{Bell, DownloadsDot, Moving, SettingsDot};
use self::cover::Cover;
use self::dock::Dock;
use self::ends::Ends;
use self::slide::{Pages, Slide, passing};
use self::swap::{Swap, WAITS, WAITS_FOR_A_SEASON};
use crate::actions;
use crate::look::{self, Words, u};
use crate::nav::{self, Spot};
use crate::pages::notices::DeviceCards;
use crate::pages::people::{Face, Teller};
use crate::pages::{self, Living};
use crate::parts::caption::show_lights;
use crate::parts::layers::{self, Layers};
use crate::parts::toast::{self, Toasts};
use crate::parts::{docked, flight, is_letter, keep_below, motion, on_phone, turn_phone};
use crate::player::Player;
use crate::player::media::number_of;
use crate::player::panels::keys;
use crate::player::panels::over::Over;
use crate::player::panels::room::{Session, session};
use crate::player::trailer::Trailer;
use crate::state::places::{Place, Section, Tab, window_title};
use crate::state::tabs::How;
use crate::state::{store, undo};
use crate::system::motion::minimised;

const MINIMISING: Duration = Duration::from_millis(400);
const STILL_MINIMISED: Duration = Duration::from_secs(20);
const GLOWS: Duration = Duration::from_millis(260);
const REPEATS: Duration = Duration::from_millis(1100);

actions!(
    yoru,
    [
        GoHome,
        GoLibrary,
        GoBrowse,
        GoSchedule,
        GoDownloads,
        GoSettings,
        GoBack,
        GoForward,
        OpenSearch,
        SlashSearch,
        ShowMoving,
        ShowKeys,
        NextArea,
        Refresh,
        FullScreen,
        CloseTop,
        NewTab,
        CloseTab,
        NextTab,
        PreviousTab,
        ReopenTab,
        Bigger,
        Smaller,
        UsualSize,
        NextStop,
        PreviousStop,
        UndoNewest,
    ]
);

macro_rules! main_key {
    ($key:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
    };
}

pub fn bind_keys(cx: &mut App) {
    let typing = Some("!Input && !Player && !Layer");
    cx.bind_keys([
        KeyBinding::new(main_key!("1"), GoHome, None),
        KeyBinding::new(main_key!("2"), GoLibrary, None),
        KeyBinding::new(main_key!("3"), GoBrowse, None),
        KeyBinding::new(main_key!("4"), GoSchedule, None),
        KeyBinding::new(main_key!("5"), GoDownloads, None),
        KeyBinding::new(main_key!(","), GoSettings, None),
        KeyBinding::new("alt-left", GoBack, None),
        KeyBinding::new("alt-right", GoForward, None),
        KeyBinding::new(main_key!("k"), OpenSearch, None),
        KeyBinding::new("/", SlashSearch, typing),
        KeyBinding::new("d", ShowMoving, typing),
        KeyBinding::new("?", ShowKeys, Some("!Input && !Player")),
        KeyBinding::new("f6", NextArea, None),
        KeyBinding::new("f5", Refresh, None),
        KeyBinding::new("f11", FullScreen, None),
        KeyBinding::new("escape", CloseTop, None),
        KeyBinding::new(main_key!("t"), NewTab, None),
        KeyBinding::new(main_key!("w"), CloseTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new(main_key!("shift-t"), ReopenTab, None),
        KeyBinding::new(main_key!("="), Bigger, None),
        KeyBinding::new(main_key!("+"), Bigger, None),
        KeyBinding::new(main_key!("-"), Smaller, None),
        KeyBinding::new(main_key!("0"), UsualSize, None),
        KeyBinding::new(main_key!("z"), UndoNewest, typing),
        KeyBinding::new("tab", NextStop, None),
        KeyBinding::new("shift-tab", PreviousStop, None),
    ]);
}

pub struct Frame {
    id: u64,
    living: HashMap<u64, Living>,
    shown: Option<(u64, Place)>,
    tab: u64,
    homes: Pages,
    slide: Option<Slide>,
    swap: Option<Swap>,
    steady: bool,
    left: HashMap<u64, FocusHandle>,
    focus: FocusHandle,
    rail_focus: FocusHandle,
    bar_focus: FocusHandle,
    tab_wide: Cell<f32>,
    layers: Entity<Layers>,
    toasts: Entity<Toasts>,
    cover: Entity<Cover>,
    attention: Entity<Attention>,
    moving: Entity<Moving>,
    bell: Entity<Bell>,
    face: Entity<Face>,
    devices: Entity<DeviceCards>,
    teller: Entity<Teller>,
    stuck: Entity<DownloadsDot>,
    fresh: Entity<SettingsDot>,
    dock: Entity<Dock>,
    ends: Entity<Ends>,
    tab_scroll: ScrollHandle,
    tab_seen: Cell<(u64, usize)>,
    session: Entity<Session>,
    says: Entity<Over>,
    player: Option<Entity<Player>>,
    trailer: Option<Entity<Trailer>>,
    looking: Task<()>,
    pressed: Option<Instant>,
    _watching: [Subscription; 4],
}

impl Frame {
    pub fn new(id: u64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        #[cfg(feature = "measure")]
        crate::measure::start(window, cx);
        let yoru = nav::yoru(cx);
        let here = window.window_handle().window_id();
        yoru.update(cx, |yoru, _| yoru.add_window(here, id));
        let seen = cx.observe_in(&yoru, window, |frame, _, window, cx| {
            frame.settle(window, cx);
            cx.notify();
        });
        let lost = cx.on_focus_lost(window, |frame, window, cx| {
            if !layers::focus_top(window, cx) {
                frame.focus_page(window, cx);
            }
        });
        cx.on_release(move |_, cx| {
            layers::forget(here, cx);
            nav::yoru(cx).update(cx, |yoru, _| yoru.drop_window(here));
        })
        .detach();
        let minimised = cx.observe_window_activation(window, |frame, window, cx| {
            frame.looking = Task::ready(());
            if window.is_window_active() {
                store::looked_at(cx);
                return Self::put_away(false, window, cx);
            }
            frame.looking = cx.spawn_in(window, async move |_, cx| {
                let mut wait = MINIMISING;
                loop {
                    cx.background_executor().timer(wait).await;
                    let look = |window: &mut Window, cx: &mut App| {
                        let unseen = cfg!(target_os = "linux") && !window.is_visible();
                        Self::put_away(unseen || number_of(window).is_some_and(minimised), window, cx);
                    };
                    if cx.update(look).is_err() || on_phone() {
                        return;
                    }
                    wait = STILL_MINIMISED;
                }
            });
        });
        let session = session(cx);
        let room = cx.observe(&session, |_, _, cx| cx.notify());
        let mut frame = Self {
            id,
            living: HashMap::new(),
            shown: None,
            tab: 0,
            homes: Pages::default(),
            slide: None,
            swap: None,
            steady: false,
            left: HashMap::new(),
            focus: cx.focus_handle(),
            rail_focus: cx.focus_handle(),
            bar_focus: cx.focus_handle(),
            tab_wide: Cell::new(f32::INFINITY),
            layers: layers::install(window, cx),
            toasts: cx.new(Toasts::new),
            cover: cx.new(|cx| Cover::new(window, cx)),
            attention: cx.new(Attention::new),
            moving: cx.new(Moving::new),
            bell: cx.new(Bell::new),
            face: cx.new(Face::new),
            devices: cx.new(DeviceCards::new),
            teller: cx.new(Teller::new),
            stuck: cx.new(DownloadsDot::new),
            fresh: cx.new(SettingsDot::new),
            dock: {
                let frame = cx.weak_entity();
                cx.new(|_| Dock::new(frame))
            },
            ends: {
                let frame = cx.weak_entity();
                cx.new(|_| Ends::new(frame))
            },
            tab_scroll: ScrollHandle::new(),
            tab_seen: Cell::default(),
            session,
            says: cx.new(Over::new),
            player: None,
            trailer: None,
            looking: Task::ready(()),
            pressed: None,
            _watching: [seen, lost, minimised, room],
        };
        pages::settings::keep_readable(window, cx);
        pages::settings::fit(window, cx);
        frame.settle(window, cx);
        if nav::yoru(cx).read(cx).desk.main().id == id {
            pages::setup::offer(window, cx);
        }
        frame
    }

    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let yoru = nav::yoru(cx);
        let (tab, entry, place, title, alive) = {
            let tabs = yoru.read(cx).tabs(self.id);
            let entry = tabs.entry();
            (tabs.open().id, entry.id, entry.place.clone(), window_title(&entry.place, &entry.name), tabs.alive())
        };
        window.set_window_title(&title);
        let before = self.shown.replace((entry, place.clone()));
        let moved = before.as_ref().is_none_or(|(old, _)| *old != entry);
        if moved {
            let one_of_many =
                matches!(place, Place::Show(_) | Place::Person(_) | Place::Character(_) | Place::Watch(_));
            self.steady = !one_of_many && before.as_ref().is_some_and(|(_, old)| place.same_page(old));
            layers::close_all(window, cx);
            if let (Some((old, _)), Some(focus)) = (&before, window.focused(cx)) {
                self.left.insert(*old, focus);
            }
            let same_tab = std::mem::replace(&mut self.tab, tab) == tab;
            if !same_tab {
                self.homes = Pages::default();
            }
            let still = !same_tab || cx.reduce_motion() || yoru.read(cx).desk.covered(self.id);
            self.slide = if still || !docked() { None } else { self.slide_to(before.as_ref(), entry, &place) };
            self.swap = if still { None } else { self.swap_from(before.as_ref(), &place, window, cx) };
            if let Some(section) = place.section() {
                self.homes[section as usize] = Some(entry);
            }
        }
        let spot = Spot { window: self.id, entry };
        match self.living.get(&entry) {
            None => {
                let page = pages::make(&place, spot, window, cx);
                self.living.insert(entry, page);
            }
            Some(page) if !moved && before.is_some_and(|(_, old)| old != place) => page.changed(&place, window, cx),
            Some(page) if moved => page.shown_again(&place, window, cx),
            Some(_) => {}
        }
        if moved {
            let old = self.swap.as_ref().map(|swap| swap.old);
            self.living.retain(|id, _| *id == entry || Some(*id) == old || alive.contains(id));
            self.left.retain(|id, _| *id == entry || alive.contains(id));
            self.focus_page(window, cx);
        }
        self.settle_player(window, cx);
        self.settle_trailer(moved, window, cx);
    }

    fn slide_to(&self, before: Option<&(u64, Place)>, entry: u64, place: &Place) -> Option<Slide> {
        let (old, from) = before?;
        let (from, to) = (from.section()? as usize, place.section()? as usize);
        if from == to {
            return None;
        }
        let mut pages = self.homes;
        (pages[from], pages[to]) = (Some(*old), Some(entry));
        let at = self.slide.as_ref().filter(|slide| !slide.done()).map_or(from as f32, Slide::at);
        Some(Slide::new(at, to, pages))
    }

    fn swap_from(&self, before: Option<&(u64, Place)>, place: &Place, window: &Window, cx: &App) -> Option<Swap> {
        let (Some((old, Place::Show(_))), Place::Show(show)) = (before, place) else { return None };
        if window.last_input_was_keyboard() || flight::flies(*show, cx) {
            return None;
        }
        let seen = self.swap.as_ref().filter(|swap| swap.waits()).map_or(*old, |swap| swap.old);
        let season = pages::show::next_season(*show, window, cx);
        Some(Swap::new(seen, if season { WAITS_FOR_A_SEASON } else { WAITS }))
    }

    fn swapping(&self, entry: u64, window: &Window, cx: &App) -> Option<Vec<AnyElement>> {
        let swap = self.swap.as_ref().filter(|swap| swap.old != entry)?;
        let (old, new) = (self.living.get(&swap.old)?, self.living.get(&entry)?);
        swap.look(new.ready(cx));
        window.request_animation_frame();
        let (leaving, coming) = swap.shown();
        let one = |entry: u64, page: &Living, shown: f32| {
            div().id(("page", entry as usize)).absolute().inset_0().opacity(shown).child(page.view())
        };
        let (old, new) = (one(swap.old, old, leaving), one(entry, new, coming));
        Some(if swap.waits() {
            vec![new.into_any_element(), old.occlude().into_any_element()]
        } else {
            vec![old.into_any_element(), new.occlude().into_any_element()]
        })
    }

    fn pages(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.slide.take_if(|slide| slide.done());
        self.swap.take_if(|swap| swap.done());
        let held = |entry: u64, page: &Living| div().id(("page", entry as usize)).absolute().child(page.view());
        let entry = self.shown.as_ref().map(|(entry, _)| *entry).unwrap_or_default();
        let goal = self.slide.as_ref().and_then(Slide::goal).unwrap_or(entry);
        let come = motion::here(("page-here", goal as usize), true, motion::QUICK, window, cx);
        let come = if self.steady { 1. } else { come };
        if let Some(both) = self.swapping(entry, window, cx) {
            return both;
        }
        let Some(slide) = &self.slide else {
            let page = self.page().map(|page| held(entry, page).inset_0().opacity(come).into_any_element());
            return page.into_iter().collect();
        };
        let width = window.viewport_size().width;
        let one = |(section, away): (usize, f32)| {
            let page = slide.pages[section].and_then(|entry| Some((entry, self.living.get(&entry)?)));
            let page = match page {
                Some((entry, page)) => held(entry, page),
                None => div().id(("passing", section)).absolute().child(passing(section, window, cx)),
            };
            page.top_0().bottom_0().left(width * away).w(width).into_any_element()
        };
        let all = slide.seen().into_iter().map(one).collect();
        slide.start();
        window.request_animation_frame();
        all
    }

    fn put_away(away: bool, window: &Window, cx: &mut App) {
        let here = window.window_handle().window_id();
        let seen = nav::yoru(cx).update(cx, |yoru, _| yoru.put_away(here, away));
        store::set_visible(seen, cx);
    }

    fn page(&self) -> Option<&Living> {
        self.living.get(&self.shown.as_ref()?.0)
    }

    fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.shown.as_ref().map(|(entry, _)| *entry).unwrap_or_default();
        let focus = self.left.remove(&entry).or_else(|| Some(self.page()?.focus(cx)));
        focus.unwrap_or_else(|| self.focus.clone()).focus(window, cx);
    }

    fn go(&mut self, section: Section, how: How, window: &mut Window, cx: &mut Context<Self>) {
        let inside = self.shown.as_ref().is_some_and(|(_, place)| place.section() == Some(section));
        let place = match section {
            Section::Library if !inside => pages::library::last_used(cx),
            _ => section.place(),
        };
        let here = self.shown.as_ref().is_some_and(|(_, shown)| *shown == place);
        if here && how == How::Here && !nav::yoru(cx).read(cx).desk.covered(self.id) {
            if let Some(page) = self.page()
                && !page.to_top(window, cx)
            {
                page.refresh(window, cx);
            }
            return;
        }
        nav::open_as(place, how, window, cx);
    }

    fn pressed_anew(&mut self) -> bool {
        let before = self.pressed.replace(Instant::now());
        before.is_none_or(|before| before.elapsed() > REPEATS)
    }

    fn by_letter(&mut self, run: impl FnOnce(&mut Self, &mut Window, &mut App), window: &mut Window, cx: &mut App) {
        if pages::settings::here("own.letters", cx) == "false" {
            return cx.propagate();
        }
        run(self, window, cx);
    }

    fn next_area(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.shown.as_ref().map(|(entry, _)| *entry) else { return };
        if layers::any(window, cx) || nav::yoru(cx).read(cx).desk.covered(self.id) {
            return cx.propagate();
        }
        let page = self.page().map(|page| page.focus(cx));
        let small = self.player.as_ref().map(|player| player.focus_handle(cx));
        let areas = [page, Some(self.rail_focus.clone()), Some(self.bar_focus.clone()), small];
        let inside = |area: &Option<FocusHandle>| area.as_ref().is_some_and(|area| area.contains_focused(window, cx));
        let here = areas.iter().position(inside).unwrap_or(0);
        if here == 0
            && let Some(focused) = window.focused(cx)
        {
            self.left.insert(entry, focused);
        }
        let next = (1..areas.len()).map(|step| (here + step) % areas.len()).find(|at| areas[*at].is_some());
        match next.and_then(|at| areas[at].as_ref().filter(|_| at > 0)) {
            Some(area) => {
                area.focus(window, cx);
                window.focus_next(cx);
            }
            None => self.focus_page(window, cx),
        }
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !layers::step_back(window, cx) {
            cx.propagate();
        }
    }
}

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        turn_phone(window);
        pages::settings::keep_readable(window, cx);
        toast::raise(0., cx);
        keep_below(self.room_below(window, cx), cx);
        let look = look::of(cx);
        let (page_colour, text, plain) = (look.page, look.text, look.plain);
        let entry = self.shown.as_ref().map(|(entry, _)| *entry).unwrap_or_default();
        let top = nav::yoru(cx).read(cx).top(entry);
        let covered = self.trailer.is_some() || nav::yoru(cx).read(cx).desk.covered(self.id);
        if !covered || self.trailer.is_some() {
            show_lights(true, window);
        }
        let growing = self.trailer.is_none() && self.player.as_ref().is_some_and(|player| player.read(cx).growing(cx));
        let hidden = covered && !growing;
        let pages = if hidden { Vec::new() } else { self.pages(window, cx) };
        let setting_up = matches!(self.shown, Some((_, Place::Setup(_))));
        let main = nav::yoru(cx).read(cx).desk.main().id == self.id;
        self.teller.update(cx, |teller, cx| teller.hold(covered, cx));
        let lit = !(top.stage && !top.scrolled) && !hidden && !setting_up;
        let lit = motion::here("glow", lit, GLOWS, window, cx);
        let light = (lit > 0. && !plain).then(|| glow::glow(look::of(cx), lit));
        div()
            .id("yoru")
            .key_context("Yoru")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|frame, event: &KeyDownEvent, window, cx| {
                if !is_letter(&event.keystroke) {
                    return;
                }
                let around = window.context_stack();
                let inside = |name: &str| around.iter().any(|part| part.contains(name));
                if inside("Layer") {
                    frame.pressed = Some(Instant::now());
                } else if !inside("Input") && !inside("Player") && pages::settings::here("own.letters", cx) == "false" {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|frame, _: &GoHome, window, cx| frame.go(Section::Home, How::Here, window, cx)))
            .on_action(cx.listener(|frame, _: &GoLibrary, window, cx| {
                frame.go(Section::Library, How::Here, window, cx);
            }))
            .on_action(cx.listener(|frame, _: &GoBrowse, window, cx| frame.go(Section::Browse, How::Here, window, cx)))
            .on_action(cx.listener(|frame, _: &GoSchedule, window, cx| {
                frame.go(Section::Schedule, How::Here, window, cx);
            }))
            .on_action(cx.listener(|frame, _: &GoDownloads, window, cx| {
                frame.go(Section::Downloads, How::Here, window, cx);
            }))
            .on_action(cx.listener(|frame, _: &GoSettings, window, cx| {
                frame.go(Section::Settings, How::Here, window, cx);
            }))
            .on_action(cx.listener(|_, _: &GoBack, window, cx| {
                nav::back(window, cx);
            }))
            .on_action(cx.listener(|_, _: &GoForward, window, cx| {
                nav::forward(window, cx);
            }))
            .capture_key_up(cx.listener(|frame, _, _, _| frame.pressed = None))
            .on_modifiers_changed(cx.listener(|frame, _, _, _| frame.pressed = None))
            .on_action(cx.listener(|frame, _: &OpenSearch, window, cx| {
                if frame.pressed_anew() {
                    pages::search::turn(window, cx);
                }
            }))
            .on_action(cx.listener(|frame, _: &Refresh, window, cx| {
                if let Some(page) = frame.page() {
                    page.refresh(window, cx);
                }
            }))
            .on_action(cx.listener(|frame, _: &FullScreen, window, _| {
                if frame.pressed_anew() {
                    crate::turn_full_screen(window);
                }
            }))
            .on_action(cx.listener(|frame, _: &CloseTop, window, cx| frame.escape(window, cx)))
            .on_action(cx.listener(|_, _: &NewTab, window, cx| {
                if nav::one_more(window, cx, |tabs| tabs.blank()) {
                    window.defer(cx, pages::search::open);
                }
            }))
            .on_action(cx.listener(|_, _: &CloseTab, window, cx| {
                let last = nav::tabs(window, cx, |tabs| !tabs.close_open() && tabs.list().len() == 1);
                if cfg!(target_os = "macos") && last == Some(true) {
                    window.remove_window();
                }
            }))
            .on_action(cx.listener(|_, _: &NextTab, window, cx| {
                nav::tabs(window, cx, |tabs| tabs.choose_next());
            }))
            .on_action(cx.listener(|_, _: &PreviousTab, window, cx| {
                nav::tabs(window, cx, |tabs| tabs.choose_previous());
            }))
            .on_action(cx.listener(|_, _: &ReopenTab, window, cx| {
                if nav::tabs(window, cx, |tabs| tabs.has_shut()).unwrap_or_default() {
                    nav::one_more(window, cx, |tabs| tabs.reopen());
                }
            }))
            .on_action(cx.listener(|frame, _: &SlashSearch, window, cx| {
                frame.by_letter(|_, window, cx| pages::search::open(window, cx), window, cx);
            }))
            .on_action(cx.listener(|frame, _: &ShowMoving, window, cx| {
                let show = |frame: &mut Self, window: &mut Window, cx: &mut App| {
                    if frame.pressed_anew() {
                        frame.moving.update(cx, |moving, cx| moving.panel(window, cx));
                    }
                };
                frame.by_letter(show, window, cx);
            }))
            .on_action(cx.listener(|frame, _: &NextArea, window, cx| frame.next_area(window, cx)))
            .on_action(cx.listener(|frame, _: &ShowKeys, window, cx| {
                let show = |frame: &mut Self, window: &mut Window, cx: &mut App| {
                    if frame.pressed_anew() && !keys::close(window, cx) && !layers::any(window, cx) {
                        keys::open(window, cx);
                    }
                };
                frame.by_letter(show, window, cx);
            }))
            .on_action(cx.listener(|_, _: &Bigger, _, cx| pages::settings::grow(1, cx)))
            .on_action(cx.listener(|_, _: &Smaller, _, cx| pages::settings::grow(-1, cx)))
            .on_action(cx.listener(|_, _: &UsualSize, _, cx| pages::settings::grow(0, cx)))
            .on_action(cx.listener(|_, _: &UndoNewest, _, cx| {
                if !undo::press_newest(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|_, _: &NextStop, window, cx| layers::walk(window, cx, |w, cx| w.focus_next(cx))))
            .on_action(
                cx.listener(|_, _: &PreviousStop, window, cx| layers::walk(window, cx, |w, cx| w.focus_prev(cx))),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|_, _, window, cx| {
                    nav::back(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|_, _, window, cx| {
                    nav::forward(window, cx);
                }),
            )
            .on_drop(|files: &ExternalPaths, window, cx| pages::search::dropped(files.paths(), window, cx))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(page_colour)
            .text_color(text)
            .text_face()
            .body_words()
            .child(actions::watch_pointer())
            .children(light)
            .when(!hidden, |all| {
                let all = all.children(pages);
                if setting_up {
                    return all.child(self.setup_bar(window, cx));
                }
                if !docked() {
                    let all = all.child(self.rail(top.stage, cx)).child(self.bar(top, window, cx));
                    return all.children(self.edge(cx)).child(self.ends.clone());
                }
                let all = all.child(self.bar(top, window, cx));
                if growing {
                    return all;
                }
                all.child(self.dock.clone()).child(self.ends.clone())
            })
            .children(match &self.trailer {
                Some(trailer) => Some(div().absolute().inset_0().child(trailer.clone())),
                None => self.player.clone().map(|player| div().absolute().inset_0().child(player)),
            })
            .when(main && !setting_up, |all| {
                let listed =
                    !covered && matches!(&self.shown, Some((_, Place::Settings(own))) if own.tab == Some(Tab::Devices));
                let cards = (!listed).then(|| div().absolute().inset_0().child(self.devices.clone()));
                all.child(self.room_says(covered, cx)).child(self.teller.clone()).children(cards.map(deferred))
            })
            .child(self.layers.clone())
            .child(self.toasts.clone())
            .child(self.cover.clone())
    }
}

impl Frame {
    fn edge(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let look = look::of(cx);
        look.plain
            .then(|| div().absolute().left(u(crate::parts::RAIL)).top_0().bottom_0().w(gpui::px(1.)).bg(look.line))
    }
}
