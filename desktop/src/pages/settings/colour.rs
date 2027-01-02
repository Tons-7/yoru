use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Div, Entity, FocusHandle, Focusable, HitboxBehavior, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Role, SharedString, Subscription, Task, Window, canvas, div,
    linear_color_stop, linear_gradient, relative, transparent_black,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::bits::{ear, gone, input, line, small, stack, write};
use super::facts::Ground;
use super::{act, own};
use crate::look::{self, Class, Taste, Words, u};
use crate::parts::button::button;
use crate::parts::controls::field;
use crate::parts::settle::arrives;
use crate::parts::touch::{Touch, Toucher};
use crate::parts::{Space, TARGET, icon, layers, ring, tip};
use crate::rules::theme::{Colour, Hsv, Palette, SWATCHES, Theme, Wallpaper};
use crate::skin;
use crate::state::fetching::PrefsOf;
use crate::state::store;
use crate::system::motion;

const THEME: &str = "display.theme";
const ACCENT: &str = "display.accent";
const REST: Duration = Duration::from_millis(400);

fn worn(cx: &App) -> Taste {
    skin::worn(store::known(&PrefsOf(0), cx).as_deref(), &motion::now(), cx)
}

fn choose(theme: Theme, ground: &Entity<Ground>, window: &mut Window, cx: &mut App) {
    let wallpaper = theme == Theme::Wallpaper;
    if let Err(why) = own::set(own::WALLPAPER, if wallpaper { "1" } else { "" }, cx) {
        return own::blame(THEME, why, cx);
    }
    if !wallpaper {
        act::set(THEME, theme.id(), ground, window, cx);
    }
    if theme == Theme::Custom {
        Picker::open(window, cx);
    }
}

fn saved_accent(cx: &App) -> Option<Colour> {
    Colour::parse(store::known(&PrefsOf(0), cx)?.word(ACCENT))
}

pub struct Themes {
    ground: Entity<Ground>,
    _ear: Subscription,
}

impl Themes {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        Self { ground: ground.clone(), _ear: ear(ground, cx) }
    }
}

impl Render for Themes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let across = if matches!(Space::of(window).class, Class::S | Class::M) { 2 } else { 4 };
        let tight = Space::of(window).content < 440.;
        let value = self.ground.read(cx).entry(THEME, cx).map(|entry| entry.value).unwrap_or_default();
        let (off, accent, taste) = (gone(cx), saved_accent(cx), worn(cx));
        let now = if taste.theme == Theme::Wallpaper { taste.theme } else { Theme::of(&value) };
        let wallpaper = motion::now().wallpaper.map(Wallpaper::of);
        let tiles: Vec<_> = Theme::ALL
            .into_iter()
            .chain(wallpaper.map(|_| Theme::Wallpaper))
            .map(|theme| {
                let (on, ground, ring) = (theme == now, self.ground.clone(), ring(&look));
                let off = off.clone().filter(|_| theme != Theme::Wallpaper);
                let own = wallpaper.filter(|_| theme == Theme::Wallpaper);
                let unset = theme == Theme::Custom && accent.is_none();
                let over = look.edge;
                div()
                    .id(SharedString::from(format!("theme-{}", theme.id())))
                    .role(Role::RadioButton)
                    .aria_label(theme.name())
                    .aria_toggled(on.into())
                    .tab_index(0)
                    .min_w_0()
                    .min_h(u(64.))
                    .px(u(12.))
                    .flex()
                    .map(|all| match tight {
                        true => all.flex_col().items_start().py(u(12.)).gap(u(8.)),
                        false => all.items_center().gap(u(12.)),
                    })
                    .rounded(u(12.))
                    .border_1()
                    .border_color(if on { look.accent_text } else { look.line })
                    .when(on, |all| all.bg(look.tint))
                    .focus_visible(move |all| all.shadow(ring))
                    .when_some(off.clone(), |all, why| all.opacity(0.4).aria_disabled(true).tooltip(tip(why)))
                    .when(off.is_none(), |all| {
                        all.cursor_pointer()
                            .hover(move |all| all.border_color(over))
                            .on_click(move |_, window, cx| choose(theme, &ground, window, cx))
                    })
                    .child(
                        match own {
                            Some(own) => sample(&Palette::matched(&own, taste.pure_black, taste.strong)),
                            None if unset => sample_box().child(rainbow()),
                            None => sample(&Palette::of(theme, accent, taste.pure_black, taste.strong)),
                        }
                        .when(on && across == 2, |all| {
                            let sign = icon("check").size(u(20.)).text_color(gpui::white());
                            let shade = div().absolute().inset_0().bg(gpui::black().opacity(0.45));
                            all.child(shade.flex().items_center().justify_center().child(sign))
                        }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .when(!tight, |name| name.flex_1())
                            .label_words()
                            .text_color(look.text)
                            .child(theme.name()),
                    )
                    .when(on && across != 2, |all| {
                        all.child(icon("check").size(u(16.)).flex_none().text_color(look.accent_text))
                    })
                    .test_support()
            })
            .collect();
        let shown = arrives("change-here", now == Theme::Custom, window, cx);
        let change = (shown > 0. || now == Theme::Custom).then(|| {
            let change = button("theme-change", "Change colour").plain().icon("pencil").off(off);
            div().flex().items_center().opacity(shown).child(change.on_click(|_, window, cx| Picker::open(window, cx)))
        });
        div()
            .id("themes")
            .role(Role::RadioGroup)
            .aria_label("Theme")
            .w_full()
            .grid()
            .grid_cols(across)
            .gap(u(8.))
            .children(tiles)
            .children(change)
            .when(now == Theme::Wallpaper, |all| {
                all.child(
                    div().col_span_full().child(small("Only on this device. Your other devices keep theirs.", cx)),
                )
            })
    }
}

