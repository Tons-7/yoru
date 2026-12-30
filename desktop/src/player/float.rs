use std::time::{Duration, Instant};

use gpui::ResizeEdge;

use crate::system::afloat::Spot;

pub const NARROW: f32 = 320.;
pub const GLIDES: Duration = Duration::from_millis(340);
pub const FROM: f32 = 5.;
pub const NEAR: f32 = 28.;
const GAP: f32 = 12.;
const THROWN: f32 = 350.;
const REACH: f32 = 0.22;
const REMEMBERS: Duration = Duration::from_millis(90);
const RESTS: Duration = Duration::from_millis(60);

pub const EDGES: [ResizeEdge; 8] = [
    ResizeEdge::Top,
    ResizeEdge::Bottom,
    ResizeEdge::Left,
    ResizeEdge::Right,
    ResizeEdge::TopLeft,
    ResizeEdge::TopRight,
    ResizeEdge::BottomLeft,
    ResizeEdge::BottomRight,
];

type Point = (f32, f32);

pub fn sides(edge: ResizeEdge) -> Point {
    match edge {
        ResizeEdge::Top => (0., -1.),
        ResizeEdge::Bottom => (0., 1.),
        ResizeEdge::Left => (-1., 0.),
        ResizeEdge::Right => (1., 0.),
        ResizeEdge::TopLeft => (-1., -1.),
        ResizeEdge::TopRight => (1., -1.),
        ResizeEdge::BottomLeft => (-1., 1.),
        ResizeEdge::BottomRight => (1., 1.),
    }
}

fn held(at: f32, long: f32, low: f32, room: f32) -> f32 {
    at.min(low + room - long).max(low)
}

pub fn inside(spot: Spot, room: Spot) -> Spot {
    let left = held(spot.left, spot.wide, room.left, room.wide);
    Spot { left, top: held(spot.top, spot.tall, room.top, room.tall), ..spot }
}

pub fn fitted(wide: f32, shape: f32, least: f32, room: Spot) -> (f32, f32) {
    let most = room.wide.min(room.tall * shape);
    let wide = wide.max(least).min(most);
    (wide, wide / shape)
}

pub fn stretched(from: Spot, edge: ResizeEdge, by: Point, shape: f32, least: f32, room: Spot) -> Spot {
    let (across, down) = sides(edge);
    let (wider, taller) = (across * by.0, down * by.1 * shape);
    let grows = if wider.abs() >= taller.abs() { wider } else { taller };
    let free = |way: f32, low: f32, high: f32, room_low: f32, room_high: f32| {
        if way < 0. { high - room_low } else { room_high - low }
    };
    let beside = free(across, from.left, from.right(), room.left, room.right());
    let below = free(down, from.top, from.bottom(), room.top, room.bottom());
    let most = beside.min(below * shape).max(least);
    let (wide, tall) = fitted((from.wide + grows).min(most), shape, least, room);
    let left = if across < 0. { from.right() - wide } else { from.left };
    let top = if down < 0. { from.bottom() - tall } else { from.top };
    inside(Spot { left, top, wide, tall }, room)
}

pub fn sized(from: Spot, by: f32, shape: f32, least: f32, room: Spot) -> Spot {
    let ((across, down), (middle_across, middle_down)) = (from.middle(), room.middle());
    let edge = match (across > middle_across, down > middle_down) {
        (true, true) => ResizeEdge::TopLeft,
        (true, false) => ResizeEdge::BottomLeft,
        (false, true) => ResizeEdge::TopRight,
        (false, false) => ResizeEdge::BottomRight,
    };
    stretched(from, edge, (sides(edge).0 * by, 0.), shape, least, room)
}

pub fn reshaped(from: Spot, shape: f32, least: f32, room: Spot) -> Spot {
    let (wide, tall) = fitted((from.wide * from.tall * shape).sqrt(), shape, least, room);
    let (across, down) = from.middle();
    let (middle_across, middle_down) = room.middle();
    let left = if across > middle_across { from.right() - wide } else { from.left };
    let top = if down > middle_down { from.bottom() - tall } else { from.top };
    inside(Spot { left, top, wide, tall }, room)
}

