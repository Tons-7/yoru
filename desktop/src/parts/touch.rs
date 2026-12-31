use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, DispatchPhase, HitboxBehavior, Pixels, Point, TouchDragEvent, TouchPhase, Window, canvas};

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
