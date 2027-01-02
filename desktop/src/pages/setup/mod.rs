mod guide;
mod steps;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, Axis, ClickEvent, Context, Entity, FocusHandle, Focusable, Hsla, Role, ScrollHandle,
    SharedString, Subscription, Window, div, linear_color_stop, linear_gradient, relative,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::scroll::Scrollbar;

use self::guide::{Ending, STEPS, name};
use super::Page;
use super::settings::shared::Follow;
use super::settings::{Ground, own};
use crate::here::alone;
use crate::images::picture;
use crate::look::{self, Class, Words, u};
use crate::nav::{self, Spot};
use crate::parts::button::{Button, button};
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::{BAR, Space, icon, keyboard_open, motion, on_phone, rail, ring};
use crate::rules::home::Period;
use crate::server::live::Stale;
use crate::server::system::Setup as Told;
use crate::state::fetching::{AccessNow, DiscoverRow, SetupNow};
use crate::state::places::{Place, Step, Tab};
use crate::state::restart::{self, Cause};
use crate::state::store::{self, Change, Look, Watch, watch};

const WIDE: f32 = 680.;
const TALL: f32 = 860.;
const ROUND: f32 = 40.;
const LEAST: (f32, f32) = (WIDE + 2. * ROUND, 600.);
const SLIM: f32 = 480.;
const TYPING: f32 = 640.;
const PICTURED: f32 = 1000.;
const SLIDES: f32 = 20.;
const CIRCLE: f32 = 30.;
const POSTER: f32 = 280.;
const WALL_GAP: f32 = 16.;

pub struct Setup {
    step: Step,
    back: bool,
    ground: Entity<Ground>,
    shows: Watch<DiscoverRow>,
    pieces: HashMap<&'static str, AnyView>,
    parts_open: bool,
    scroll: ScrollHandle,
    glide: Glide,
    next: FocusHandle,
    around: FocusHandle,
    follow: Follow,
    restoring: bool,
    _ears: [Subscription; 3],
}

fn step_of(place: &Place) -> Step {
    if let Place::Setup(step) = place { *step } else { Step::Welcome }
}

fn tabs_of(step: Step) -> Vec<Tab> {
    let more: &[Tab] = match step {
        Step::Welcome => &[Tab::Library, Tab::Storage],
        Step::Sources => &[Tab::Library, Tab::Quality],
        Step::Storage => &[Tab::Storage],
        Step::Done => &[Tab::Devices],
        Step::Computer if on_phone() => &[Tab::Downloads, Tab::Notifications],
        Step::Account | Step::Watching | Step::Computer => &[],
    };
    [&[Tab::Accounts, Tab::Computer], more].concat()
}

fn picks(cx: &App) -> BTreeSet<String> {
    guide::picks(&own::get(guide::PICKED, cx))
}

fn passed(cx: &App) -> BTreeSet<String> {
    guide::words_of(&own::get(guide::PASSED, cx))
}

fn pass(step: Step, cx: &mut App) {
    let mut all = passed(cx);
    if STEPS.contains(&step) && all.insert(step.word().into()) {
        let _ = own::set(guide::PASSED, &all.into_iter().collect::<Vec<_>>().join(","), cx);
    }
}

fn fetch_wanted(setup: &Told, cx: &mut App) {
    for name in guide::wanted(setup, &picks(cx)) {
        fetch(name, cx);
    }
}

fn fetch(name: String, cx: &mut App) {
    Change::new(move |yoru| yoru.install(&name))
        .makes_old(Stale::everything())
        .failing("A part didn't download")
        .send(cx);
}

pub fn after_copy(window: &mut Window, cx: &mut App) {
    let yoru = nav::yoru(cx);
    let yoru = yoru.read(cx);
    let Place::Setup(step) = yoru.tabs(yoru.window_of(window)).entry().place else { return };
    if step == Step::Welcome
        && let Some(setup) = store::known(&SetupNow, cx)
    {
        fetch_wanted(&setup, cx);
    }
    if step != Step::Done {
        nav::open(Place::Setup(Step::Done), window, cx);
    }
}

pub fn part_name(part: &str) -> Option<&'static str> {
    guide::named(part).map(|named| named.title)
}