fn sample_box() -> Div {
    let line = gpui::white().opacity(0.12);
    div().relative().flex_none().w(u(56.)).h(u(40.)).rounded(u(8.)).overflow_hidden().border_1().border_color(line)
}

fn sample(palette: &Palette) -> Div {
    let accent = Hsla::from(palette.accent_500);
    let light = linear_gradient(
        180.,
        linear_color_stop(accent.opacity(0.4 * f32::from(palette.glow > 0.)), 0.),
        linear_color_stop(accent.opacity(0.), 1.),
    );
    let block = |colour: Colour| div().h(u(12.)).rounded(u(3.)).bg(Hsla::from(colour));
    sample_box()
        .bg(Hsla::from(palette.base_950))
        .child(div().absolute().left_0().right_0().top_0().h(u(24.)).bg(light))
        .child(
            div()
                .absolute()
                .left(u(6.))
                .right(u(6.))
                .bottom(u(6.))
                .flex()
                .gap(u(4.))
                .child(block(palette.base_700).flex_1())
                .child(block(palette.accent_500).w(u(14.))),
        )
}

fn pure(hue: f64) -> Hsla {
    Hsv { hue, strength: 1., brightness: 1. }.colour().into()
}

fn rainbow() -> impl IntoElement {
    let part = |at: usize| {
        let stop = |at: usize, place: f32| linear_color_stop(pure(at as f64 * 60. % 360.), place);
        div().flex_1().h_full().bg(linear_gradient(90., stop(at, 0.), stop(at + 1, 1.)))
    };
    div().size_full().flex().children((0..6).map(part))
}

pub struct Picker {
    hsv: Hsv,
    accent: Colour,
    unsaved: bool,
    wait: Option<Task<()>>,
    hex: Entity<InputState>,
    shade: FocusHandle,
    hue: FocusHandle,
    pulled: [Rc<Cell<bool>>; 2],
    spots: [Rc<Cell<Bounds<Pixels>>>; 2],
    touchers: [Toucher; 2],
    _typing: Subscription,
}

impl Focusable for Picker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.shade.clone()
    }
}

fn arrows(event: &KeyDownEvent) -> Option<(f64, f64)> {
    let by = if event.keystroke.modifiers.shift { 0.1 } else { 0.01 };
    match event.keystroke.key.as_str() {
        "left" => Some((-by, 0.)),
        "right" => Some((by, 0.)),
        "up" => Some((0., by)),
        "down" => Some((0., -by)),
        _ => None,
    }
}

fn shaded(hsv: Hsv, across: f64, up: f64) -> Hsv {
    let part = |value: f64| value.clamp(0., 1.);
    Hsv { strength: part(hsv.strength + across), brightness: part(hsv.brightness + up), ..hsv }
}

impl Picker {
    pub fn open(window: &mut Window, cx: &mut App) {
        let accent = saved_accent(cx).unwrap_or_else(|| Theme::default().accent());
        let view = cx.new(|cx| {
            let hex = input("#2C6FDC", accent.hex().to_uppercase(), window, cx);
            let typing = cx.subscribe_in(&hex, window, |picker: &mut Self, _, event, window, cx| match event {
                InputEvent::Change => picker.typed(false, window, cx),
                InputEvent::Blur | InputEvent::PressEnter { .. } => picker.typed(true, window, cx),
                InputEvent::Focus => {}
            });
            cx.on_release(|picker: &mut Self, cx| picker.save(cx)).detach();
            Self {
                hsv: accent.into(),
                accent,
                unsaved: false,
                wait: None,
                hex,
                shade: cx.focus_handle(),
                hue: cx.focus_handle(),
                pulled: Default::default(),
                spots: Default::default(),
                touchers: Default::default(),
                _typing: typing,
            }
        });
        layers::dialog("Custom colour", view, 392., window, cx);
    }

