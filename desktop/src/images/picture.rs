use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Background, Bounds, Corners, Div, ElementId, Pixels, RenderImage, SharedString, Size,
    StyleRefinement, Window, canvas, div, point, px, size,
};

use super::colour;
use super::want::{Fit, Turn, Want, real};
use super::{Pictures, Shown, Ticket};

const SHARP_FROM: f32 = 1.25;

type Missing = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;

#[derive(IntoElement)]
pub struct Picture {
    base: Div,
    url: Option<SharedString>,
    large: Option<SharedString>,
    colour: Option<SharedString>,
    place: (f32, f32),
    fit: Fit,
    soft: bool,
    grey: bool,
    turned: f32,
    size: Option<Size<Pixels>>,
    missing: Option<Missing>,
}

pub fn picture(url: impl Into<Option<SharedString>>) -> Picture {
    Picture {
        base: div().relative(),
        url: url.into(),
        large: None,
        colour: None,
        place: (0.5, 0.5),
        fit: Fit::Fill,
        soft: false,
        grey: false,
        turned: 1.,
        size: None,
        missing: None,
    }
}

impl Styled for Picture {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for Picture {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.base.interactivity()
    }
}

impl Picture {
    pub fn large(mut self, url: impl Into<Option<SharedString>>) -> Self {
        self.large = url.into();
        self
    }

    pub fn colour(mut self, colour: impl Into<Option<SharedString>>) -> Self {
        self.colour = colour.into();
        self
    }

    pub fn from_top(mut self) -> Self {
        self.place = (0.5, 0.);
        self
    }

    pub fn at(mut self, across: f32, down: f32) -> Self {
        self.place = (across, down);
        self
    }

    pub fn whole(mut self) -> Self {
        self.fit = Fit::Whole;
        self
    }

    pub fn soft(mut self) -> Self {
        self.soft = true;
        self
    }

    pub fn grey(mut self, grey: bool) -> Self {
        self.grey = grey;
        self
    }

    pub fn turned(mut self, part: f32) -> Self {
        self.turned = part.clamp(0.01, 1.);
        self
    }

    pub fn made_for(mut self, width: Pixels, height: Pixels) -> Self {
        self.size = Some(size(width, height));
        self
    }

    pub fn missing<E: IntoElement>(mut self, make: impl FnOnce(&mut Window, &mut App) -> E + 'static) -> Self {
        self.missing = Some(Box::new(move |window, cx| make(window, cx).into_any_element()));
        self
    }

    fn chosen(&self, scale: f32) -> Option<SharedString> {
        let large = self.large.as_ref().filter(|url| real(url));
        let usual = self.url.as_ref().filter(|url| real(url));
        if scale >= SHARP_FROM { large.or(usual) } else { usual.or(large) }.cloned()
    }

    pub fn ahead(self, window: &Window, cx: &mut App) {
        let scale = window.scale_factor();
        if let Some(url) = self.chosen(scale)
            && let Some(size) = self.size.filter(|size| size.width > px(0.) && size.height > px(0.))
        {
            Pictures::ahead(&wanted(url, size, scale, self.fit, self.soft), cx);
        }
    }
}

fn wanted(url: SharedString, size: Size<Pixels>, scale: f32, fit: Fit, soft: bool) -> Want {
    if soft {
        return Want::soft(url);
    }
    Want::new(url, f32::from(size.width) * scale, f32::from(size.height) * scale, fit)
}

#[derive(Clone, Copy)]
struct Look {
    corners: Corners<Pixels>,
    place: (f32, f32),
    fit: Fit,
    grey: bool,
    turned: f32,
}

fn placed(bounds: Bounds<Pixels>, image: Size<f32>, look: Look) -> Bounds<Pixels> {
    if look.turned < 1. {
        let wide = bounds.size.width / look.turned;
        let whole = Bounds { origin: bounds.origin, size: size(wide, bounds.size.height) };
        let flat = placed(whole, image, Look { turned: 1., ..look });
        let left = bounds.origin.x + (flat.origin.x - bounds.origin.x) * look.turned;
        return Bounds {
            origin: point(left, flat.origin.y),
            size: size(flat.size.width * look.turned, flat.size.height),
        };
    }
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let (across, down) = (width / image.width.max(1.), height / image.height.max(1.));
    let scale = if look.fit == Fit::Fill { across.max(down) } else { across.min(down) };
    let (wide, tall) = (image.width * scale, image.height * scale);
    let near = |ours: f32, box_side: f32| if (ours - box_side).abs() < 0.75 { box_side } else { ours };
    let (wide, tall) = (near(wide, width), near(tall, height));
    let shift = point(px((width - wide) * look.place.0), px((height - tall) * look.place.1));
    Bounds { origin: bounds.origin + shift, size: size(px(wide), px(tall)) }
}

