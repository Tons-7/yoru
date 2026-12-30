use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Role, Subscription, Task, WeakEntity, Window, WindowBounds, WindowControlArea, WindowKind,
    WindowOptions, black, canvas, deferred, div, point, px, size, white,
};

use super::Player;
use super::bits::{control, glass, shade};
use super::core::{Core, RING_AFTER, Step};
use super::device;
use super::ending::STAYED;
use super::small::End;
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::{button, spinner};
use crate::rules::keys::Action;
use crate::rules::watching::By;
use crate::state::tabs::Shape;

const WIDTH: f32 = 480.;
const NARROW: f32 = 320.;
const WIDEST: f32 = 1920.;
const EDGE: f32 = 32.;
const SHOWN_FOR: Duration = Duration::from_millis(2600);
const TOP: f32 = 52.;
const BOTTOM: f32 = 64.;

type Area = [f32; 4];

pub fn tall(wide: f32) -> f32 {
    (wide * 9. / 16.).round()
}

pub fn settled(kept: Option<[f32; 3]>, screens: &[Area]) -> (f32, f32, f32) {
    let first = screens.first().copied().unwrap_or([0., 0., 1920., 1080.]);
    let wide = kept.map_or(WIDTH, |[.., wide]| wide.clamp(NARROW, WIDEST));
    let fits = |[left, top, width, height]: &Area, x: f32, y: f32| {
        x >= *left && y >= *top && x + wide <= left + width && y + tall(wide) <= top + height
    };
    if let Some([x, y, _]) = kept
        && screens.iter().any(|screen| fits(screen, x, y))
    {
        return (x, y, wide);
    }
    let [left, top, width, height] = first;
    let wide = wide.min(width.max(NARROW));
    (left + width - wide - EDGE, top + height - tall(wide) - EDGE, wide)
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
    grip: Option<(f32, f32)>,
    leaves: bool,
    _seen: [Subscription; 3],
}

impl Player {
    pub fn own_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shape(cx) == Shape::Own {
            return self.from_own(true, cx);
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
        let (left, top, wide) = settled(device::of(cx).own_window(), &screens);
        let bounds = Bounds::new(point(px(left), px(top)), size(px(wide), px(tall(wide))));
        let hidden = crate::hidden();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(NARROW), px(tall(NARROW)))),
            titlebar: None,
            kind: WindowKind::PopUp,
            is_resizable: false,
            is_minimizable: false,
            show: !hidden,
            focus: !hidden,
            ..WindowOptions::default()
        };
        let (player, core) = (cx.weak_entity(), self.core.clone());
        let opening =
            gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| OwnView::new(player, core, window, cx)));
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
                main.update(cx, |_, window, _| window.activate_window()).ok();
            });
        }
    }
}

