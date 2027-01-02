use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyWindowHandle, App, Bounds, Context, DispatchPhase, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ResizeEdge, Role, Subscription, Task, WeakEntity,
    Window, WindowBounds, WindowDecorations, WindowKind, WindowOptions, black, canvas, deferred, div, point, px, size,
    white,
};
use gpui_kit::TestSupportExt as _;

use super::Player;
use super::bits::{Control, control, glass, shade, volume_icon};
use super::core::{Core, RING_AFTER, Step};
use super::device;
use super::ending::STAYED;
use super::float::{self, EDGES, GLIDES, Grab, NARROW};
use super::hands::JUMP;
use super::media::number_of;
use super::panels::over::Over;
use super::rate::{self, Rate};
use super::small::{End, eased};
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::{button, spinner};
use crate::parts::on_phone;
use crate::rules::keys::{Action, Heard};
use crate::rules::watching::By;
use crate::state::tabs::Shape;
use crate::system::afloat::{self, Spot};
use crate::system::shell;

const ON_TOP: &str = "To keep this on top, press Alt+F3 and choose Keep above others, if your desktop has it.";
const ON_TOP_TOLD: &str = "yoru.player.window.told";
const ON_TOP_FOR: Duration = Duration::from_secs(12);
const WIDTH: f32 = 480.;
const EDGE: f32 = 12.;
const LOWEST: f32 = 112.;
const SHOWN_FOR: Duration = Duration::from_millis(2600);
const TOP: f32 = 52.;
const BOTTOM: f32 = 48.;
const CARD: f32 = 136.;
const RATE: f32 = 156.;
const BUTTON: f32 = 44.;
const PLAY: f32 = 52.;
const ROOMY: f32 = 440.;
const LOW: f32 = 240.;
const APART: f32 = 1100.;
const NOTE: f32 = 48.;
const SIDE: f32 = 8.;
const CORNER: f32 = 16.;
const GRIP: f32 = 44.;
const STEP: f32 = 80.;
const USUAL: f32 = 16. / 9.;
const SHAPES: std::ops::RangeInclusive<f32> = 1. ..=2.7;

type Area = [f32; 4];

pub fn settled(kept: Option<[f32; 3]>, shape: f32, screens: &[Area]) -> Spot {
    let of = |[left, top, wide, tall]: Area| Spot { left, top, wide, tall };
    let [x, y, wide] = kept.unwrap_or([f32::MAX, f32::MAX, WIDTH]);
    let holds = |screen: &Spot| {
        let (across, down) = (x + wide / 2., y + wide / shape / 2.);
        across >= screen.left && across < screen.right() && down >= screen.top && down < screen.bottom()
    };
    let known = screens.iter().copied().map(of).find(holds);
    let room = known.unwrap_or_else(|| of(screens.first().copied().unwrap_or([0., 0., 1920., 1080.])));
    let (wide, tall) = float::fitted(wide, shape, NARROW, room);
    if known.is_some() {
        return float::inside(Spot { left: x, top: y, wide, tall }, room);
    }
    Spot { left: room.right() - wide - EDGE, top: room.bottom() - tall - EDGE, wide, tall }
}

fn scale(window: &Window) -> f32 {
    if cfg!(target_os = "macos") { 1. } else { window.scale_factor() }
}

fn here(window: &Window) -> Option<(isize, Spot)> {
    let number = number_of(window)?;
    Some((number, afloat::spot(number)?))
}

fn place_of(window: &Window) -> [f32; 3] {
    match here(window).filter(|_| cfg!(not(windows))) {
        Some((_, spot)) => [spot.left, spot.top, spot.wide],
        None => {
            let bounds = window.bounds();
            [bounds.origin.x, bounds.origin.y, bounds.size.width].map(f32::from)
        }
    }
}

fn put(number: isize, spot: Spot, cx: &mut Context<OwnView>) {
    cx.spawn(async move |_, _| afloat::put(number, spot)).detach();
}

struct Glide {
    from: Spot,
    to: Spot,
    since: Instant,
}

