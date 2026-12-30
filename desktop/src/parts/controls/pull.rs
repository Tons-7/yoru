use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, DispatchPhase, HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Window,
    canvas, px,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Pull {
    Over(f32),
    Away,
    Held(f32),
    Done(f32),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pointer {
    #[default]
    Away,
    Over,
    Down,
}

#[derive(Clone, Default)]
pub(super) struct Puller(Rc<Cell<Pointer>>);

fn part(x: Pixels, left: Pixels, width: Pixels, pad: Pixels) -> f32 {
    let room = (width - pad * 2.).max(px(1.));
    ((x - left - pad) / room).clamp(0., 1.)
}

impl Puller {
    pub fn held(&self) -> bool {
        self.0.get() == Pointer::Down
    }

    pub fn area<F: Fn(Pull, &mut Window, &mut App) + 'static>(
        &self,
        pad: f32,
        takes_focus: bool,
        on: F,
    ) -> impl IntoElement + use<F> {
        let state = self.0.clone();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let pad = window.rem_size() * (pad / 16.);
                let at = move |x: Pixels| part(x, bounds.left(), bounds.size.width, pad);
                let on = Rc::new(on);
                let id = hitbox.id;
                window.on_mouse_event({
                    let (state, on) = (state.clone(), on.clone());
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble
                            || event.button != MouseButton::Left
                            || !hitbox.is_hovered(window)
                        {
                            return;
                        }
                        if !takes_focus {
                            window.prevent_default();
                        }
                        state.set(Pointer::Down);
                        window.capture_pointer(id);
                        on(Pull::Held(at(event.position.x)), window, cx);
                    }
                });
                window.on_mouse_event({
                    let (state, on) = (state.clone(), on.clone());
                    move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        let place = at(event.position.x);
                        let over = id.is_hovered(window);
                        match state.get() {
                            Pointer::Down if event.pressed_button == Some(MouseButton::Left) => {
                                on(Pull::Held(place), window, cx);
                            }
                            Pointer::Down => {
                                state.set(Pointer::Away);
                                on(Pull::Done(place), window, cx);
                            }
                            _ if over => {
                                state.set(Pointer::Over);
                                on(Pull::Over(place), window, cx);
                            }
                            Pointer::Over => {
                                state.set(Pointer::Away);
                                on(Pull::Away, window, cx);
                            }
                            Pointer::Away => {}
                        }
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && state.get() == Pointer::Down
                    {
                        state.set(Pointer::Over);
                        on(Pull::Done(at(event.position.x)), window, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_a_part_of_the_width_inside_the_pads() {
        let at = |x: f32| part(px(x), px(100.), px(216.), px(8.));
        assert_eq!(at(100.), 0.);
        assert_eq!(at(108.), 0.);
        assert_eq!(at(208.), 0.5);
        assert_eq!(at(400.), 1.);
        assert_eq!(part(px(5.), px(0.), px(0.), px(8.)), 0.);
    }
}