fn sign(step: Step) -> &'static str {
    match step {
        Step::Welcome => "moon",
        Step::Sources => "globe",
        Step::Account => "user",
        Step::Watching => "play",
        Step::Storage => "hard-drive",
        Step::Computer if on_phone() => "smartphone",
        Step::Computer => "monitor",
        Step::Done => "check",
    }
}

fn badge(sign: &'static str, fill: Hsla, ink: Hsla) -> impl IntoElement {
    div()
        .size(u(40.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(fill)
        .child(icon(sign).size(u(20.)).text_color(ink))
}

impl Setup {
    pub fn new(place: &Place, _: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let step = step_of(place);
        let ground = Ground::new(&tabs_of(step), cx);
        let restart = restart::here(cx);
        let ears = [
            cx.observe(&ground, |_, _, cx| cx.notify()),
            cx.observe_in(&restart, window, |page, restart, window, cx| {
                let now = restart.read(cx).now();
                let restored = page.restoring && now.is_none();
                page.restoring = now.is_some_and(|now| now.cause == Cause::Restore);
                if restored && page.told(cx).is_some_and(|told| told.ready && !guide::lost_player(&told)) {
                    nav::open(Place::Home, window, cx);
                }
            }),
            cx.observe_keystrokes(|page, event, window, cx| {
                if event.keystroke.key == "tab" {
                    let (follow, around, view) = (page.follow.clone(), page.around.clone(), cx.entity_id());
                    window.on_next_frame(move |window, cx| follow.show(&around, view, window, cx));
                }
            }),
        ];
        let scroll = ScrollHandle::new();
        let glide = Glide::new(scroll.clone(), Axis::Vertical);
        let follow = Follow::new(scroll.clone(), glide.clone());
        ground.update(cx, |ground, _| ground.follow = Some(follow.clone()));
        Self {
            step,
            back: false,
            ground,
            shows: watch(DiscoverRow(Period::Today.sort().into(), Period::Today.ask()), cx),
            pieces: HashMap::new(),
            parts_open: false,
            glide,
            scroll,
            next: cx.focus_handle(),
            around: cx.focus_handle(),
            follow,
            restoring: false,
            _ears: ears,
        }
    }

    fn told(&self, cx: &App) -> Option<Arc<Told>> {
        self.ground.read(cx).setup.data(cx)
    }

    fn note(&self, step: Step, cx: &App) -> guide::Note {
        let passed = passed(cx);
        self.ground.read(cx).with(cx, |facts| guide::note(step, facts, &passed))
    }

    fn words(&self, cx: &App) -> (&'static str, &'static str) {
        match self.step {
            Step::Welcome => {
                ("Welcome to Yoru", "Five short steps and you're watching. Settings can change all of it later.")
            }
            Step::Sources if alone() => (
                "Where episodes come from",
                "Yoru searches the sites you add here. It comes with none, so add at least one.",
            ),
            Step::Sources => (
                "Where episodes come from",
                "Yoru searches the sites you add here. It comes with none, so add at least one, or a folder of your own.",
            ),
            Step::Account => {
                ("Your list and your name", "Connect your anime list and Yoru keeps it up to date as you watch.")
            }
            Step::Watching => ("How you watch", "For every show. Each show can still have its own sound and skipping."),
            Step::Storage => ("Room for episodes", "Choose how much room watched episodes may take, and when they go."),
            Step::Computer if on_phone() => (
                concat!("Yoru on ", here!()),
                "Choose whether Yoru tells you about new episodes, and whether it downloads on mobile data.",
            ),
            Step::Computer => (
                concat!("Yoru on ", here!()),
                "Yoru has to run for alerts, downloads and your other devices. Choose how it stays around.",
            ),
            Step::Done => {
                let ending: Ending = self.ground.read(cx).with(cx, guide::ending);
                (ending.title(), ending.lead())
            }
        }
    }

    fn circles(&self, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let done = STEPS.map(|step| self.note(step, cx).done);
        let step = self.step;
        let circles = STEPS.into_iter().enumerate().map(move |(at, each)| {
            let (here, ready) = (each == step, done[at]);
            let (fill, ink, edge) = match (here, ready) {
                (true, _) => (look.accent, look.on_accent, look.accent),
                (false, true) => (look.control, look.good, look.control),
                (false, false) => (gpui::transparent_black(), look.muted, look.edge),
            };
            let inside = if ready && !here {
                icon("check").size(u(16.)).text_color(ink).into_any_element()
            } else {
                div().label_words().text_color(ink).child((at + 1).to_string()).into_any_element()
            };
            let behind = at.checked_sub(1).map(|before| if done[before] { look.good_mark } else { look.edge });
            let words = if here { look.text } else { look.muted };
            let over = look.hover_row;
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_center()
                .children(behind.map(|colour| {
                    div()
                        .absolute()
                        .top(u(6. + CIRCLE / 2. - 1.))
                        .left(relative(-0.5))
                        .w_full()
                        .px(u(CIRCLE / 2. + 8.))
                        .child(div().w_full().h(u(2.)).rounded_full().bg(colour))
                }))
                .child(
                    div()
                        .id(SharedString::from(format!("step-{}", each.word())))
                        .role(Role::Link)
                        .aria_label(format!("Step {}: {}{}", at + 1, name(each), if ready { ", done" } else { "" }))
                        .aria_selected(here)
                        .tab_index(0)
                        .px(u(10.))
                        .py(u(6.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(u(6.))
                        .rounded(u(12.))
                        .cursor_pointer()
                        .when(!here, |it| it.hover(move |it| it.bg(over)))
                        .focus_visible(|it| it.shadow(ring(&look)))
                        .on_click(move |_, window, cx| {
                            nav::open(Place::Setup(each), window, cx);
                        })
                        .child(
                            div()
                                .size(u(CIRCLE))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .border_1()
                                .border_color(edge)
                                .bg(fill)
                                .child(inside),
                        )
                        .child(div().whitespace_nowrap().small_words().text_color(words).child(name(each)))
                        .test_support(),
                )
        });
        div()
            .id("setup-steps")
            .role(Role::Navigation)
            .aria_label("Setup steps")
            .flex()
            .flex_none()
            .mx(u(-24.))
            .children(circles.collect::<Vec<_>>())
    }

    fn press_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let step = self.step;
        if step == Step::Welcome
            && let Some(setup) = self.told(cx)
        {
            fetch_wanted(&setup, cx);
        }
        pass(step, cx);
        if step != Step::Done {
            nav::open(Place::Setup(guide::after(step)), window, cx);
            return;
        }
        nav::open(Place::Home, window, cx);
    }

    fn foot(&self, slim: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let step = self.step;
        let done = self.note(step, cx).done;
        let ending = (step == Step::Done).then(|| self.ground.read(cx).with(cx, guide::ending));
        let no_player = ending == Some(Ending::NoPlayer);
        let stuck = no_player || ending == Some(Ending::Missing);
        let skips = matches!(step, Step::Sources | Step::Account) && !done;
        let words = match step {
            Step::Welcome => "Set up Yoru",
            Step::Computer => "Finish",
            Step::Done if no_player => "Get Yoru's player",
            Step::Done if stuck => "Choose sources",
            Step::Done => "Start watching",
            _ if skips => "Skip this step",
            _ => "Continue",
        };
        let sign = match step {
            Step::Done if no_player => "download",
            Step::Done if !stuck => "play",
            _ => "arrow-right",
        };
        let next = button("setup-next", words).tall().after(sign).focus(&self.next);
        let next = if skips { next.usual() } else { next.main() };
        let next = next.on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
            if no_player {
                return fetch(guide::PLAYER.into(), cx);
            }
            if !stuck && !skips {
                return page.press_next(window, cx);
            }
            let to = if stuck { Step::Sources } else { guide::after(step) };
            nav::open(Place::Setup(to), window, cx);
        }));
        let link = |id: &'static str, words: &'static str, to: Place| -> Button {
            button(id, words).plain().tall().on_click(move |_, window, cx| {
                nav::open(to.clone(), window, cx);
            })
        };
        let rest = match step {
            Step::Done if stuck => Some(link("look-around", "Look around first", Place::Home)),
            Step::Welcome => Some(link("skip-setup", "Skip for now", Place::Home)),
            Step::Sources | Step::Account | Step::Watching | Step::Storage => {
                Some(link("skip-rest", "Skip the rest", Place::Setup(Step::Done)))
            }
            _ => None,
        };
        let back = guide::before(step).map(|before| link("setup-back", "Back", Place::Setup(before)));
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .children(back.map(|back| div().ml(u(-16.)).child(back)))
            .child(div().flex_1());
        if slim {
            let row = row.children(rest.map(|rest| div().mr(u(-16.)).child(rest)));
            return div().flex().flex_col().flex_none().gap(u(4.)).child(next.wide()).child(row);
        }
        row.children(rest).child(next)
    }

    fn wall(&self, width: f32, height: f32, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let page = look.page;
        let shows = self.shows.data(cx).filter(|_| !look.plain);
        let covers: Vec<SharedString> = shows
            .iter()
            .flat_map(|shows| &shows.items)
            .filter_map(|card| card.cover_large.clone().or(card.cover.clone()))
            .map(SharedString::from)
            .collect();
        let count = (width / POSTER).ceil().max(1.) as usize;
        let wide = (width - (count - 1) as f32 * WALL_GAP) / count as f32;
        let tall = wide * 1.5;
        let rows = ((height / (tall + WALL_GAP)).ceil() as usize + 1).max(2);
        let columns = (0..count).filter(|_| !covers.is_empty()).map(|column| {
            let shift = [-0.35, -0.75, -0.1][column % 3] * tall;
            let covers = &covers;
            let posters = (0..rows).map(move |row| {
                let cover = covers[(row * count + column) % covers.len()].clone();
                picture(cover).flex_none().w(u(wide)).h(u(tall)).rounded(u(12.)).bg(look.card)
            });
            div().flex_none().w(u(wide)).mt(u(shift)).flex().flex_col().gap(u(WALL_GAP)).children(posters)
        });
        let fade = |angle: f32, from: f32, until: f32| {
            let shade = linear_gradient(
                angle,
                linear_color_stop(page.opacity(from), 0.),
                linear_color_stop(page.opacity(0.), until),
            );
            div().absolute().inset_0().bg(shade)
        };
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .child(div().flex().items_start().gap(u(WALL_GAP)).children(columns.collect::<Vec<_>>()))
            .child(div().absolute().inset_0().bg(page.opacity(0.62)))
            .child(fade(180., 0.9, 0.25))
            .child(fade(0., 0.9, 0.35))
    }

    fn elsewhere(&self, cx: &App) -> Option<AnyElement> {
        let ground = self.ground.read(cx);
        match ground.access.look(cx) {
            Look::Failed(fault) => {
                let ground = self.ground.clone();
                let again = button("setup-again", "Try again").main().on_click(move |_, _, cx| {
                    ground.update(cx, |ground, cx| ground.again(cx));
                });
                let words = fault.words.clone();
                return Some(empty("cloud-off", "Setup couldn't be read").line(words).button(again).into_any_element());
            }
            Look::Away => {
                let words = "Setup goes on when it's back.";
                return Some(empty("cloud-off", "Yoru isn't answering").line(words).into_any_element());
            }
            _ => {}
        }
        if ground.access.data(cx)?.host {
            return None;
        }
        let home = button("setup-home", "Open Yoru").main().on_click(|_, window, cx| {
            nav::open(Place::Home, window, cx);
        });
        let words = "Finish setting Yoru up on the computer it runs on. This device can watch once that is done.";
        Some(empty("monitor", "Setup happens on the computer").line(words).button(home).into_any_element())
    }
}