pub struct Own {
    pub handle: Option<AnyWindowHandle>,
    opening: Option<Task<()>>,
}

impl Own {
    pub fn new() -> Self {
        Self { handle: None, opening: None }
    }

    pub fn is_open(&self) -> bool {
        self.handle.is_some() || self.opening.is_some()
    }
}

struct OwnView {
    player: WeakEntity<Player>,
    core: Entity<Core>,
    focus: FocusHandle,
    shown: bool,
    hiding: Task<()>,
    grab: Option<Grab>,
    glide: Option<Glide>,
    shape: f32,
    leaves: bool,
    settled: bool,
    rate: Option<Entity<Rate>>,
    says: Entity<Over>,
    _seen: [Subscription; 4],
}

impl Player {
    pub fn own_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shape(cx) == Shape::Own {
            return self.from_own(true, cx);
        }
        if self.core.read(cx).tv().is_some() {
            return self.say(super::wires::NOT_ON_A_TV, cx);
        }
        if on_phone() {
            shell::float();
            return;
        }
        self.end_full_screen(window);
        self.panels.update(cx, |panels, cx| panels.close(window, cx));
        nav::shape(Shape::Own, window, cx);
    }

    pub fn open_own(&mut self, cx: &mut Context<Self>) {
        if self.own.is_open() {
            return;
        }
        let area = |bounds: Bounds<Pixels>| {
            [bounds.origin.x, bounds.origin.y, bounds.size.width, bounds.size.height].map(f32::from)
        };
        let screens: Vec<Area> = cx.displays().iter().map(|display| area(display.visible_bounds())).collect();
        let shape = shape_of(self.core.read(cx)).unwrap_or(USUAL);
        let spot = settled(device::of(cx).own_window(), shape, &screens);
        let bounds = Bounds::new(point(px(spot.left), px(spot.top)), size(px(spot.wide), px(spot.tall)));
        let hidden = crate::hidden();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(NARROW), px(LOWEST))),
            titlebar: None,
            kind: WindowKind::PopUp,
            is_resizable: false,
            is_minimizable: false,
            show: !hidden,
            focus: !hidden,
            app_id: Some(crate::system::APP_ID.into()),
            window_decorations: cfg!(target_os = "linux").then_some(WindowDecorations::Client),
            ..WindowOptions::default()
        };
        let (player, core) = (cx.weak_entity(), self.core.clone());
        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| OwnView::new(player, core, shape, window, cx))
        });
        self.own.opening = Some(cx.spawn(async move |player, cx| {
            let opened = opening.await;
            player
                .update(cx, |player, cx| {
                    player.own.opening = None;
                    match opened {
                        Ok((handle, _)) => player.own.handle = Some(handle),
                        Err(error) => {
                            eprintln!("the video's own window: {error:#}");
                            crate::state::undo::warn("Couldn't open the video's own window.", None, cx);
                            player.from_own(false, cx);
                        }
                    }
                    if player.shape(cx) != Shape::Own {
                        player.close_own(cx);
                    }
                })
                .ok();
        }));
    }

    pub fn close_own(&mut self, cx: &mut App) {
        let Some(handle) = self.own.handle.take() else { return };
        cx.defer(move |cx| {
            handle.update(cx, |_, window, _| window.remove_window()).ok();
        });
    }

    fn from_own(&mut self, full: bool, cx: &mut Context<Self>) {
        if self.shape(cx) != Shape::Own {
            return;
        }
        if !full {
            self.press_play(false, cx);
        }
        nav::yoru(cx).update(cx, |yoru, cx| {
            yoru.desk.shape(if full { Shape::Full } else { Shape::Small });
            cx.notify();
        });
        let main = self.window;
        if full && !crate::hidden() {
            cx.defer(move |cx| {
                if cfg!(target_os = "macos") {
                    cx.activate(true);
                }
                main.update(cx, |_, window, _| window.activate_window()).ok();
            });
        }
    }
}

pub fn shape_of(core: &Core) -> Option<f32> {
    let shape = core.screen()?.shape()? as f32;
    Some(shape.clamp(*SHAPES.start(), *SHAPES.end()))
}

