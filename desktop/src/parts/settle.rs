use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Div, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Style, Window, div, relative, size,
};

use super::motion;
use crate::look::u;

const TIME: Duration = Duration::from_millis(260);
const CLOSES: Duration = Duration::from_millis(190);

pub struct Settle {
    id: ElementId,
    key: u64,
    by_itself: bool,
    across: bool,
    child: AnyElement,
}

impl Settle {
    pub fn by_itself(mut self) -> Self {
        self.by_itself = true;
        self
    }
}

pub fn settle(id: impl Into<ElementId>, key: impl Into<u64>, child: impl IntoElement) -> Settle {
    let child = div().child(child).into_any_element();
    Settle { id: id.into(), key: key.into(), by_itself: false, across: false, child }
}

pub fn widens(id: impl Into<ElementId>, words: &str, child: impl IntoElement) -> Settle {
    let mut key = DefaultHasher::new();
    words.hash(&mut key);
    let child = div().flex().child(child);
    Settle { across: true, ..settle(id, key.finish(), child) }
}

pub fn slot(id: impl Into<ElementId>, child: Option<impl IntoElement>) -> Settle {
    settle(id, child.is_some(), div().children(child)).by_itself()
}

pub fn folds(id: impl Into<ElementId>, gap: f32, child: Option<impl IntoElement>) -> Div {
    let there = child.is_some();
    let child = child.map(|child| div().pt(u(gap)).child(child));
    div().w_full().child(settle(id, there, div().children(child)))
}

pub fn under(id: impl Into<ElementId>, gap: f32, child: Option<impl IntoElement>) -> Div {
    div().w_full().child(slot(id, child.map(|child| div().pt(u(gap)).child(child))))
}

pub trait Beneath: IntoElement + Sized {
    fn beneath(self, part: impl IntoElement) -> Div {
        div().w_full().min_w_0().child(self).child(part)
    }
}

impl<E: IntoElement> Beneath for E {}

pub fn arrives(id: impl Into<ElementId>, here: bool, window: &mut Window, cx: &mut App) -> f32 {
    let part = motion::here(id, here, motion::QUICK, window, cx);
    match (window.last_input_was_keyboard(), here) {
        (true, true) => 1.,
        (true, false) => 0.,
        _ => part,
    }
}

pub fn takes_over(id: impl Into<ElementId>, here: bool, window: &mut Window, cx: &mut App) -> f32 {
    let part = arrives(id, here, window, cx);
    if here { 0.5 + 0.5 * part } else { 1. }
}

#[derive(Clone, Copy)]
struct Glide {
    from: Pixels,
    since: Instant,
}

#[derive(Clone, Copy, Default)]
struct Seen {
    key: u64,
    size: Option<(Pixels, Pixels)>,
    glide: Option<Glide>,
}

fn between(from: Pixels, to: Pixels, done: f32) -> Pixels {
    from + (to - from) * (1. - (1. - done.clamp(0., 1.)).powi(3))
}

impl Element for Settle {
    type RequestLayoutState = bool;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, bool) {
        let (key, across) = (self.key, self.across);
        let still = cx.reduce_motion() || (!self.by_itself && window.last_input_was_keyboard());
        let own = id.expect("a settling part has an id");
        let seen = window.with_element_state(own, |seen: Option<Seen>, _| {
            let mut seen = seen.unwrap_or(Seen { key, ..Seen::default() });
            if std::mem::replace(&mut seen.key, key) != key {
                let from = seen.size.filter(|_| !still).map(|(wide, tall)| if across { wide } else { tall });
                seen.glide = from.map(|from| Glide { from, since: Instant::now() });
            }
            seen.glide.take_if(|glide| glide.since.elapsed() >= TIME);
            (seen, seen)
        });
        let mut style = Style::default();
        if !self.across {
            style.size.width = relative(1.).into();
        }
        let (Some(glide), Some((wide, _))) = (seen.glide, seen.size) else {
            let child = self.child.request_layout(window, cx);
            return (window.request_layout(style, [child], cx), false);
        };
        let wide = if self.across { AvailableSpace::MaxContent } else { AvailableSpace::Definite(wide) };
        let whole = self.child.layout_as_root(size(wide, AvailableSpace::MinContent), window, cx);
        let goal = if self.across { whole.width } else { whole.height };
        let time = if goal < glide.from { CLOSES } else { TIME };
        let now = between(glide.from, goal, glide.since.elapsed().as_secs_f32() / time.as_secs_f32());
        if self.across {
            style.size = size(now.into(), whole.height.into());
        } else {
            style.size.height = now.into();
        }
        style.flex_shrink = 0.;
        window.request_animation_frame();
        (window.request_layout(style, None, cx), true)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        glides: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_element_state(id.expect("a settling part has an id"), |seen: Option<Seen>, _| {
            let mut seen = seen.unwrap_or_default();
            seen.size = Some((bounds.size.width, bounds.size.height));
            ((), seen)
        });
        if !*glides {
            self.child.prepaint(window, cx);
            return;
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.child.prepaint_at(bounds.origin, window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        glides: &mut bool,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if !*glides {
            return self.child.paint(window, cx);
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| self.child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    #[test]
    fn it_starts_where_it_was_and_ends_where_it_belongs() {
        assert_eq!(between(px(40.), px(240.), 0.), px(40.));
        assert_eq!(between(px(40.), px(240.), 1.), px(240.));
        assert_eq!(between(px(40.), px(240.), 1.5), px(240.));
        assert!(between(px(40.), px(240.), 0.5) > px(190.));
        assert!(between(px(240.), px(40.), 0.5) < px(90.));
    }
}