impl Focusable for Setup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.next.clone()
    }
}

impl Page for Setup {
    fn changed(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        let step = step_of(place);
        (self.back, self.step) = ((step as usize) < self.step as usize, step);
        let tabs = tabs_of(self.step);
        self.ground.update(cx, |ground, cx| ground.want(&tabs, cx));
        self.pieces.clear();
        self.follow.forget();
        self.scroll.set_offset(Default::default());
        self.next.focus(window, cx);
        cx.notify();
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.ground.update(cx, |ground, cx| ground.again(cx));
    }
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let space = Space::of(window);
        let width = space.page + rail();
        let all = div().id("setup").relative().size_full().bg(look.page);
        let middle = div().absolute().top(u(BAR)).left_0().right_0().bottom_0().flex().items_center().justify_center();
        if let Some(told) = self.elsewhere(cx) {
            return all.child(middle.px(u(24.)).child(told)).test_support();
        }
        let card = width >= LEAST.0 && space.height >= LEAST.1;
        let tall = (space.height - BAR - 32.).min(TALL);
        let open = matches!(self.step, Step::Welcome | Step::Done);
        let (title, lead) = self.words(cx);
        let typing = on_phone() && keyboard_open() && space.height < TYPING;
        let flat = space.flat();
        let circles = (STEPS.contains(&self.step) && !typing && !flat).then(|| self.circles(cx));
        let more = self.scroll.max_offset().y + self.scroll.offset().y > gpui::px(2.);
        let fade = linear_gradient(0., linear_color_stop(look.page, 0.), linear_color_stop(look.page.opacity(0.), 1.));
        let come = motion::grown(("setup-step", self.step as usize), true, window, cx).min(1.);
        let from = if self.back { -SLIDES } else { SLIDES };
        let body = self.body(window, cx).relative().left(u((1. - come) * from)).opacity(come);
        let guide = div()
            .flex()
            .flex_col()
            .map(|it| match card {
                true => it
                    .w(u(WIDE))
                    .h(u(tall))
                    .px(u(ROUND))
                    .pt(u(28.))
                    .pb(u(24.))
                    .rounded(u(20.))
                    .border_1()
                    .border_color(look.edge)
                    .bg(look.page)
                    .shadow(look.lifted()),
                false => it.size_full().max_w(u(WIDE)).px(u(24.)).pb(u(16.)),
            })
            .children(circles);
        all.children((card && width >= PICTURED).then(|| self.wall(width, space.height, cx)))
            .child(
                middle.child(
                    guide
                        .when(!typing, |guide| {
                            guide
                                .child(
                                    div()
                                        .id("setup-title")
                                        .role(Role::Heading)
                                        .pt(u(if flat { 4. } else { 20. }))
                                        .when(open, |it| it.text_center())
                                        .show_words(if open && card { Class::L } else { Class::M })
                                        .text_color(look.text)
                                        .opacity(come)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .pt(u(6.))
                                        .when(open, |it| it.text_center())
                                        .body_words()
                                        .text_color(look.body)
                                        .opacity(come)
                                        .child(lead),
                                )
                        })
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .mx(u(-8.))
                                .when(!typing, |it| it.my(u(if flat { 8. } else { 16. })))
                                .child(
                                    div()
                                        .id("setup-scroll")
                                        .size_full()
                                        .overflow_y_scroll()
                                        .restrict_scroll_to_axis()
                                        .track_scroll(&self.scroll)
                                        .track_focus(&self.around)
                                        .px(u(8.))
                                        .py(u(4.))
                                        .child(body),
                                )
                                .child(self.glide.wheel())
                                .when(more, |it| {
                                    it.child(div().absolute().left_0().right_0().bottom_0().h(u(32.)).bg(fade))
                                })
                                .child(Scrollbar::vertical(&self.scroll)),
                        )
                        .children((!typing).then(|| self.foot(width < SLIM, cx))),
                ),
            )
            .test_support()
    }
}

struct First {
    setup: Watch<SetupNow>,
    access: Watch<AccessNow>,
}

pub fn offer(window: &mut Window, cx: &mut App) {
    let first = cx.new(|cx| First { setup: watch(SetupNow, cx), access: watch(AccessNow, cx) });
    let kept = Rc::new(RefCell::new(Some(first.clone())));
    window
        .observe(&first, cx, move |first, window, cx| {
            let first = first.read(cx);
            let (Some(setup), Some(access)) = (first.setup.data(cx), first.access.data(cx)) else { return };
            if kept.borrow_mut().take().is_none() {
                return;
            }
            let yoru = nav::yoru(cx);
            let yoru = yoru.read(cx);
            let id = yoru.window_of(window);
            let home = matches!(yoru.tabs(id).entry().place, Place::Home) && !yoru.desk.covered(id);
            if home && guide::starts_with_setup(&setup, access.host) {
                nav::change(Place::Setup(Step::Welcome), window, cx);
            }
        })
        .detach();
}
