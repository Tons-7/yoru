use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, DispatchPhase, HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Window, canvas, div, px,
};

use crate::parts::touch::{Touch, Toucher};

const STILL: f32 = 8.;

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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Finger {
    #[default]
    Off,
    Waiting(Point<Pixels>),
    Pulls,
    Elsewhere,
}

impl Finger {
    fn moved(self, to: Point<Pixels>) -> Self {
        let Self::Waiting(from) = self else { return self };
        let (across, down) = (f32::from(to.x - from.x).abs(), f32::from(to.y - from.y).abs());
        match across.max(down) {
            far if far < STILL => self,
            _ if across >= down => Self::Pulls,
            _ => Self::Elsewhere,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Puller {
    pointer: Rc<Cell<Pointer>>,
    finger: Rc<Cell<Finger>>,
    place: Rc<Cell<(Pixels, Pixels, Pixels)>>,
    toucher: Toucher,
}

fn part(x: Pixels, left: Pixels, width: Pixels, pad: Pixels) -> f32 {
    let room = (width - pad * 2.).max(px(1.));
    ((x - left - pad) / room).clamp(0., 1.)
}

impl Puller {
    pub fn held(&self) -> bool {
        self.pointer.get() == Pointer::Down
    }

    fn touches<F: Fn(Pull, &mut Window, &mut App) + 'static>(&self, on: Rc<F>) -> impl IntoElement + use<F> {
        let (pointer, finger, place) = (self.pointer.clone(), self.finger.clone(), self.place.clone());
        self.toucher.area(move |touch, window, cx| {
            let at = |x: Pixels| {
                let (left, width, pad) = place.get();
                part(x, left, width, pad)
            };
            match touch {
                Touch::Down(from) => finger.set(Finger::Waiting(from)),
                Touch::Move(to) => {
                    finger.set(finger.get().moved(to));
                    if finger.get() == Finger::Pulls {
                        pointer.set(Pointer::Down);
                        on(Pull::Held(at(to.x)), window, cx);
                    }
                }
                Touch::Up(to) => {
                    pointer.set(Pointer::Away);
                    if matches!(finger.take(), Finger::Waiting(_) | Finger::Pulls) {
                        on(Pull::Held(at(to.x)), window, cx);
                        on(Pull::Done(at(to.x)), window, cx);
                    }
                }
                Touch::Lost => {
                    pointer.set(Pointer::Away);
                    if finger.take() == Finger::Pulls {
                        on(Pull::Away, window, cx);
                    }
                }
            }
        })
    }

    pub fn area<F: Fn(Pull, &mut Window, &mut App) + 'static>(
        &self,
        pad: f32,
        takes_focus: bool,
        on: F,
    ) -> impl IntoElement + use<F> {
        let (state, place, on) = (self.pointer.clone(), self.place.clone(), Rc::new(on));
        let touches = self.touches(on.clone());
        let mouse = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let pad = window.rem_size() * (pad / 16.);
                place.set((bounds.left(), bounds.size.width, pad));
                let at = move |x: Pixels| part(x, bounds.left(), bounds.size.width, pad);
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
        .inset_0();
        div().absolute().inset_0().child(mouse).child(touches)
    }
}

#[cfg(test)]
mod tests {
    use gpui::point;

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

    #[test]
    fn a_finger_that_goes_up_or_down_sets_nothing() {
        let from = Finger::Waiting(point(px(10.), px(10.)));
        let to = |x: f32, y: f32| from.moved(point(px(x), px(y)));
        assert_eq!((to(14., 12.), to(30., 14.), to(12., 30.)), (from, Finger::Pulls, Finger::Elsewhere));
        assert_eq!(to(12., 30.).moved(point(px(90.), px(30.))), Finger::Elsewhere);
        assert_eq!(Finger::Off.moved(point(px(90.), px(30.))), Finger::Off);
    }
}