pub fn landing(spot: Spot, speed: Point, room: Spot, scale: f32) -> Spot {
    let thrown = speed.0.hypot(speed.1) > THROWN * scale;
    let reach = if thrown { REACH } else { 0. };
    let gap = GAP * scale;
    let near = NEAR * scale;
    let settle = |at: f32, long: f32, low: f32, room: f32| {
        let (first, last) = (low + gap, low + room - long - gap);
        if last < first {
            return held(at, long, low, room);
        }
        if at < low + near {
            first
        } else if at > low + room - long - near {
            last
        } else {
            at
        }
    };
    Spot {
        left: settle(spot.left + speed.0 * reach, spot.wide, room.left, room.wide),
        top: settle(spot.top + speed.1 * reach, spot.tall, room.top, room.tall),
        ..spot
    }
}

pub fn sent(spot: Spot, way: Point, room: Spot, scale: f32) -> Spot {
    let far = |at: f32, way: f32, room: f32| if way == 0. { at } else { at + way * room * 2. };
    let away = Spot { left: far(spot.left, way.0, room.wide), top: far(spot.top, way.1, room.tall), ..spot };
    landing(inside(away, room), (0., 0.), room, scale)
}

pub fn between(from: Spot, to: Spot, part: f32) -> Spot {
    let mix = |from: f32, to: f32| from + (to - from) * part;
    Spot {
        left: mix(from.left, to.left),
        top: mix(from.top, to.top),
        wide: mix(from.wide, to.wide),
        tall: mix(from.tall, to.tall),
    }
}

pub struct Grab {
    pub edge: Option<ResizeEdge>,
    pub spot: Spot,
    pub from: Point,
    pub moved: bool,
    trail: Vec<(Instant, Point)>,
}

impl Grab {
    pub fn new(edge: Option<ResizeEdge>, spot: Spot, from: Point, now: Instant) -> Self {
        Self { edge, spot, from, moved: false, trail: vec![(now, from)] }
    }

    pub fn pull(&mut self, at: Point, now: Instant, scale: f32) -> Option<Point> {
        let by = (at.0 - self.from.0, at.1 - self.from.1);
        self.moved |= self.edge.is_some() || by.0.hypot(by.1) > FROM * scale;
        self.trail.retain(|(then, _)| now.duration_since(*then) <= REMEMBERS);
        self.trail.push((now, at));
        self.moved.then_some(by)
    }

