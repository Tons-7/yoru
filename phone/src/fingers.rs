#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Down,
    Move,
    Up,
    Lost,
}

#[derive(Debug, Default)]
pub struct Fingers {
    count: u64,
    held: Vec<(i32, u64)>,
}

impl Fingers {
    pub fn turn(&mut self, action: i32, pointer: i32) -> Vec<(u64, Step)> {
        let place = self.held.iter().position(|(held, _)| *held == pointer);
        match (action, place) {
            (0, _) => {
                let lost = place.map(|place| (self.held.remove(place).1, Step::Lost));
                self.count += 1;
                self.held.push((pointer, self.count));
                lost.into_iter().chain([(self.count, Step::Down)]).collect()
            }
            (1, Some(place)) => vec![(self.held[place].1, Step::Move)],
            (2, Some(place)) => vec![(self.held.remove(place).1, Step::Up)],
            (3, _) => self.held.drain(..).map(|(_, id)| (id, Step::Lost)).collect(),
            _ => Vec::new(),
        }
    }
}

type Spot = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pinched {
    pub stage: Step,
    pub by: f32,
    pub at: Spot,
}

#[derive(Debug, Default)]
pub struct Pinch {
    held: Vec<(u64, Spot)>,
    wide: Option<f32>,
}

impl Pinch {
    pub fn on(&self) -> bool {
        self.held.len() > 1
    }

    fn spread(&self) -> Option<(f32, Spot)> {
        let [(_, one), (_, two), ..] = self.held[..] else { return None };
        let wide = (one.0 - two.0).hypot(one.1 - two.1).max(1.);
        Some((wide, ((one.0 + two.0) / 2., (one.1 + two.1) / 2.)))
    }

    pub fn turn(&mut self, id: u64, step: Step, at: Spot) -> Option<Pinched> {
        let place = self.held.iter().position(|(held, _)| *held == id);
        match (step, place) {
            (Step::Down, _) => {
                self.held.push((id, at));
                let (wide, at) = self.spread().filter(|_| self.held.len() == 2)?;
                self.wide = Some(wide);
                Some(Pinched { stage: Step::Down, by: 0., at })
            }
            (Step::Move, Some(place)) => {
                self.held[place].1 = at;
                let before = self.wide.filter(|_| place < 2)?;
                let (wide, at) = self.spread()?;
                self.wide = Some(wide);
                Some(Pinched { stage: Step::Move, by: wide / before - 1., at })
            }
            (Step::Up | Step::Lost, Some(place)) => {
                let (_, last) = self.held.remove(place);
                self.wide.take_if(|_| place < 2).map(|_| Pinched { stage: step, by: 0., at: last })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finger_keeps_its_number_until_it_leaves() {
        let mut fingers = Fingers::default();
        assert_eq!(fingers.turn(0, 0), [(1, Step::Down)]);
        assert_eq!(fingers.turn(0, 1), [(2, Step::Down)]);
        assert_eq!(fingers.turn(1, 0), [(1, Step::Move)]);
        assert_eq!(fingers.turn(2, 0), [(1, Step::Up)]);
        assert_eq!(fingers.turn(0, 0), [(3, Step::Down)]);
    }

    #[test]
    fn a_taken_touch_loses_every_finger() {
        let mut fingers = Fingers::default();
        fingers.turn(0, 0);
        fingers.turn(0, 1);
        assert_eq!(fingers.turn(3, 0), [(1, Step::Lost), (2, Step::Lost)]);
        assert!(fingers.turn(1, 0).is_empty() && fingers.turn(2, 1).is_empty() && fingers.turn(9, 1).is_empty());
    }

    #[test]
    fn two_fingers_pinch_until_one_of_them_leaves() {
        let mut pinch = Pinch::default();
        assert_eq!(pinch.turn(1, Step::Down, (0., 0.)), None);
        assert_eq!(pinch.turn(1, Step::Move, (10., 0.)), None);
        assert!(!pinch.on());
        let pinched = |stage, by, at| Some(Pinched { stage, by, at });
        assert_eq!(pinch.turn(2, Step::Down, (110., 0.)), pinched(Step::Down, 0., (60., 0.)));
        assert!(pinch.on());
        assert_eq!(pinch.turn(2, Step::Move, (160., 0.)), pinched(Step::Move, 0.5, (85., 0.)));
        assert_eq!(pinch.turn(3, Step::Down, (0., 90.)), None);
        assert_eq!(pinch.turn(3, Step::Move, (0., 99.)), None);
        assert_eq!(pinch.turn(1, Step::Up, (10., 0.)), pinched(Step::Up, 0., (10., 0.)));
        assert_eq!(pinch.turn(2, Step::Move, (90., 0.)), None);
        assert_eq!(pinch.turn(3, Step::Lost, (0., 0.)), None);
        assert_eq!((pinch.turn(2, Step::Up, (0., 0.)), pinch.on()), (None, false));
    }

    #[test]
    fn a_finger_that_never_left_is_let_go_before_it_lands_again() {
        let mut fingers = Fingers::default();
        fingers.turn(0, 0);
        assert_eq!(fingers.turn(0, 0), [(1, Step::Lost), (2, Step::Down)]);
    }
}