    fn typed(&mut self, done: bool, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.hex.read(cx).value();
        let colour = Colour::typed(&words, done);
        if let Some(colour) = colour.filter(|colour| *colour != self.accent) {
            self.turn(self.hsv.moved_to(colour), colour, done, cx);
        }
        if done {
            write(&self.hex, self.accent.hex().to_uppercase(), window, cx);
        }
    }

    fn turn(&mut self, hsv: Hsv, accent: Colour, done: bool, cx: &mut Context<Self>) {
        self.hsv = hsv;
        if accent != self.accent {
            (self.accent, self.unsaved) = (accent, true);
            let taste = Taste { theme: Theme::Custom, accent: Some(accent), ..worn(cx) };
            cx.defer(move |cx| look::apply(taste, cx));
        }
        cx.notify();
        if done {
            return self.save(cx);
        }
        let rest = cx.background_executor().timer(REST);
        self.wait = Some(cx.spawn(async move |picker, cx| {
            rest.await;
            let _ = picker.update(cx, |picker, cx| picker.save(cx));
        }));
    }

    fn save(&mut self, cx: &mut App) {
        self.wait = None;
        if std::mem::take(&mut self.unsaved) {
            act::save_pref(THEME, ACCENT, &self.accent.hex(), cx);
        }
    }

    fn move_to(&mut self, hsv: Hsv, done: bool, window: &mut Window, cx: &mut Context<Self>) {
        let accent = hsv.colour();
        self.turn(hsv, accent, done, cx);
        write(&self.hex, accent.hex().to_uppercase(), window, cx);
    }