impl OwnView {
    fn new(
        player: WeakEntity<Player>,
        core: Entity<Core>,
        shape: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        window.set_window_title("Yoru");
        let seen = cx.observe(&core, |_, _, cx| cx.notify());
        let kept = device::of(cx).own_window();
        if cfg!(not(windows)) {
            cx.on_next_frame(window, move |view, window, cx| view.settle(kept, window, cx));
        }
        let moved = cx.observe_window_bounds(window, |view, window, cx| {
            if !crate::hidden() && view.settled {
                device::keep_own_window(place_of(window), cx);
            }
        });
        let gone = match player.upgrade() {
            Some(player) => cx.observe_release_in(&player, window, |_, _, window, _| window.remove_window()),
            None => cx.on_release(|_, _| {}),
        };
        let lost = cx.on_focus_lost(window, |view, window, cx| view.focus.focus(window, cx));
        cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.act(|player, cx| player.lets_go(cx), cx);
            }
        })
        .detach();
        cx.on_release(|view, cx| {
            if !view.leaves {
                let player = view.player.clone();
                cx.defer(move |cx| {
                    player
                        .update(cx, |player, cx| {
                            player.own.handle = None;
                            player.from_own(false, cx);
                        })
                        .ok();
                });
            }
        })
        .detach();
        let mut view = Self {
            player,
            core,
            focus,
            shown: true,
            hiding: Task::ready(()),
            grab: None,
            glide: None,
            shape,
            leaves: false,
            settled: cfg!(windows),
            rate: None,
            says: cx.new(Over::new),
            _seen: [seen, moved, gone, lost],
        };
        view.wake(cx);
        view
    }

    fn settle(&mut self, kept: Option<[f32; 3]>, window: &mut Window, cx: &mut Context<Self>) {
        self.settled = true;
        if let Some(number) = number_of(window) {
            afloat::stay(number);
        }
        let Some((number, spot)) = here(window) else { return self.tell_on_top(cx) };
        let wish = kept.map_or(spot, |[left, top, wide]| Spot { left, top, wide, tall: wide / self.shape });
        let Some(room) = afloat::room(wish.middle()) else { return };
        let one = scale(window);
        let to = float::landing(float::reshaped(wish, self.shape, NARROW * one, room), (0., 0.), room, one);
        if to != spot {
            put(number, to, cx);
        }
    }

    fn tell_on_top(&mut self, cx: &mut Context<Self>) {
        if cfg!(not(target_os = "linux")) || crate::hidden() || device::of(cx).word(ON_TOP_TOLD) == "true" {
            return;
        }
        device::keep(ON_TOP_TOLD, true, cx);
        self.act(|player, cx| player.say_for(ON_TOP, ON_TOP_FOR, cx), cx);
    }

    fn wake(&mut self, cx: &mut Context<Self>) {
        if !self.shown {
            self.shown = true;
            cx.notify();
        }
        self.core.update(cx, |core, _| core.set_lively(true));
        self.hiding = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(SHOWN_FOR).await;
                let hides = |view: &mut Self, cx: &mut Context<Self>| {
                    let hides = view.core.read(cx).status().playing && view.grab.is_none();
                    if hides {
                        view.shown = false;
                        view.core.update(cx, |core, _| core.set_lively(false));
                        cx.notify();
                    }
                    hides
                };
                if view.update(cx, hides).unwrap_or(true) {
                    return;
                }
            }
        });
    }

    fn act(&mut self, run: impl FnOnce(&mut Player, &mut Context<Player>), cx: &mut App) {
        self.player.update(cx, run).ok();
    }

    fn back_from_the_bar(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.upgrade() else { return };
        if player.read(cx).seek.focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
        }
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.leaves = true;
        self.act(|player, cx| player.from_own(true, cx), cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.wake(cx);
        let mut press = super::hands::press_of(event);
        if press.key.chars().count() == 1 {
            press.key = press.key.to_lowercase();
        }
        let on_the_bar = press.key == " "
            && self.player.upgrade().is_some_and(|it| it.read(cx).seek.focus_handle(cx).is_focused(window));
        if matches!(press.key.as_str(), " " | "Enter") && !self.focus.is_focused(window) && !on_the_bar {
            return;
        }
        match press.key.as_str() {
            "Escape" if self.rate.is_some() => return self.core.update(cx, |core, cx| core.rated(cx)),
            "Escape" if !press.command => return self.back(cx),
            _ => {}
        }
        if press.command && self.place_by_key(&press.key, window, cx) {
            return cx.stop_propagation();
        }
        match panels_keymap(cx).hear(&press) {
            Some(Heard::Do(Action::FullScreen)) => return self.back(cx),
            Some(Heard::Do(action)) if reaches(action) => self.act(|player, cx| player.act(action, window, cx), cx),
            Some(Heard::Tenth(tenth)) => self.act(|player, cx| player.tenth(tenth, cx), cx),
            Some(Heard::HoldFast) => self.act(|player, cx| player.fast(true, cx), cx),
            None if !press.command && press.letter() == "w" => return self.back(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn place_by_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((number, spot)) = here(window) else { return false };
        let Some(room) = afloat::room(spot.middle()) else { return false };
        let one = scale(window);
        let sized = |by: f32| float::sized(spot, by * STEP * one, self.shape, NARROW * one, room);
        let to = match key {
            "ArrowLeft" => float::sent(spot, (-1., 0.), room, one),
            "ArrowRight" => float::sent(spot, (1., 0.), room, one),
            "ArrowUp" => float::sent(spot, (0., -1.), room, one),
            "ArrowDown" => float::sent(spot, (0., 1.), room, one),
            "=" | "+" => sized(1.),
            "-" => sized(-1.),
            _ => return false,
        };
        self.glide_to(number, spot, to, window, cx);
        true
    }

    fn pointer_at(position: Point<Pixels>, spot: Spot, window: &Window) -> (f32, f32) {
        let one = scale(window);
        let within = (spot.left + f32::from(position.x) * one, spot.top + f32::from(position.y) * one);
        afloat::pointer().filter(|_| !crate::hidden()).unwrap_or(within)
    }

    fn hold(&mut self, edge: Option<ResizeEdge>, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        self.glide = None;
        if let Some(number) = number_of(window).filter(|_| !crate::hidden()) {
            afloat::take_keys(number);
        }
        let placed = here(window);
        if let (None, Some(edge)) = (placed, edge) {
            return window.start_window_resize(edge);
        }
        let spot = placed.map(|(_, spot)| spot).unwrap_or_default();
        let from = Self::pointer_at(event.position, spot, window);
        self.grab = Some(Grab::new(edge, spot, from, Instant::now()));
        cx.notify();
    }

    fn pull(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.grab.is_some() && event.pressed_button != Some(MouseButton::Left) {
            self.let_go(window, cx);
        }
        let Some(grab) = &mut self.grab else { return };
        let one = scale(window);
        let placed = here(window);
        let at = Self::pointer_at(event.position, placed.map(|(_, spot)| spot).unwrap_or_default(), window);
        let Some(by) = grab.pull(at, Instant::now(), one) else { return };
        let Some((number, now)) = placed else {
            self.grab = None;
            return window.start_window_move();
        };
        let was = grab.spot;
        let to = match grab.edge {
            Some(edge) => {
                let Some(room) = afloat::room(was.middle()) else { return };
                float::stretched(was, edge, by, self.shape, NARROW * one, room)
            }
            None => {
                let Some(room) = afloat::room(at) else { return };
                let (across, down) = ((grab.from.0 - was.left) / was.wide, (grab.from.1 - was.top) / was.tall);
                let (left, top) = (at.0 - across * now.wide, at.1 - down * now.tall);
                float::inside(Spot { left, top, ..now }, room)
            }
        };
        put(number, to, cx);
        cx.notify();
    }

    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(grab) = self.grab.take() else { return false };
        cx.notify();
        if grab.moved
            && grab.edge.is_none()
            && let Some((number, spot)) = here(window)
            && let Some(room) = afloat::room(spot.middle())
        {
            let to = float::landing(spot, grab.speed(Instant::now()), room, scale(window));
            self.glide_to(number, spot, to, window, cx);
        }
        grab.moved
    }

    fn glide_to(&mut self, number: isize, from: Spot, to: Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.glide = None;
        if cx.reduce_motion() {
            return put(number, to, cx);
        }
        if from != to {
            self.glide = Some(Glide { from, to, since: Instant::now() });
            self.slide(window, cx);
        }
    }

    fn slide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(glide) = &self.glide else { return };
        let Some(number) = number_of(window) else { return };
        let part = glide.since.elapsed().as_secs_f32() / GLIDES.as_secs_f32();
        if part >= 1. {
            put(number, glide.to, cx);
            self.glide = None;
            return;
        }
        put(number, float::between(glide.from, glide.to, eased(part)), cx);
        cx.on_next_frame(window, Self::slide);
    }

    fn take_shape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shape) = shape_of(self.core.read(cx)) else { return };
        if (shape - self.shape).abs() < 0.02 || self.grab.is_some() || self.glide.is_some() {
            return;
        }
        self.shape = shape;
        cx.on_next_frame(window, |view, window, cx| {
            let Some((number, spot)) = here(window) else { return };
            let Some(room) = afloat::room(spot.middle()) else { return };
            put(number, float::reshaped(spot, view.shape, NARROW * scale(window), room), cx);
        });
    }

    fn edges(&self, shown: bool, cx: &mut Context<Self>) -> impl Iterator<Item = gpui::AnyElement> + use<> {
        let strips = EDGES.map(|edge| {
            let (across, down) = float::sides(edge);
            let corner = across != 0. && down != 0.;
            let grip = edge == ResizeEdge::BottomRight && shown;
            let long = if grip { GRIP } else { CORNER };
            let name = match (down < 0., down > 0., across < 0., across > 0.) {
                (true, _, true, _) => "own-top-left",
                (true, _, _, true) => "own-top-right",
                (_, true, true, _) => "own-bottom-left",
                (_, true, _, true) => "own-bottom-right",
                (true, ..) => "own-top",
                (_, true, ..) => "own-bottom",
                (_, _, true, _) => "own-left",
                _ => "own-right",
            };
            div()
                .id(name)
                .role(Role::Splitter)
                .aria_label("Size of the window")
                .absolute()
                .occlude()
                .map(|it| match (across, down) {
                    (0., _) => it.left(u(CORNER)).right(u(CORNER)).h(u(SIDE)).cursor_ns_resize(),
                    (_, 0.) => it.top(u(CORNER)).bottom(u(CORNER)).w(u(SIDE)).cursor_ew_resize(),
                    _ if across == down => it.size(u(long)).cursor_nwse_resize(),
                    _ => it.size(u(long)).cursor_nesw_resize(),
                })
                .when(across < 0., |it| it.left_0())
                .when(across > 0., |it| it.right_0())
                .when(down < 0., |it| it.top_0())
                .when(down > 0., |it| it.bottom_0())
                .when(corner && grip, |it| {
                    let mark = div().absolute().right(u(8.)).bottom(u(8.)).size(u(10.));
                    it.child(mark.border_r_2().border_b_2().border_color(glass(0.7)))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        view.hold(Some(edge), event, window, cx);
                    }),
                )
                .test_support()
                .into_any_element()
        });
        strips.into_iter()
    }

    fn act_on(
        &self,
        id: &'static str,
        (sign, name): (&'static str, &'static str),
        run: fn(&mut Player, &mut Context<Player>),
        cx: &Context<Self>,
    ) -> Control {
        control(id, sign, name).on_click(cx.listener(move |view, _, _, cx| {
            view.act(run, cx);
            view.wake(cx);
        }))
    }

    fn buttons(&self, waits: bool, cx: &Context<Self>) -> gpui::AnyElement {
        let core = self.core.read(cx);
        let next = core.facts().next.is_some() && !core.room().guest();
        let play = if core.status().playing { ("pause", "Pause") } else { ("play", "Play") };
        let back = ("rotate-ccw", "Back 5 seconds");
        let forward = ("rotate-cw", "Forward 5 seconds");
        let onward = ("skip-forward", "Next episode");
        let main = self.act_on("own-play", play, |player, cx| player.play_pause(cx), cx).sized(PLAY, 28.);
        div()
            .flex()
            .items_center()
            .gap(u(8.))
            .child(div().size(u(BUTTON)))
            .child(self.act_on("own-jump-back", back, |player, cx| player.step(-JUMP, cx), cx).inside("5"))
            .child(
                div()
                    .relative()
                    .rounded_full()
                    .bg(black().opacity(0.45))
                    .child(main)
                    .when(waits, |it| it.child(div().absolute().inset_0().child(spinner("own-ring", PLAY, white())))),
            )
            .child(self.act_on("own-jump-forward", forward, |player, cx| player.step(JUMP, cx), cx).inside("5"))
            .child(self.act_on("own-next", onward, |player, cx| player.next(By::Button, cx), cx).off(!next))
            .into_any_element()
    }

    fn bottom(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let player = self.player.upgrade()?;
        let wide = f32::from(window.viewport_size().width) / f32::from(window.rem_size()) * 16.;
        let seek = player.read(cx).seek.clone();
        seek.update(cx, |seek, _| seek.scale = if wide < ROOMY { 0.75 } else { 1. });
        let (at, left) = player.update(cx, |player, cx| player.times(cx));
        let (volume, muted) = self.core.read(cx).volume();
        let mute = (volume_icon(volume, muted), if muted { "Unmute" } else { "Mute" });
        let time = |words: String| div().flex_none().small_words().text_color(white()).child(words);
        Some(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(u(BOTTOM))
                .bg(shade(0., 0.8))
                .flex()
                .items_center()
                .gap(u(12.))
                .pl(u(4.))
                .pr(u(GRIP))
                .child(self.act_on("own-mute", mute, |player, cx| player.mute(cx), cx))
                .child(time(at))
                .child(seek)
                .child(time(left))
                .into_any_element(),
        )
    }

    fn top(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let title = self.core.read(cx).facts().title.clone();
        let home = control("own-back", "maximize", "Back to Yoru");
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(u(TOP))
            .bg(shade(180., 0.8))
            .flex()
            .items_center()
            .px(u(4.))
            .child(home.on_click(cx.listener(|view, _, _, cx| view.back(cx))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(u(8.))
                    .flex()
                    .items_center()
                    .child(div().label_words().text_color(white()).truncate().child(title)),
            )
            .child(control("own-close", "x", "Close").on_click(|_, window, _| window.remove_window()))
    }

    fn asks_score(&mut self, cx: &mut Context<Self>) -> bool {
        let asks = self.core.read(cx).end().is_some_and(|ended| ended.rating);
        if !asks {
            self.rate = None;
        } else if self.rate.is_none() {
            self.rate = Some(rate::small(&self.core, cx));
        }
        asks
    }

    fn card(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if let Some(rate) = &self.rate {
            return Some(rate.clone().into_any_element());
        }
        let end = self.player.upgrade().and_then(|player| player.update(cx, |player, cx| player.end_words(cx)));
        let look = look::of(cx).clone();
        if let Some(end) = end {
            let kind = end.kind;
            let by = if kind == End::Asked { STAYED } else { "own window" };
            let play = cx.listener(move |view, _, _, cx| view.act(move |player, cx| player.go_on(kind, cx), cx));
            let close = cx.listener(move |view, _, _, cx| {
                view.act(move |player, cx| player.core.update(cx, |core, cx| core.dismiss(by, cx)), cx);
            });
            return Some(
                div()
                    .id("own-end")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .p(u(12.))
                    .rounded(u(12.))
                    .bg(look.float)
                    .text_color(look.text)
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .child(div().label_words().truncate().child(end.title))
                    .child(div().small_words().text_color(look.muted).truncate().child(end.line))
                    .child(
                        div()
                            .flex()
                            .gap(u(8.))
                            .children(kind.yes().map(|words| button("own-play-next", words).main().on_click(play)))
                            .child(button("own-dismiss", kind.no()).on_click(close)),
                    )
                    .into_any_element(),
            );
        }
        let core = self.core.read(cx);
        if matches!(core.step(), Step::Broken { .. } | Step::Refused(_)) {
            let back = cx.listener(|view, _, _, cx| view.back(cx));
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(u(8.))
                    .label_words()
                    .text_color(white())
                    .child("Playback stopped")
                    .child(button("own-trouble", "Back to Yoru").main().on_click(back))
                    .into_any_element(),
            );
        }
        None
    }

    fn waits(&self, cx: &Context<Self>) -> bool {
        let core = self.core.read(cx);
        core.waits(cx).is_some_and(|(passed, _)| passed >= RING_AFTER) || core.starting(cx).is_some()
    }

    fn corner(&self, wide: f32, above: f32, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let player = self.player.upgrade()?;
        if self.core.read(cx).skip_offered(cx).is_none() && wide < ROOMY {
            return None;
        }
        let corner = player.update(cx, |player, cx| player.corner(cx))?;
        Some(div().absolute().right(u(12.)).bottom(u(above)).child(corner).into_any_element())
    }
}

