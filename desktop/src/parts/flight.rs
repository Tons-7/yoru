use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Global, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    SharedString, Window, WindowId,
};

use super::card::CORNER;
use super::motion::between;
use crate::images::picture;
use crate::look::u;

const TIME: Duration = Duration::from_millis(320);
const PRESS: Duration = Duration::from_millis(80);
const LOST: Duration = Duration::from_millis(900);

#[derive(Clone, Default)]
pub struct Art {
    pub url: Option<SharedString>,
    pub large: Option<SharedString>,
}

#[derive(Clone)]
struct Lifted {
    window: WindowId,
    art: Art,
    from: Bounds<Pixels>,
    at: Instant,
}

struct Flying {
    show: i64,
    what: Lifted,
    since: Option<Instant>,
}

#[derive(Default)]
struct Sky {
    lifted: Option<Lifted>,
    flying: Option<Flying>,
}

impl Global for Sky {}

pub fn lift(art: Art, from: Bounds<Pixels>, window: &Window, cx: &mut App) {
    let none = art.url.is_none() && art.large.is_none();
    if none || cx.reduce_motion() || window.last_input_was_keyboard() || from.size.width <= gpui::px(0.) {
        return;
    }
    let window = window.window_handle().window_id();
    cx.default_global::<Sky>().lifted = Some(Lifted { window, art, from, at: Instant::now() });
}

pub fn off(show: i64, window: &Window, cx: &mut App) {
    let here = window.window_handle().window_id();
    let sky = cx.default_global::<Sky>();
    let what = sky.lifted.take().filter(|it| it.window == here && it.at.elapsed() < PRESS);
    sky.flying = what.map(|what| Flying { show, what, since: None });
}

pub fn flies(show: i64, cx: &App) -> bool {
    cx.try_global::<Sky>().and_then(|sky| sky.flying.as_ref()).is_some_and(|flying| flying.show == show)
}

fn under_way(show: i64, window: &Window, cx: &mut App) -> Option<(Lifted, f32)> {
    let here = window.window_handle().window_id();
    let sky = cx.default_global::<Sky>();
    sky.flying.take_if(|flying| match flying.since {
        Some(since) => since.elapsed() >= TIME,
        None => flying.what.at.elapsed() >= LOST,
    });
    let flying = sky.flying.as_mut().filter(|flying| flying.show == show && flying.what.window == here)?;
    let since = *flying.since.get_or_insert_with(Instant::now);
    Some((flying.what.clone(), part(since.elapsed())))
}

fn part(gone: Duration) -> f32 {
    1. - (1. - (gone.as_secs_f32() / TIME.as_secs_f32()).min(1.)).powi(4)
}

pub struct Landing {
    show: i64,
    child: AnyElement,
}

pub fn landing(show: i64, child: impl IntoElement) -> Landing {
    Landing { show, child: child.into_any_element() }
}

impl Element for Landing {
    type RequestLayoutState = ();
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.child.prepaint(window, cx);
        let Some((what, part)) = under_way(self.show, window, cx) else { return false };
        let now = between(what.from, bounds, part);
        let own = what.from.size;
        let mut art = picture(what.art.url)
            .large(what.art.large)
            .made_for(own.width, own.height)
            .w(now.size.width)
            .h(now.size.height)
            .rounded(u(CORNER))
            .into_any_element();
        art.layout_as_root(now.size.map(Into::into), window, cx);
        window.defer_draw(art, now.origin, 0, None);
        window.request_animation_frame();
        true
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        flies: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !*flies {
            self.child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_leaves_at_once_and_lands_softly() {
        assert_eq!((part(Duration::ZERO), part(TIME), part(TIME * 2)), (0., 1., 1.));
        assert!(part(TIME / 4) > 0.6);
        assert!(part(TIME * 3 / 4) > 0.99);
    }
}
