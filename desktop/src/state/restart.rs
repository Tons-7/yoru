use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, Task};

use super::fetching::UpdateNow;
use super::store;
use crate::server::live::Stale;
use crate::server::system::UpdateStage;

const FIRST_LOOK: Duration = Duration::from_millis(200);
const BETWEEN: Duration = Duration::from_millis(300);
const SURELY_BACK: Duration = Duration::from_secs(12);
const LATE: Duration = Duration::from_secs(90);
const FULL: Duration = Duration::from_millis(500);
const YOUNG: f64 = 3.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Update,
    Restore,
    Move,
}

impl Cause {
    pub fn words(self, late: bool) -> (&'static str, &'static str) {
        match (late, self) {
            (false, Self::Update) => ("Updating Yoru", "Back in a few seconds."),
            (false, Self::Restore) => ("Restoring your backup", "Yoru restarts and is back in a few seconds."),
            (false, Self::Move) => ("Moving Yoru's data", "Yoru restarts and is back in a few seconds."),
            (true, Self::Update) => (
                "Yoru hasn't come back",
                "Exit and start Yoru again. It falls back to the previous version if the new one fails.",
            ),
            (true, _) => ("Yoru hasn't come back", "Exit and start Yoru again. Your data is safe."),
        }
    }

    pub fn steps(self) -> &'static [&'static str] {
        match self {
            Self::Update => &["Download", "Install", "Start"],
            Self::Restore => &["Restore", "Start"],
            Self::Move => &["Move", "Start"],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    #[default]
    Works,
    Starts,
    Back,
}

impl Step {
    pub fn of(self, cause: Cause) -> usize {
        let first = cause.steps().len() - 2;
        first + self as usize
    }

    pub fn share(self, cause: Cause, passed: Duration) -> f32 {
        let each = 1. / cause.steps().len() as f32;
        let begun = self.of(cause) as f32 * each;
        let nears = 1. - (-passed.as_secs_f32() / 2.5).exp();
        if self == Self::Back { 1. } else { begun + each * 0.9 * nears }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Now {
    pub cause: Cause,
    pub late: bool,
    pub step: Step,
    pub since: Instant,
}

#[derive(Default)]
pub struct Restart {
    now: Option<Now>,
    look: Option<Task<()>>,
}

struct Held(Entity<Restart>);

impl Global for Held {}

pub fn here(cx: &mut App) -> Entity<Restart> {
    if let Some(held) = cx.try_global::<Held>() {
        return held.0.clone();
    }
    let made = cx.new(|_| Restart::default());
    cx.set_global(Held(made.clone()));
    made
}

fn back(up: Option<Option<f64>>, was_gone: bool, installs: bool, waited: Duration) -> bool {
    let Some(up) = up else { return false };
    let new = up.is_some_and(|up| up < waited.as_secs_f64() + YOUNG);
    new || was_gone || waited >= SURELY_BACK && !installs
}

pub fn begin(cause: Cause, cx: &mut App) {
    here(cx).update(cx, |restart, cx| restart.begin(cause, cx));
}

impl Restart {
    pub fn now(&self) -> Option<Now> {
        self.now
    }

    fn goes(&mut self, step: Step, late: bool, cx: &mut Context<Self>) {
        let Some(now) = &mut self.now else { return };
        if now.step != step {
            (now.step, now.since) = (step, Instant::now());
            cx.notify();
        }
        if now.late != late {
            now.late = late;
            cx.notify();
        }
    }

    fn begin(&mut self, cause: Cause, cx: &mut Context<Self>) {
        let since = Instant::now();
        self.now = Some(Now { cause, late: false, step: Step::Works, since });
        cx.notify();
        let yoru = store::here(cx).read(cx).yoru().clone();
        self.look = Some(cx.spawn(async move |restart, cx| {
            let mut gone = false;
            cx.background_executor().timer(FIRST_LOOK).await;
            loop {
                let yoru = yoru.clone();
                let up = cx.background_spawn(async move { yoru.health().ok().map(|health| health.up) }).await;
                let waited = since.elapsed();
                let stage = cx.update(|cx| store::known(&UpdateNow, cx).map(|update| update.stage));
                let stage = stage.filter(|_| cause == Cause::Update && !gone && up.is_some());
                if stage == Some(UpdateStage::Failed) {
                    let _ = restart.update(cx, |restart, cx| {
                        restart.now = None;
                        cx.notify();
                    });
                    return;
                }
                let installs = stage == Some(UpdateStage::Restarting);
                if back(up, gone, installs, waited) {
                    break;
                }
                gone |= up.is_none();
                let step = if gone { Step::Starts } else { Step::Works };
                let late = waited >= LATE && !installs;
                if restart.update(cx, |restart, cx| restart.goes(step, late, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(BETWEEN).await;
            }
            let _ = restart.update(cx, |restart, cx| {
                restart.goes(Step::Back, false, cx);
                store::try_again(cx);
                store::make_old(Stale::everything(), cx);
            });
            cx.background_executor().timer(FULL).await;
            let _ = restart.update(cx, |restart, cx| {
                restart.now = None;
                cx.notify();
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_back_only_after_it_was_gone() {
        let soon = Duration::from_secs(1);
        assert!(!back(Some(None), false, false, soon));
        assert!(!back(None, true, false, soon));
        assert!(back(Some(None), true, false, soon));
        assert!(back(Some(None), false, false, SURELY_BACK));
    }

    #[test]
    fn a_slow_install_is_not_taken_for_the_new_one() {
        assert!(!back(Some(Some(900.)), false, true, SURELY_BACK));
        assert!(!back(Some(None), false, true, LATE));
        assert!(back(Some(Some(0.3)), false, true, SURELY_BACK));
    }

    #[test]
    fn a_yoru_that_only_just_started_is_the_new_one() {
        let soon = Duration::from_secs(1);
        assert!(back(Some(Some(0.3)), false, false, soon));
        assert!(!back(Some(Some(900.)), false, false, soon));
    }

    #[test]
    fn the_bar_only_goes_on_and_is_full_when_yoru_is_back() {
        for cause in [Cause::Update, Cause::Restore, Cause::Move] {
            let mut last = 0.;
            for step in [Step::Works, Step::Starts, Step::Back] {
                for passed in [0, 1, 5, 60] {
                    let share = step.share(cause, Duration::from_secs(passed));
                    assert!(share >= last && share <= 1., "{cause:?} {step:?} {passed}: {share}");
                    last = share;
                }
            }
            assert_eq!(last, 1.);
            assert_eq!(Step::Back.of(cause), cause.steps().len());
        }
        assert!(Step::Works.share(Cause::Update, Duration::ZERO) > 0.3);
    }
}
