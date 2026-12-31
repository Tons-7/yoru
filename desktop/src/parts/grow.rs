use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, AvailableSpace, BorderStyle, Bounds, BoxShadow, ContentMask, Corners, Edges, Element,
    ElementId, GlobalElementId, Hsla, InspectorElementId, LayoutId, Pixels, Point, Position, Size, Style, Window,
    point, px, quad, relative, size,
};

use super::motion::{between, sized};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Beside { anchor: Anchor, at: Point<Pixels>, margin: Pixels },
    Middle,
    Top { gap: Pixels },
}

pub struct Face {
    pub fill: Hsla,
    pub line: Hsla,
    pub round: Pixels,
    pub shadow: Vec<BoxShadow>,
}

pub struct Grow {
    id: ElementId,
    from: Option<Bounds<Pixels>>,
    place: Place,
    shown: f32,
    glides: bool,
    stays: bool,
    face: Face,
    child: AnyElement,
}

pub fn grow(id: impl Into<ElementId>, place: Place, shown: f32, face: Face, child: impl IntoElement) -> Grow {
    Grow { id: id.into(), from: None, place, shown, glides: true, stays: true, face, child: child.into_any_element() }
}

pub fn words(shown: f32, stays: bool) -> f32 {
    if stays { (shown * 2. - 0.6).clamp(0., 1.) } else { shown.clamp(0., 1.) }
}

impl Grow {
    pub fn from(self, from: Option<Bounds<Pixels>>) -> Self {
        Self { from, ..self }
    }

    pub fn glides(self, glides: bool) -> Self {
        Self { glides, ..self }
    }

    pub fn stays(self, stays: bool) -> Self {
        Self { stays, ..self }
    }
}

fn right(anchor: Anchor) -> bool {
    matches!(anchor, Anchor::TopRight | Anchor::BottomRight)
}

fn bottom(anchor: Anchor) -> bool {
    matches!(anchor, Anchor::BottomLeft | Anchor::BottomRight)
}

fn placed(place: Place, own: Size<Pixels>, screen: Size<Pixels>) -> Bounds<Pixels> {
    let middle = (screen.width - own.width) / 2.;
    let origin = match place {
        Place::Middle => point(middle, (screen.height - own.height) / 2.),
        Place::Top { gap } => point(middle, gap),
        Place::Beside { anchor, at, margin } => {
            let x = if right(anchor) { at.x - own.width } else { at.x };
            let y = if bottom(anchor) { at.y - own.height } else { at.y };
            let within = |at: Pixels, own: Pixels, all: Pixels| at.min(all - own - margin).max(margin);
            point(within(x, own.width, screen.width), within(y, own.height, screen.height))
        }
    };
    Bounds::new(origin, own)
}

fn seed(place: Place, goal: Bounds<Pixels>) -> Bounds<Pixels> {
    let own = match place {
        Place::Beside { .. } => size(goal.size.width * 0.6, goal.size.height * 0.3),
        Place::Middle => size(goal.size.width * 0.94, goal.size.height * 0.94),
        Place::Top { .. } => size(goal.size.width * 0.66, goal.size.height.min(px(48.))),
    };
    let (x, y) = match place {
        Place::Beside { anchor, .. } => (
            if right(anchor) { goal.right() - own.width } else { goal.left() },
            if bottom(anchor) { goal.bottom() - own.height } else { goal.top() },
        ),
        Place::Middle => (goal.center().x - own.width / 2., goal.center().y - own.height / 2.),
        Place::Top { .. } => (goal.center().x - own.width / 2., goal.top()),
    };
    Bounds::new(point(x, y), own)
}

fn inside(place: Place, own: Size<Pixels>, frame: Bounds<Pixels>) -> Point<Pixels> {
    match place {
        Place::Beside { anchor, .. } => point(
            if right(anchor) { frame.right() - own.width } else { frame.left() },
            if bottom(anchor) { frame.bottom() - own.height } else { frame.top() },
        ),
        Place::Middle => point(frame.center().x - own.width / 2., frame.center().y - own.height / 2.),
        Place::Top { .. } => point(frame.center().x - own.width / 2., frame.top()),
    }
}

impl Element for Grow {
    type RequestLayoutState = ();
    type PrepaintState = Bounds<Pixels>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
        let mut style = Style { position: Position::Absolute, ..Style::default() };
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Bounds<Pixels> {
        let screen = window.viewport_size();
        let own = self.child.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx);
        let now = if self.glides { sized(&ElementId::from("size"), own, window, cx) } else { own };
        let goal = placed(self.place, now, screen);
        let from = self.from.unwrap_or_else(|| seed(self.place, goal));
        let frame = between(from, goal, self.shown);
        let at = inside(self.place, own, frame);
        window.with_content_mask(Some(ContentMask { bounds: frame }), |window| {
            self.child.prepaint_at(at, window, cx);
        });
        frame
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        frame: &mut Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let seen = (self.shown * if self.stays { 3. } else { 1.5 }).clamp(0., 1.);
        let round = Corners::all(self.face.round.min(frame.size.height / 2.));
        let faded = |one: &BoxShadow| BoxShadow { color: one.color.opacity(seen), ..*one };
        let shadow: Vec<_> = self.face.shadow.iter().map(faded).collect();
        window.paint_drop_shadows(*frame, round, &shadow);
        let (fill, line) = (self.face.fill.opacity(seen), self.face.line.opacity(seen));
        window.paint_quad(quad(*frame, round, fill, Edges::all(px(1.)), line, BorderStyle::Solid));
        window.with_content_mask(Some(ContentMask { bounds: *frame }), |window| self.child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Size<Pixels> = Size { width: px(1000.), height: px(700.) };

    fn beside(anchor: Anchor, x: f32, y: f32) -> Place {
        Place::Beside { anchor, at: point(px(x), px(y)), margin: px(8.) }
    }

    #[test]
    fn a_menu_stays_inside_the_window() {
        let own = size(px(260.), px(300.));
        let at = |place| placed(place, own, SCREEN).origin;
        assert_eq!(at(beside(Anchor::TopLeft, 100., 50.)), point(px(100.), px(50.)));
        assert_eq!(at(beside(Anchor::TopRight, 400., 50.)), point(px(140.), px(50.)));
        assert_eq!(at(beside(Anchor::BottomLeft, 100., 650.)), point(px(100.), px(350.)));
        assert_eq!(at(beside(Anchor::TopLeft, 950., 600.)), point(px(732.), px(392.)));
        assert_eq!(at(beside(Anchor::TopRight, 100., 50.)), point(px(8.), px(50.)));
    }

    #[test]
    fn a_leaving_box_is_never_empty() {
        assert_eq!((words(0., true), words(1., true)), (0., 1.));
        assert!([0.1, 0.3, 0.5, 0.9].into_iter().all(|shown| words(shown, false) >= shown));
    }

    #[test]
    fn what_is_too_tall_keeps_its_top_in_sight() {
        let tall = placed(beside(Anchor::TopLeft, 100., 50.), size(px(260.), px(900.)), SCREEN);
        assert_eq!(tall.origin.y, px(8.));
    }

    #[test]
    fn words_hold_to_the_side_the_menu_opens_from() {
        let own = size(px(260.), px(300.));
        let place = beside(Anchor::TopRight, 400., 50.);
        let goal = placed(place, own, SCREEN);
        let half = between(seed(place, goal), goal, 0.5);
        assert_eq!(half.right(), goal.right());
        assert_eq!(inside(place, own, half).x + own.width, goal.right());
        assert_eq!(inside(place, own, goal), goal.origin);
    }
}
