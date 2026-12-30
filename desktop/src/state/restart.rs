use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, Task};

use super::store;
use crate::server::live::Stale;

const FIRST_LOOK: Duration = Duration::from_millis(500);
const BETWEEN: Duration = Duration::from_secs(1);
const SURELY_BACK: Duration = Duration::from_secs(12);
const LATE: Duration = Duration::from_secs(90);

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
}

#[derive(Default)]
pub struct Restart {
    now: Option<(Cause, bool)>,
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

fn back(answers: bool, was_gone: bool, waited: Duration) -> bool {
    answers && (was_gone || waited >= SURELY_BACK)
}

pub fn begin(cause: Cause, cx: &mut App) {
    here(cx).update(cx, |restart, cx| restart.begin(cause, cx));
}

impl Restart {
    pub fn now(&self) -> Option<(Cause, bool)> {
        self.now
    }

    fn begin(&mut self, cause: Cause, cx: &mut Context<Self>) {
        self.now = Some((cause, false));
        cx.notify();
        let yoru = store::here(cx).read(cx).yoru().clone();
        let since = Instant::now();
        self.look = Some(cx.spawn(async move |restart, cx| {
            let mut gone = false;
            cx.background_executor().timer(FIRST_LOOK).await;
            loop {
                let yoru = yoru.clone();
                let answers = cx.background_spawn(async move { yoru.access().is_ok() }).await;
                let waited = since.elapsed();
                if back(answers, gone, waited) {
                    break;
                }
                gone |= !answers;
                let late = waited >= LATE;
                let told = restart.update(cx, |restart, cx| {
                    if restart.now != Some((cause, late)) {
                        restart.now = Some((cause, late));
                        cx.notify();
                    }
                });
                if told.is_err() {
                    return;
                }
                cx.background_executor().timer(BETWEEN).await;
            }
            let _ = restart.update(cx, |restart, cx| {
                restart.now = None;
                cx.notify();
                store::try_again(cx);
                store::make_old(Stale::everything(), cx);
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
        assert!(!back(true, false, soon));
        assert!(!back(false, true, soon));
        assert!(back(true, true, soon));
        assert!(back(true, false, SURELY_BACK));
    }
}
