use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, Window};

const EVERY: Duration = Duration::from_millis(500);

struct Seen {
    last: Instant,
    told: Instant,
    gaps: Vec<Duration>,
}

pub fn start(window: &Window, _: &App) {
    let now = Instant::now();
    follow(window, Rc::new(RefCell::new(Seen { last: now, told: now, gaps: Vec::new() })));
}

fn follow(window: &Window, seen: Rc<RefCell<Seen>>) {
    window.on_next_frame(move |window, _| {
        note(&mut seen.borrow_mut());
        follow(window, seen);
    });
}

fn note(seen: &mut Seen) {
    let now = Instant::now();
    seen.gaps.push(now - seen.last);
    seen.last = now;
    if now - seen.told < EVERY {
        return;
    }
    seen.told = now;
    let mut gaps = std::mem::take(&mut seen.gaps);
    gaps.sort_unstable();
    let at = |part: usize| gaps[(gaps.len() * part / 100).min(gaps.len() - 1)].as_secs_f64() * 1000.;
    eprintln!("frames {:>3}  apart half {:.2} most {:.2} worst {:.2} ms", gaps.len(), at(50), at(95), at(100));
}
