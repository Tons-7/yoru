use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, App, ClickEvent, ElementId, FocusHandle, Hsla, Role, SharedString, Transformation,
    Window, black, div, percentage, transparent_black, white,
};

use gpui_kit::TestSupportExt as _;

use super::{TARGET, icon, on_phone, ring, ring_inside, tip};
use crate::look::{self, Words, u};

const TURN: Duration = Duration::from_millis(900);
pub const TIGHT: f32 = 32.;

type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Usual,
    Main,
    Plain,
    Backed,
    Dark,
    Red,
    FullRed,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    words: Option<SharedString>,
    name: SharedString,
    icon: Option<&'static str>,
    after: Option<&'static str>,
    key: Option<SharedString>,
    kind: Kind,
    height: f32,
    wide: bool,
    pill: bool,
    on: bool,
    busy: bool,
    off: Option<SharedString>,
    tip: Option<SharedString>,
    says: Option<SharedString>,
    opens: Option<bool>,
    focus: Option<FocusHandle>,
    click: Option<Click>,
}

pub fn button(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Button {
    let words = words.into();
    Button { words: Some(words.clone()), ..bare(id.into(), words) }
}

pub fn icon_button(id: impl Into<ElementId>, icon: &'static str, name: impl Into<SharedString>) -> Button {
    let name = name.into();
    Button { icon: Some(icon), kind: Kind::Plain, tip: Some(name.clone()), ..bare(id.into(), name) }
}

fn bare(id: ElementId, name: SharedString) -> Button {
    Button {
        id,
        words: None,
        name,
        icon: None,
        after: None,
        key: None,
        kind: Kind::Usual,
        height: 40.,
        wide: false,
        pill: false,
        on: false,
        busy: false,
        off: None,
        tip: None,
        says: None,
        opens: None,
        focus: None,
        click: None,
    }
}

impl Button {
    fn kind(self, kind: Kind) -> Self {
        Self { kind, ..self }
    }

    pub fn main(self) -> Self {
        self.kind(Kind::Main)
    }

    pub fn plain(self) -> Self {
        self.kind(Kind::Plain)
    }

    pub fn usual(self) -> Self {
        self.kind(Kind::Usual)
    }

    pub fn backed(self) -> Self {
        self.kind(Kind::Backed)
    }

    pub fn on_picture(self) -> Self {
        self.kind(Kind::Dark)
    }

    pub fn red(self) -> Self {
        self.kind(Kind::Red)
    }

    pub fn full_red(self) -> Self {
        self.kind(Kind::FullRed)
    }

    pub fn tight(self) -> Self {
        Self { height: TIGHT, ..self }
    }

    pub fn tall(self) -> Self {
        Self { height: 48., ..self }
    }

    pub fn wide(self) -> Self {
        Self { wide: true, ..self }
    }

    pub fn pill(self) -> Self {
        Self { pill: true, ..self }
    }

    pub fn icon(self, icon: &'static str) -> Self {
        Self { icon: Some(icon), ..self }
    }

    pub fn after(self, icon: &'static str) -> Self {
        Self { after: Some(icon), ..self }
    }

    pub fn key(self, key: impl Into<Option<SharedString>>) -> Self {
        Self { key: key.into().filter(|_| !on_phone()), ..self }
    }

    pub fn on(self, on: bool) -> Self {
        Self { on, ..self }
    }

    pub fn busy(self, busy: bool) -> Self {
        Self { busy, ..self }
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        Self { off: why.into(), ..self }
    }

    pub fn tip(self, words: impl Into<SharedString>) -> Self {
        Self { tip: Some(words.into()), ..self }
    }

    pub fn says(self, words: impl Into<SharedString>) -> Self {
        Self { says: Some(words.into()), ..self }
    }

    pub fn name(self, name: impl Into<SharedString>) -> Self {
        Self { name: name.into(), ..self }
    }

    pub fn opens(self, open: bool) -> Self {
        Self { opens: Some(open), ..self }
    }

    pub fn focus(self, focus: &FocusHandle) -> Self {
        Self { focus: Some(focus.clone()), ..self }
    }

    pub fn on_click(self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { click: Some(Rc::new(click)), ..self }
    }
}

pub fn spinner(id: impl Into<ElementId>, size: f32, colour: Hsla) -> impl IntoElement {
    icon("loader-circle").size(u(size)).text_color(colour).with_animation(
        id,
        Animation::new(TURN).repeat(),
        |ring, turn| ring.with_transformation(Transformation::rotate(percentage(turn))),
    )
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx);
        let round = self.words.is_none();
        let clear = transparent_black();
        let (fill, over, press, ink) = match self.kind {
            Kind::Main => (look.accent, look.accent_hover, look.accent_press, look.on_accent),
            Kind::Usual => (look.control, look.control_hover, look.edge, look.control_text),
            Kind::Backed => {
                let ink = if self.on { look.accent_text } else { look.control_text };
                (look.control, look.control_hover, look.edge, ink)
            }
            Kind::Plain if self.on => (clear, look.control, look.control_hover, look.accent_text),
            Kind::Plain => (clear, look.control, look.control_hover, look.body),
            Kind::Dark => (black().opacity(0.6), black().opacity(0.78), black().opacity(0.88), white()),
            Kind::Red => (look.bad.opacity(0.12), look.bad.opacity(0.2), look.bad.opacity(0.28), look.bad),
            Kind::FullRed => (look.bad_fill, look.bad_fill.opacity(0.9), look.bad_fill.opacity(0.8), look.on_bad),
        };
        let (over, press) = if look.plain { (fill, fill) } else { (over, press) };
        let see_through = matches!(self.kind, Kind::Plain | Kind::Red);
        let ring = if see_through { ring_inside(look) } else { ring(look) };
        let (outline, line) = (look.outline, look.text);
        let still = self.off.is_some() || self.busy;
        let silent = self.off.as_ref().is_some_and(|why| why.is_empty()) && self.tip.is_none();
        let tight = self.height == TIGHT;
        let least = if tight { TIGHT } else { TARGET };
        let size = if round && !tight { 20. } else { 18. };
        let sides = if self.kind == Kind::Main { 20. } else { 16. };
        let spinning = self.busy.then(|| spinner("busy", 16., ink).into_any_element());
        let sign = spinning.or_else(|| Some(icon(self.icon?).size(u(size)).text_color(ink).into_any_element()));
        let why = self.off.clone().filter(|why| !why.is_empty()).or(self.says);
        let tip_words = self.off.clone().filter(|why| !why.is_empty()).or(self.tip);
        let face = div()
            .id("face")
            .h(u(self.height))
            .flex()
            .items_center()
            .justify_center()
            .gap(u(8.))
            .bg(fill)
            .text_color(ink)
            .whitespace_nowrap()
            .map(|face| match (round, self.pill) {
                (true, _) => face.w(u(self.height)).rounded_full(),
                (_, true) => face.px(u(14.)).rounded_full(),
                _ => face.px(u(sides)).rounded(u(10.)),
            })
            .when(self.wide, |face| face.w_full())
            .when(outline > 0., |face| face.border_1().border_color(line))
            .map(|face| if self.kind == Kind::Main { face.strong_words() } else { face.label_words() })
            .text_color(ink)
            .when(!still, |face| {
                face.group_hover("button", move |face| face.bg(over)).group_active("button", move |face| face.bg(press))
            })
            .children(sign)
            .children(self.words)
            .children(self.key.map(|key| div().small_words().text_color(ink).opacity(0.75).child(key)))
            .children(self.after.map(|name| icon(name).size(u(16.)).text_color(ink)));
        div()
            .id(self.id)
            .group("button")
            .role(Role::Button)
            .aria_label(self.name)
            .when_some(why, |whole, why| whole.aria_description(why))
            .when_some(self.opens, |whole, open| whole.aria_expanded(open))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .min_h(u(least))
            .min_w(u(least))
            .when(self.wide, |whole| whole.w_full())
            .when_some(self.focus, |whole, focus| whole.track_focus(&focus.tab_stop(!silent)))
            .tab_index(0)
            .tab_stop(!silent)
            .map(|whole| if round || self.pill { whole.rounded_full() } else { whole.rounded(u(12.)) })
            .focus_visible(move |whole| whole.shadow(ring))
            .when(self.off.is_some(), |whole| {
                whole.aria_disabled(true).opacity(0.4).on_click(|_, _, cx| cx.stop_propagation())
            })
            .when(!still, |whole| whole.cursor_pointer())
            .when_some(tip_words, |whole, words| whole.tooltip(tip(words)))
            .when_some(self.click.filter(|_| !still), |whole, click| {
                whole.on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    click(event, window, cx);
                })
            })
            .child(face)
            .test_support()
    }
}
