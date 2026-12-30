use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Background, Bounds, ClickEvent, ElementId, FocusHandle, Hsla, Pixels, Role, SharedString, Stateful, Window,
    black, canvas, div, hsla, linear_color_stop, linear_gradient, white,
};
use gpui_kit::TestSupportExt as _;

use crate::look::{self, Words, u};
use crate::parts::{icon, ring, tip};

pub const BUTTON: f32 = 44.;
pub const ICON: f32 = 24.;

type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Control {
    id: ElementId,
    name: SharedString,
    tip: SharedString,
    icon: &'static str,
    inside: Option<&'static str>,
    words: Option<SharedString>,
    size: f32,
    glyph: f32,
    scale: f32,
    on: Option<bool>,
    opens: Option<bool>,
    off: bool,
    focus: Option<FocusHandle>,
    click: Option<Click>,
}

pub fn control(id: impl Into<ElementId>, icon: &'static str, name: impl Into<SharedString>) -> Control {
    let name = name.into();
    Control {
        id: id.into(),
        tip: name.clone(),
        name,
        icon,
        inside: None,
        words: None,
        size: BUTTON,
        glyph: ICON,
        scale: 1.,
        on: None,
        opens: None,
        off: false,
        focus: None,
        click: None,
    }
}

impl Control {
    pub fn inside(self, inside: &'static str) -> Self {
        Self { inside: Some(inside), ..self }
    }

    pub fn words(self, words: Option<SharedString>) -> Self {
        Self { words, ..self }
    }

    pub fn sized(self, size: f32, glyph: f32) -> Self {
        Self { size, glyph, ..self }
    }

    pub fn scale(self, scale: f32) -> Self {
        Self { scale, ..self }
    }

    pub fn on(self, on: bool) -> Self {
        Self { on: Some(on), ..self }
    }

    pub fn opens(self, open: bool) -> Self {
        Self { opens: Some(open), ..self }
    }

    pub fn off(self, off: bool) -> Self {
        Self { off, ..self }
    }

    pub fn tip(self, words: impl Into<SharedString>) -> Self {
        Self { tip: words.into(), ..self }
    }

    pub fn focus(self, focus: &FocusHandle) -> Self {
        Self { focus: Some(focus.clone()), ..self }
    }

    pub fn on_click(self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { click: Some(Rc::new(click)), ..self }
    }
}

impl RenderOnce for Control {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx);
        let (ring, plain) = (ring(look), look.plain);
        let lit = self.on == Some(true) || self.opens == Some(true);
        let ink = if lit { look.accent_text } else { white() };
        let (size, glyph) = (self.size * self.scale, self.glyph * self.scale);
        let worded = self.words.is_some();
        let sign = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .child(icon(self.icon).size(u(glyph)).text_color(ink))
            .children(self.inside.map(|inside| {
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .pt(u(1.))
                    .text_size(u(9. * self.scale))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(ink)
                    .child(inside)
            }));
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.name)
            .when_some(self.opens, |it, open| it.aria_expanded(open))
            .when_some(self.focus, |it, focus| it.track_focus(&focus.tab_stop(true)))
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(u(8. * self.scale))
            .h(u(size))
            .map(|it| if worded { it.px(u(12. * self.scale)).rounded(u(12.)) } else { it.w(u(size)).rounded_full() })
            .label_words()
            .text_color(ink)
            .whitespace_nowrap()
            .when(lit, |it| it.bg(glass(0.14)))
            .focus_visible(move |it| it.shadow(ring))
            .when(self.off, |it| it.opacity(0.4).aria_disabled(true))
            .when(!self.off, |it| it.cursor_pointer().hover(move |it| if plain { it } else { it.bg(glass(0.16)) }))
            .tooltip(tip(self.tip))
            .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .when_some(self.click.filter(|_| !self.off), |it, click| {
                it.on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    click(event, window, cx);
                })
            })
            .child(sign)
            .children(self.words)
            .test_support()
    }
}

pub fn glass(strength: f32) -> Hsla {
    hsla(0., 0., 1., strength)
}

pub fn shade(angle: f32, strength: f32) -> Background {
    let stop = |strength: f32, at: f32| linear_color_stop(black().opacity(strength), at);
    linear_gradient(angle, stop(strength, 0.), stop(0., 1.))
}

pub fn part_at(x: f32, left: f32, width: f32) -> f64 {
    if width <= 0. { 0. } else { f64::from(((x - left) / width).clamp(0., 1.)) }
}

pub fn along(bounds: Bounds<Pixels>, x: Pixels) -> f64 {
    part_at(x.into(), bounds.origin.x.into(), bounds.size.width.into())
}

pub type Spot = Rc<Cell<Bounds<Pixels>>>;

pub fn measure(spot: &Spot) -> impl IntoElement + use<> {
    let spot = spot.clone();
    canvas(move |bounds, _, _| spot.set(bounds), |_, _, _, _| {}).absolute().inset_0()
}

pub fn quiet(id: impl Into<ElementId>) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .occlude()
        .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
}

pub fn left_words(seconds: f64, length: f64) -> String {
    format!("-{}", crate::rules::library::clock_time(length.floor() - seconds.floor()))
}

pub fn volume_icon(volume: f32, muted: bool) -> &'static str {
    match volume {
        _ if muted => "volume-x",
        0. => "volume-x",
        low if low < 0.5 => "volume-1",
        _ => "volume-2",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_on_a_bar_finds_its_place() {
        assert_eq!(part_at(150., 100., 200.), 0.25);
        assert_eq!(part_at(50., 100., 200.), 0.);
        assert_eq!(part_at(900., 100., 200.), 1.);
        assert_eq!(part_at(10., 0., 0.), 0.);
    }

    #[test]
    fn the_time_left_never_goes_below_nothing() {
        assert_eq!(left_words(60., 125.), "-1:05");
        assert_eq!(left_words(130., 125.), "-0:00");
    }

    #[test]
    fn the_time_played_and_the_time_left_add_up() {
        assert_eq!(left_words(39.4, 40.02), "-0:01");
        assert_eq!(left_words(40.02, 40.02), "-0:00");
        assert_eq!(left_words(0.6, 1440.), "-24:00");
    }

    #[test]
    fn every_icon_the_player_asks_for_is_there() {
        let files = [
            include_str!("bars.rs"),
            include_str!("ending.rs"),
            include_str!("over.rs"),
            include_str!("own.rs"),
            include_str!("small.rs"),
        ];
        let named = |line: &str, from: &str| {
            let rest = line.split_once(from)?.1;
            rest.split_once('"').map(|(name, _)| name.to_string())
        };
        for line in files.iter().flat_map(|file| file.lines()) {
            let second = line.split_once("control(\"").and_then(|(_, rest)| named(rest, ", \""));
            let names = [named(line, "icon(\""), second].into_iter().flatten();
            for name in names.filter(|name| name.starts_with(|first: char| first.is_ascii_lowercase())) {
                assert!(crate::assets::has_icon(&name), "no icon called {name}");
            }
        }
    }

    #[test]
    fn the_speaker_shows_how_loud_it_is() {
        assert_eq!(volume_icon(1., true), "volume-x");
        assert_eq!(volume_icon(0., false), "volume-x");
        assert_eq!(volume_icon(0.3, false), "volume-1");
        assert_eq!(volume_icon(0.8, false), "volume-2");
    }
}
