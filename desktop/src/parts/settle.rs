use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Style, Window, div, relative, size,
};

const TIME: Duration = Duration::from_millis(260);

pub struct Settle {
    id: ElementId,
    key: u64,
    child: AnyElement,
}

pub fn settle(id: impl Into<ElementId>, key: impl Into<u64>, child: impl IntoElement) -> Settle {
    Settle { id: id.into(), key: key.into(), child: div().child(child).into_any_element() }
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
        let key = self.key;
        let still = cx.reduce_motion();
        let own = id.expect("a settling part has an id");
        let seen = window.with_element_state(own, |seen: Option<Seen>, _| {
            let mut seen = seen.unwrap_or(Seen { key, ..Seen::default() });
            if std::mem::replace(&mut seen.key, key) != key {
                seen.glide = seen.size.filter(|_| !still).map(|(_, from)| Glide { from, since: Instant::now() });
            }
            seen.glide.take_if(|glide| glide.since.elapsed() >= TIME);
            (seen, seen)
        });
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let (Some(glide), Some((wide, _))) = (seen.glide, seen.size) else {
            let child = self.child.request_layout(window, cx);
            return (window.request_layout(style, [child], cx), false);
        };
        let room = size(AvailableSpace::Definite(wide), AvailableSpace::MinContent);
        let goal = self.child.layout_as_root(room, window, cx).height;
        let done = glide.since.elapsed().as_secs_f32() / TIME.as_secs_f32();
        style.size.height = between(glide.from, goal, done).into();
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