fn panels_keymap(cx: &App) -> crate::rules::keys::Keymap {
    crate::player::panels::keymap(cx)
}

fn reaches(action: Action) -> bool {
    use Action::*;
    matches!(
        action,
        Play | Back5
            | Forward5
            | Back10
            | Forward10
            | FrameBack
            | FrameForward
            | Skip
            | Next
            | Previous
            | VolumeUp
            | VolumeDown
            | Mute
            | Subtitles
            | SubEarlier
            | SubLater
            | SubBigger
            | SubSmaller
    )
}

impl Render for OwnView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.core.read(cx).attached(window) {
            cx.defer_in(window, |view, window, cx| {
                let shape = view.player.upgrade().map(|player| player.read(cx).shape(cx));
                if shape == Some(Shape::Own) {
                    view.core.update(cx, |core, cx| core.attach(window, cx));
                }
            });
        }
        self.take_shape(window, cx);
        let one = f32::from(window.rem_size()) / 16.;
        let shown = self.shown || !self.core.read(cx).status().playing;
        let moves = self.grab.as_ref().is_some_and(|grab| grab.moved && grab.edge.is_none());
        let view = cx.entity();
        let asks = self.asks_score(cx);
        let card = self.card(cx);
        let carded = card.is_some();
        let (wide, tall) = (window.viewport_size().width, window.viewport_size().height);
        let (wide, tall) = (f32::from(wide) / one, f32::from(tall) / one);
        let bare = asks && tall < TOP + RATE;
        let crowded = carded && tall < TOP + BOTTOM + CARD;
        let waits = !carded && self.waits(cx);
        let middle = match card {
            Some(card) => Some(card),
            None if shown => Some(self.buttons(waits, cx)),
            None => waits.then(|| spinner("own-ring", 40., white()).into_any_element()),
        };
        let bottom = if shown && !crowded { self.bottom(window, cx) } else { None };
        let above = if bottom.is_some() { BOTTOM + 4. } else { 12. };
        let corner = if carded { None } else { self.corner(wide, above, cx) };
        let covered = match corner.is_some() && wide < APART {
            true => above + NOTE,
            false if shown => BOTTOM,
            false => 0.,
        };
        let covered = covered * one;
        self.says.update(cx, |says, cx| {
            says.quiet(carded, cx);
            says.fit(if wide < ROOMY { 0.85 } else { 1. }, if tall < LOW { 1 } else { 2 }, cx);
        });
        let from_top = if shown { TOP } else { 12. };
        let says = div().absolute().top(u(from_top)).left(u(12.)).right(u(12.)).flex().justify_end();
        let says = says.child(self.says.clone());
        let (core, moving) = (self.core.clone(), self.player.clone());
        let notice = self.player.upgrade().and_then(|player| player.read(cx).told_words(cx));
        div()
            .key_context("PlayerWindow")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_key_up(cx.listener(|view, _, _, cx| view.act(|player, cx| player.lets_go(cx), cx)))
            .relative()
            .size_full()
            .bg(black())
            .text_face()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        core.update(cx, |core, cx| {
                            if core.attached(window) {
                                core.lay(bounds, covered, false, window, cx);
                            }
                        });
                    },
                    move |_, _, window, _| {
                        window.on_mouse_event({
                            let (view, moving) = (view.clone(), moving.clone());
                            move |event: &MouseMoveEvent, phase, window, cx| {
                                if phase == DispatchPhase::Capture {
                                    let at = event.position.x;
                                    let held = event.pressed_button == Some(MouseButton::Left);
                                    let _ = moving.update(cx, |player, cx| {
                                        player.seek.update(cx, |seek, cx| match held {
                                            true => seek.drag(at, cx),
                                            false => seek.let_go(cx),
                                        });
                                    });
                                    view.update(cx, |view, cx| view.pull(event, window, cx));
                                }
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                                return;
                            }
                            let _ = moving.update(cx, |player, cx| player.seek.update(cx, |seek, cx| seek.let_go(cx)));
                            let pulled = view.update(cx, |view, cx| {
                                view.back_from_the_bar(window, cx);
                                view.let_go(window, cx)
                            });
                            if pulled {
                                cx.stop_propagation();
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(deferred(
                div()
                    .id("own-picture")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .when(moves, |it| it.cursor_grabbing())
                    .on_mouse_move(cx.listener(|view, _: &MouseMoveEvent, _, cx| view.wake(cx)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, event: &MouseDownEvent, window, cx| view.hold(None, event, window, cx)),
                    )
                    .on_click(cx.listener(|view, event: &gpui::ClickEvent, _, cx| {
                        if !view.core.read(cx).ended() {
                            view.act(|player, cx| player.play_pause(cx), cx);
                        }
                        if event.click_count() == 2 {
                            view.back(cx);
                        }
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(crowded && !bare, |it| it.pt(u(TOP)))
                    .children(bottom)
                    .children(middle)
                    .when(shown && !bare, |it| it.child(self.top(cx)))
                    .children(corner)
                    .child(says)
                    .children(self.edges(shown, cx))
                    .test_support()
                    .children(notice.map(|words| {
                        div().absolute().top(u(TOP)).left_0().right_0().flex().justify_center().child(
                            div()
                                .px(u(12.))
                                .py(u(6.))
                                .rounded_full()
                                .bg(black().opacity(0.7))
                                .small_words()
                                .text_color(white())
                                .child(words),
                        )
                    })),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = [0., 0., 1920., 1040.];

    fn opened(kept: Option<[f32; 3]>, screens: &[Area]) -> (f32, f32, f32) {
        let spot = settled(kept, USUAL, screens);
        (spot.left, spot.top, spot.wide)
    }

    #[test]
    fn it_opens_at_the_lower_right_at_first() {
        assert_eq!(opened(None, &[SCREEN]), (1428., 758., 480.));
        assert_eq!(opened(None, &[]).2, 480.);
    }

    #[test]
    fn it_opens_where_it_was_left_and_whole_on_the_screen() {
        assert_eq!(opened(Some([100., 50., 640.]), &[SCREEN]), (100., 50., 640.));
        assert_eq!(opened(Some([-1000., 50., 640.]), &[SCREEN]), (1268., 668., 640.));
        assert_eq!(opened(Some([1500., 800., 640.]), &[SCREEN]), (1280., 680., 640.));
        let second = [-1920., 0., 1920., 1040.];
        assert_eq!(opened(Some([-1000., 50., 640.]), &[SCREEN, second]), (-1000., 50., 640.));
        assert_eq!(opened(Some([10., 10., 90.]), &[SCREEN]), (10., 10., 320.));
        assert_eq!(opened(Some([10., 10., 9000.]), &[SCREEN]).2.round(), 1849.);
    }
}