    pub fn speed(&self, now: Instant) -> Point {
        let (Some((then, from)), Some((last, to))) = (self.trail.first(), self.trail.last()) else {
            return (0., 0.);
        };
        let took = last.duration_since(*then).as_secs_f32();
        if took < 0.004 || now.duration_since(*last) > RESTS {
            return (0., 0.);
        }
        ((to.0 - from.0) / took, (to.1 - from.1) / took)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Spot = Spot { left: 0., top: 0., wide: 1920., tall: 1040. };
    const WIDE: f32 = 16. / 9.;

    fn at(left: f32, top: f32) -> Spot {
        Spot { left, top, wide: 480., tall: 270. }
    }

    fn lies_in(spot: Spot, room: Spot) -> bool {
        spot.left >= room.left - 0.01
            && spot.top >= room.top - 0.01
            && spot.right() <= room.right() + 0.01
            && spot.bottom() <= room.bottom() + 0.01
    }

    #[test]
    fn nothing_moves_it_off_the_screen() {
        for (left, top) in [(-900., 20.), (5000., 20.), (100., -400.), (100., 4000.), (-900., 4000.)] {
            assert!(lies_in(inside(at(left, top), ROOM), ROOM));
            for speed in [(0., 0.), (90000., -90000.), (-90000., 400.)] {
                assert!(lies_in(landing(at(left, top), speed, ROOM, 1.5), ROOM), "{left} {top} {speed:?}");
            }
        }
        let second = Spot { left: -1920., top: 100., wide: 1920., tall: 1040. };
        assert!(lies_in(inside(at(300., 0.), second), second));
    }

    #[test]
    fn a_throw_goes_on_and_a_calm_hand_leaves_it_there() {
        let calm = landing(at(700., 400.), (100., 0.), ROOM, 1.);
        assert_eq!(calm, at(700., 400.));
        let thrown = landing(at(700., 400.), (1000., 0.), ROOM, 1.);
        assert_eq!(thrown, at(920., 400.));
        assert_eq!(landing(at(700., 400.), (9000., 9000.), ROOM, 1.), at(1428., 758.));
        assert_eq!(landing(at(20., 400.), (0., 0.), ROOM, 1.), at(12., 400.));
    }

    #[test]
    fn every_edge_sizes_it_and_the_far_side_stays() {
        let from = at(700., 400.);
        for edge in EDGES {
            let (across, down) = sides(edge);
            for grows in [90., -60.] {
                let now = stretched(from, edge, (across * grows, down * grows), WIDE, 320., ROOM);
                assert!((now.wide / now.tall - WIDE).abs() < 0.001);
                assert_eq!(now.wide > from.wide, grows > 0., "{edge:?}");
                if across < 0. {
                    assert!((now.right() - from.right()).abs() < 0.01);
                } else {
                    assert!((now.left - from.left).abs() < 0.01);
                }
                if down < 0. {
                    assert!((now.bottom() - from.bottom()).abs() < 0.01);
                } else {
                    assert!((now.top - from.top).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn it_grows_no_further_than_the_screen() {
        for edge in EDGES {
            let (across, down) = sides(edge);
            let most = stretched(at(700., 400.), edge, (across * 9000., down * 9000.), WIDE, 320., ROOM);
            assert!(lies_in(most, ROOM), "{edge:?} {most:?}");
            let least = stretched(at(700., 400.), edge, (across * -9000., down * -9000.), WIDE, 320., ROOM);
            assert!((least.wide - 320.).abs() < 0.01 && lies_in(least, ROOM));
        }
    }

    #[test]
    fn an_older_show_gets_its_own_shape() {
        let from = at(1428., 758.);
        let old = reshaped(from, 4. / 3., 240., ROOM);
        assert!((old.wide / old.tall - 4. / 3.).abs() < 0.001);
        assert!((old.right() - from.right()).abs() < 0.01 && (old.bottom() - from.bottom()).abs() < 0.01);
        let back = reshaped(old, WIDE, 320., ROOM);
        assert!((back.wide - from.wide).abs() < 0.1 && (back.left - from.left).abs() < 0.1);
    }

    #[test]
    fn the_arrows_send_it_to_a_side() {
        assert_eq!(sent(at(700., 400.), (1., 0.), ROOM, 1.), at(1428., 400.));
        assert_eq!(sent(at(700., 400.), (0., -1.), ROOM, 1.), at(700., 12.));
    }

    #[test]
    fn a_click_is_no_move_and_a_rest_is_no_throw() {
        let start = Instant::now();
        let after = |ms: u64| start + Duration::from_millis(ms);
        let mut grab = Grab::new(None, at(0., 0.), (10., 10.), start);
        assert_eq!(grab.pull((12., 11.), after(8), 1.), None);
        assert_eq!(grab.pull((40., 10.), after(16), 1.), Some((30., 0.)));
        assert_eq!(grab.pull((70., 10.), after(32), 1.), Some((60., 0.)));
        let (across, down) = grab.speed(after(34));
        assert!((across - 1875.).abs() < 1. && down == 0.);
        assert_eq!(grab.speed(after(200)), (0., 0.));
        let mut edge = Grab::new(Some(ResizeEdge::Left), at(0., 0.), (10., 10.), start);
        assert_eq!(edge.pull((11., 10.), after(8), 1.), Some((1., 0.)));
    }
}