fn draw(image: &Arc<RenderImage>, bounds: Bounds<Pixels>, look: Look, window: &mut Window) {
    let size = image.size(0).map(|side| side.0 as f32);
    if size.width > 0. && size.height > 0. {
        let _ = window.paint_image(bounds, placed(bounds, size, look), look.corners, image.clone(), 0, look.grey);
    }
}

fn distance(bounds: Bounds<Pixels>, view: Bounds<Pixels>) -> u32 {
    let gap = |from: Pixels, to: Pixels, low: Pixels, high: Pixels| f32::from((low - to).max(from - high)).max(0.);
    let across = gap(bounds.left(), bounds.right(), view.left(), view.right());
    let down = gap(bounds.top(), bounds.bottom(), view.top(), view.bottom());
    (across.max(down) as u32).next_multiple_of(64)
}

fn turn(bounds: Bounds<Pixels>, view: Bounds<Pixels>) -> Turn {
    if bounds.intersects(&view) { Turn::Seen } else { Turn::Near(distance(bounds, view)) }
}

struct Drawn {
    under: Option<Arc<RenderImage>>,
    image: Option<Arc<RenderImage>>,
    rising: Option<AnyElement>,
}

fn rise(
    image: Arc<RenderImage>,
    opacity: f32,
    bounds: Bounds<Pixels>,
    look: Look,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let picture = canvas(|_, _, _| {}, move |bounds, _, window, _| draw(&image, bounds, look, window)).size_full();
    let mut rising =
        div().w(bounds.size.width).h(bounds.size.height).opacity(opacity).child(picture).into_any_element();
    rising.prepaint_as_root(bounds.origin, bounds.size.map(Into::into), window, cx);
    rising
}

fn ready(want: Want, bounds: Bounds<Pixels>, look: Look, window: &mut Window, cx: &mut App) -> Drawn {
    let pictures = Pictures::of(cx);
    let turn = turn(bounds, window.content_mask().bounds);
    let shown = pictures.look(&want, turn, window.current_view(), cx);
    window.with_global_id(ElementId::NamedInteger("picture".into(), want.mark()), |id, window| {
        window.with_element_state(id, |seat: Option<Option<Ticket>>, _| ((), pictures.seat(&want, seat.flatten())))
    });
    let Shown { image, under, fading } = shown;
    match (image, fading) {
        (Some(image), Some(opacity)) => {
            window.request_animation_frame();
            Drawn { under, image: None, rising: Some(rise(image, opacity, bounds, look, window, cx)) }
        }
        (image, _) => Drawn { under: under.filter(|_| image.is_none()), image, rising: None },
    }
}

impl RenderOnce for Picture {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let url = self.chosen(window.scale_factor());
        let mut base = self.base;
        if base.style().background.is_none()
            && let Some(colour) = self.colour.as_deref().and_then(colour::read)
        {
            base = base.bg::<Background>(colour::waiting(colour));
        }
        let Some(url) = url.filter(|url| !Pictures::failed(url, cx)) else {
            return base.children(self.missing.map(|make| make(window, cx)));
        };
        let rem = window.rem_size();
        let round = &base.style().corner_radii;
        let corner = |radius: Option<gpui::AbsoluteLength>| radius.map_or(px(0.), |radius| radius.to_pixels(rem));
        let corners = Corners {
            top_left: corner(round.top_left),
            top_right: corner(round.top_right),
            bottom_right: corner(round.bottom_right),
            bottom_left: corner(round.bottom_left),
        };
        let look = Look { corners, place: self.place, fit: self.fit, grey: self.grey, turned: self.turned };
        let (fixed, fit, soft) = (self.size, self.fit, self.soft);
        base.child(
            canvas(
                move |bounds, window, cx| {
                    let size = fixed.unwrap_or(bounds.size);
                    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                        return None;
                    }
                    let want = wanted(url, size, window.scale_factor(), fit, soft);
                    Some(ready(want, bounds, look, window, cx))
                },
                move |bounds, drawn, window, cx| {
                    let Some(Drawn { under, image, rising }) = drawn else { return };
                    if let Some(under) = under {
                        draw(&under, bounds, look, window);
                    }
                    if let Some(image) = image {
                        draw(&image, bounds, look, window);
                    }
                    if let Some(mut rising) = rising {
                        rising.paint(window, cx);
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}