    fn area(&self, which: usize, cx: &mut Context<Self>, on: fn(Hsv, f64, f64) -> Hsv) -> impl IntoElement + use<> {
        let (held, view) = (self.pulled[which].clone(), cx.entity());
        let (spot, touched) = (self.spots[which].clone(), cx.entity());
        let touches = self.touchers[which].area({
            let spot = spot.clone();
            move |touch, window, cx| {
                let (at, done) = match touch {
                    Touch::Down(at) | Touch::Move(at) => (at, false),
                    Touch::Up(at) => (at, true),
                    Touch::Lost => return touched.update(cx, |picker, cx| picker.save(cx)),
                };
                let (x, y) = parts(spot.get(), at);
                touched.update(cx, |picker, cx| picker.move_to(on(picker.hsv, x, y), done, window, cx));
            }
        });
        let mouse = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds: Bounds<Pixels>, hitbox, window, _| {
                let id = hitbox.id;
                spot.set(bounds);
                let go = {
                    let view = view.clone();
                    move |at, done, window: &mut Window, cx: &mut App| {
                        let (x, y) = parts(bounds, at);
                        view.update(cx, |picker, cx| picker.move_to(on(picker.hsv, x, y), done, window, cx));
                    }
                };
                window.on_mouse_event({
                    let (held, go) = (held.clone(), go.clone());
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase.bubble() && event.button == MouseButton::Left && hitbox.is_hovered(window) {
                            held.set(true);
                            window.capture_pointer(id);
                            go(event.position, false, window, cx);
                        }
                    }
                });
                window.on_mouse_event({
                    let (held, go) = (held.clone(), go.clone());
                    move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase.bubble() && held.get() {
                            let done = event.pressed_button != Some(MouseButton::Left);
                            held.set(!done);
                            go(event.position, done, window, cx);
                        }
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase.bubble() && held.replace(false) {
                        go(event.position, true, window, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        div().absolute().inset_0().child(mouse).child(touches)
    }
}

fn parts(bounds: Bounds<Pixels>, at: gpui::Point<Pixels>) -> (f64, f64) {
    let part = |at: Pixels, from: Pixels, whole: Pixels| {
        f64::from(f32::from(at - from) / f32::from(whole).max(1.)).clamp(0., 1.)
    };
    (part(at.x, bounds.left(), bounds.size.width), part(at.y, bounds.top(), bounds.size.height))
}

fn handle(size: f32, colour: Hsla) -> gpui::Div {
    div()
        .absolute()
        .size(u(size))
        .ml(u(-size / 2.))
        .rounded_full()
        .border_2()
        .border_color(gpui::white())
        .bg(colour)
        .shadow_md()
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let Hsv { hue, strength, brightness } = self.hsv;
        let (across, down) = (strength as f32, 1. - brightness as f32);
        let accent = Hsla::from(self.accent);
        let shade_words = format!("{}% colour, {}% brightness", (strength * 100.).round(), (brightness * 100.).round());
        let hue_words = format!("{}, {} degrees", self.hsv.hue_name(), hue.round());
        let swatches: Vec<_> = SWATCHES
            .iter()
            .map(|(name, colour)| {
                let (on, colour, ring) = (*colour == self.accent, *colour, ring(&look));
                div()
                    .id(SharedString::from(format!("swatch-{name}")))
                    .role(Role::Button)
                    .aria_label(*name)
                    .aria_toggled(on.into())
                    .tab_index(0)
                    .size(u(TARGET))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .focus_visible(move |all| all.shadow(ring))
                    .tooltip(tip(*name))
                    .on_click(cx.listener(move |picker, _, window, cx| {
                        let hsv = picker.hsv.moved_to(colour);
                        picker.turn(hsv, colour, true, cx);
                        write(&picker.hex, colour.hex().to_uppercase(), window, cx);
                    }))
                    .child(
                        div()
                            .size(u(36.))
                            .rounded_full()
                            .border_2()
                            .border_color(if on { look.text } else { transparent_black() })
                            .p(u(2.))
                            .child(div().size_full().rounded_full().bg(Hsla::from(colour))),
                    )
                    .test_support()
            })
            .collect();
        let white = linear_gradient(
            90.,
            linear_color_stop(gpui::white(), 0.),
            linear_color_stop(gpui::white().opacity(0.), 1.),
        );
        let black =
            linear_gradient(0., linear_color_stop(gpui::black(), 0.), linear_color_stop(gpui::black().opacity(0.), 1.));
        let (shade_ring, hue_ring) = (ring(&look), ring(&look));
        let shade = div()
            .id("shade")
            .role(Role::Slider)
            .aria_label(format!("Shade, {shade_words}"))
            .aria_numeric_value((brightness * 100.).round())
            .test_support()
            .track_focus(&self.shade)
            .tab_index(0)
            .relative()
            .w_full()
            .h(u(168.))
            .rounded(u(12.))
            .bg(pure(hue))
            .cursor_crosshair()
            .focus_visible(move |all| all.shadow(shade_ring))
            .on_key_down(cx.listener(|picker, event: &KeyDownEvent, window, cx| {
                if let Some((x, y)) = arrows(event) {
                    cx.stop_propagation();
                    picker.move_to(shaded(picker.hsv, x, y), false, window, cx);
                }
            }))
            .child(div().absolute().inset_0().rounded(u(12.)).bg(white))
            .child(div().absolute().inset_0().rounded(u(12.)).bg(black))
            .child(self.area(0, cx, |hsv, x, y| Hsv { strength: x, brightness: 1. - y, ..hsv }))
            .child(handle(20., accent).mt(u(-10.)).left(relative(across)).top(relative(down)));
        let hue_bar = div()
            .id("hue")
            .role(Role::Slider)
            .aria_label(format!("Hue, {hue_words}"))
            .aria_numeric_value(hue.round())
            .test_support()
            .track_focus(&self.hue)
            .tab_index(0)
            .relative()
            .w_full()
            .h(u(TARGET))
            .flex()
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .focus_visible(move |all| all.shadow(hue_ring))
            .on_key_down(cx.listener(|picker, event: &KeyDownEvent, window, cx| {
                if let Some((x, y)) = arrows(event) {
                    cx.stop_propagation();
                    picker.move_to(picker.hsv.turned(x + y), false, window, cx);
                }
            }))
            .child(div().w_full().h(u(12.)).rounded_full().overflow_hidden().child(rainbow()))
            .child(self.area(1, cx, |hsv, x, _| Hsv { hue: (x * 360.).min(359.9), ..hsv }))
            .child(handle(24., pure(hue)).top(u(10.)).left(relative(hue as f32 / 360.)));
        stack()
            .gap(u(12.))
            .child(
                div()
                    .id("swatches")
                    .role(Role::Group)
                    .aria_label("Ready-made colours")
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(u(8.))
                    .children(swatches),
            )
            .child(shade)
            .child(hue_bar)
            .child(
                line()
                    .items_end()
                    .child(
                        div().flex_none().size(u(TARGET)).rounded(u(12.)).border_1().border_color(look.line).bg(accent),
                    )
                    .child(field("hex", &self.hex, "Hex").width(130.))
                    .child(div().flex_1())
                    .child(button("done", "Done").main().on_click(cx.listener(|picker, _, window, cx| {
                        picker.save(cx);
                        window.defer(cx, |window, cx| {
                            layers::close(window, cx);
                        });
                    }))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shade_stays_inside_the_square() {
        let hsv = Hsv { hue: 200., strength: 0.95, brightness: 0.05 };
        let next = shaded(hsv, 0.1, -0.1);
        assert_eq!((next.hue, next.strength, next.brightness), (200., 1., 0.));
        let back = shaded(next, -0.1, 0.1);
        assert!((back.strength - 0.9).abs() < 1e-9 && (back.brightness - 0.1).abs() < 1e-9);
    }
}
