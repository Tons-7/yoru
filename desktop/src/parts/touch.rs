use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, DispatchPhase, HitboxBehavior, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    ScrollSource, TouchDragEvent, TouchPhase, Window, canvas,
};

const STILL: f32 = 10.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Touch {
    Down(Point<Pixels>),
    Move(Point<Pixels>),
    Up(Point<Pixels>),
    Lost,
}

#[derive(Clone, Default)]
pub struct Toucher(Rc<Cell<bool>>);

impl Toucher {
    pub fn is_held(&self) -> bool {
        self.0.get()
    }

    pub fn area<F: Fn(Touch, &mut Window, &mut App) + 'static>(&self, on: F) -> impl IntoElement + use<F> {
        let held = self.0.clone();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    if event.phase == TouchPhase::Started {
                        if !window.default_prevented() && hitbox.is_hovered(window) {
                            window.prevent_default();
                            cx.stop_propagation();
                            held.set(true);
                            on(Touch::Down(event.position), window, cx);
                        }
                        return;
                    }
                    if !held.get() {
                        return;
                    }
                    cx.stop_propagation();
                    held.set(event.phase == TouchPhase::Moved);
                    let told = match event.phase {
                        TouchPhase::Moved => Touch::Move(event.position),
                        TouchPhase::Ended => Touch::Up(event.position),
                        _ => Touch::Lost,
                    };
                    on(told, window, cx);
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

#[derive(Clone, Default)]
pub struct Stopper(Rc<Cell<Option<f32>>>);

impl Stopper {
    pub fn taps_count<E: InteractiveElement>(&self, bar: E) -> E {
        let moved = self.0.clone();
        bar.on_scroll(move |event, window, cx| {
            if event.source != ScrollSource::Touch {
                return;
            }
            let by = event.delta.pixel_delta(window.line_height());
            let (now, tapped) = after(moved.get(), event.touch_phase, f32::from(by.x).abs() + f32::from(by.y).abs());
            moved.set(now);
            if tapped {
                let position = event.position;
                window.defer(cx, move |window, cx| tap(position, window, cx));
            }
        })
    }
}

fn after(moved: Option<f32>, phase: TouchPhase, by: f32) -> (Option<f32>, bool) {
    let moved = if phase == TouchPhase::Started { Some(0.).filter(|_| by == 0.) } else { moved };
    let moved = moved.map(|moved| moved + by).filter(|moved| *moved < STILL);
    match phase {
        TouchPhase::Started | TouchPhase::Moved => (moved, false),
        TouchPhase::Ended => (None, moved.is_some()),
        TouchPhase::Cancelled => (None, false),
    }
}

fn tap(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let (button, click_count) = (MouseButton::Left, 1);
    let down = MouseDownEvent { button, position, click_count, ..MouseDownEvent::default() };
    let up = MouseUpEvent { button, position, click_count, ..MouseUpEvent::default() };
    window.dispatch_event(PlatformInput::MouseDown(down), cx);
    window.dispatch_event(PlatformInput::MouseUp(up), cx);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::{Context, Instant, TestAppContext, TouchEvent, TouchId, div, point, px};

    use super::*;

    struct Page {
        stopper: Stopper,
        pressed: usize,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let list = div().id("list").size_full().overflow_y_scroll().restrict_scroll_to_axis();
            let list = list.child(div().w_full().h(px(20_000.)));
            let press = cx.listener(|page: &mut Self, _, _, _| page.pressed += 1);
            let item = div().id("item").w(px(100.)).h(px(50.)).on_click(press);
            let bar = div().id("bar").absolute().bottom_0().left_0().w_full().h(px(50.)).block_mouse_except_scroll();
            div().size_full().relative().child(list).child(self.stopper.taps_count(bar).child(item))
        }
    }

    #[gpui::test]
    fn a_tap_on_a_bar_counts_while_the_page_glides(cx: &mut TestAppContext) {
        let (page, cx) = cx.add_window_view(|_, _| Page { stopper: Stopper::default(), pressed: 0 });
        cx.run_until_parked();
        let tall = cx.update(|window, _| window.viewport_size().height);
        let now = Instant::now();
        let bar = point(px(50.), tall - px(25.));
        let mut touch = |id, phase, position, ms: u64| {
            let timestamp = now.checked_sub(Duration::from_millis(900 - ms));
            cx.simulate_event(TouchEvent {
                id: TouchId(id),
                phase,
                position,
                predicted_position: None,
                force: None,
                timestamp,
            });
        };
        let fling = |touch: &mut dyn FnMut(u64, TouchPhase, Point<Pixels>, u64), id, from: u64| {
            let at = |step: u64| point(px(50.), px(400. - 30. * step as f32));
            touch(id, TouchPhase::Started, at(0), from);
            for step in 1..8 {
                touch(id, TouchPhase::Moved, at(step), from + step * 10);
            }
            touch(id, TouchPhase::Ended, at(7), from + 75);
        };
        fling(&mut touch, 1, 0);
        touch(2, TouchPhase::Started, bar, 100);
        touch(2, TouchPhase::Moved, bar + point(px(1.), px(2.)), 120);
        touch(2, TouchPhase::Ended, bar + point(px(1.), px(2.)), 160);
        fling(&mut touch, 3, 200);
        touch(4, TouchPhase::Started, bar, 300);
        touch(4, TouchPhase::Moved, bar - point(px(0.), px(60.)), 400);
        touch(4, TouchPhase::Ended, bar - point(px(0.), px(60.)), 700);
        touch(5, TouchPhase::Started, bar, 800);
        touch(5, TouchPhase::Ended, bar, 850);
        assert_eq!(page.read_with(cx, |page, _| page.pressed), 2);
    }

    #[test]
    fn only_a_still_finger_taps() {
        use TouchPhase::{Cancelled, Ended, Moved, Started};
        let goes = |steps: &[(TouchPhase, f32)]| {
            steps.iter().fold((None, false), |(moved, _), (phase, by)| after(moved, *phase, *by)).1
        };
        assert!(goes(&[(Started, 0.), (Ended, 0.)]));
        assert!(goes(&[(Started, 0.), (Moved, 3.), (Ended, 1.)]));
        assert!(!goes(&[(Started, 0.), (Moved, 30.), (Moved, 0.), (Ended, 0.)]));
        assert!(!goes(&[(Started, 12.), (Ended, 0.)]));
        assert!(!goes(&[(Started, 0.), (Cancelled, 0.)]));
        assert!(!goes(&[(Ended, 0.)]));
    }
}