impl OwnView {
    fn new(player: WeakEntity<Player>, core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        window.set_window_title("Yoru");
        let seen = cx.observe(&core, |_, _, cx| cx.notify());
        let moved = cx.observe_window_bounds(window, |_, window, cx| {
            let bounds = window.bounds();
            let kept = [bounds.origin.x, bounds.origin.y, bounds.size.width].map(f32::from);
            if !crate::hidden() {
                device::keep_own_window(kept, cx);
            }
        });
        let gone = match player.upgrade() {
            Some(player) => cx.observe_release_in(&player, window, |_, _, window, _| window.remove_window()),
            None => cx.on_release(|_, _| {}),
        };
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
            grip: None,
            leaves: false,
            _seen: [seen, moved, gone],
        };
        view.wake(cx);
        view
    }

    fn wake(&mut self, cx: &mut Context<Self>) {
        if !self.shown {
            self.shown = true;
            cx.notify();
        }
        self.hiding = cx.spawn(async move |view, cx| {
            cx.background_executor().timer(SHOWN_FOR).await;
            view.update(cx, |view, cx| {
                if view.core.read(cx).status().playing && view.grip.is_none() {
                    view.shown = false;
                    cx.notify();
                }
            })
            .ok();
        });
    }

    fn act(&mut self, run: impl FnOnce(&mut Player, &mut Context<Player>), cx: &mut App) {
        self.player.update(cx, run).ok();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.leaves = true;
        self.act(|player, cx| player.from_own(true, cx), cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.wake(cx);
        let press = super::hands::press_of(event);
        if matches!(press.key.as_str(), " " | "Enter") && !self.focus.is_focused(window) {
            return;
        }
        match press.key.as_str() {
            "Escape" | "w" | "f" if !press.command => return self.back(cx),
            _ => {}
        }
        if let Some(crate::rules::keys::Heard::Do(action)) = panels_keymap(cx).hear(&press)
            && reaches(action)
        {
            self.player.update(cx, |player, cx| player.act(action, window, cx)).ok();
            cx.stop_propagation();
        }
    }

    fn pull(&mut self, event: &MouseMoveEvent, window: &mut Window) {
        let Some((from, wide)) = self.grip else { return };
        let wide = (wide + f32::from(event.position.x) - from).clamp(NARROW, WIDEST);
        window.resize(size(px(wide), px(tall(wide))));
    }

    fn controls(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let core = self.core.read(cx);
        let playing = core.status().playing;
        let next = core.facts().next.is_some() && !core.room().guest();
        let title = core.facts().title.clone();
        let (sign, name) = if playing { ("pause", "Pause") } else { ("play", "Play") };
        type Run = fn(&mut Player, &mut Context<Player>);
        let act = |id: &'static str, sign: &'static str, name: &'static str, run: Run| {
            control(id, sign, name).on_click(cx.listener(move |view, _, _, cx| {
                view.act(run, cx);
                view.wake(cx);
            }))
        };
        let back = act("own-back-ten", "rotate-ccw", "Back 10 seconds", |player, cx| player.step(-10., cx));
        let forward = act("own-forward-ten", "rotate-cw", "Forward 10 seconds", |player, cx| player.step(10., cx));
        let onward = act("own-next", "skip-forward", "Next episode", |player, cx| player.next(By::Button, cx));
        let home = control("own-back", "maximize", "Back to Yoru");
        let top = div()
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
                    .id("own-drag")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(u(8.))
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().label_words().text_color(white()).truncate().child(title)),
            )
            .child(control("own-close", "x", "Close").on_click(|_, window, _| window.remove_window()));
        let bottom = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(u(BOTTOM))
            .bg(shade(0., 0.8))
            .flex()
            .items_center()
            .justify_center()
            .gap(u(4.))
            .child(back.inside("10"))
            .child(act("own-play", sign, name, |player, cx| player.play_pause(cx)))
            .child(forward.inside("10"))
            .child(onward.off(!next))
            .child(
                div()
                    .id("own-grip")
                    .role(Role::Splitter)
                    .aria_label("Size of the window")
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(u(44.))
                    .cursor_nwse_resize()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            view.grip = Some((event.position.x.into(), window.viewport_size().width.into()));
                        }),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(u(8.))
                            .bottom(u(8.))
                            .size(u(10.))
                            .border_r_2()
                            .border_b_2()
                            .border_color(glass(0.7)),
                    ),
            );
        div().absolute().inset_0().child(top).child(bottom)
    }

    fn middle(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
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
        let waits = core.waits(cx).is_some_and(|(passed, _)| passed >= RING_AFTER) || core.starting(cx).is_some();
        waits.then(|| spinner("own-ring", 40., white()).into_any_element())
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
        let one = f32::from(window.rem_size()) / 16.;
        let shown = self.shown || !self.core.read(cx).status().playing;
        let covered = if shown { BOTTOM * one } else { 0. };
        let core = self.core.clone();
        let notice = self.player.upgrade().and_then(|player| player.read(cx).told_words(cx));
        div()
            .key_context("PlayerWindow")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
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
                    |_, _, _, _| {},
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
                    .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, window, cx| {
                        view.pull(event, window);
                        view.wake(cx);
                    }))
                    .capture_any_mouse_up(cx.listener(|view, _, _, _| view.grip = None))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|view, _, _, _| view.grip = None))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(|view, event: &gpui::ClickEvent, _, cx| {
                        if event.click_count() == 2 {
                            view.back(cx);
                        } else {
                            view.act(|player, cx| player.play_pause(cx), cx);
                        }
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(self.middle(cx))
                    .when(shown, |it| it.child(self.controls(cx)))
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

    #[test]
    fn it_opens_at_the_lower_right_at_first() {
        assert_eq!(settled(None, &[SCREEN]), (1408., 738., 480.));
        assert_eq!(settled(None, &[]).2, 480.);
    }

    #[test]
    fn it_opens_where_it_was_left_only_while_that_is_on_a_screen() {
        assert_eq!(settled(Some([100., 50., 640.]), &[SCREEN]), (100., 50., 640.));
        assert_eq!(settled(Some([-1000., 50., 640.]), &[SCREEN]), (1248., 648., 640.));
        let second = [-1920., 0., 1920., 1040.];
        assert_eq!(settled(Some([-1000., 50., 640.]), &[SCREEN, second]), (-1000., 50., 640.));
        assert_eq!(settled(Some([10., 10., 90.]), &[SCREEN]), (10., 10., 320.));
    }

    #[test]
    fn it_keeps_the_shape_of_a_screen() {
        assert_eq!((tall(480.), tall(320.)), (270., 180.));
    }
}
