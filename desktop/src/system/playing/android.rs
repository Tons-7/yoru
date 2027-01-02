use std::time::Instant;

use anyhow::Result;

use super::super::{Post, shell};
use super::{Beat, Now, Press, Progress};

pub struct Controls {
    now: Option<Now>,
    told: Option<(Beat, Instant)>,
    fresh: bool,
}

impl Controls {
    pub fn new(_: isize, post: Post<Press>) -> Result<Self> {
        shell::hear(Some(post));
        Ok(Self { now: None, told: None, fresh: false })
    }

    pub fn show(&mut self, now: &Now) -> Result<()> {
        if self.now.as_ref() != Some(now) {
            self.now = Some(now.clone());
            self.fresh = true;
        }
        Ok(())
    }

    pub fn beat(&mut self, beat: Beat) -> Result<()> {
        let beat = beat.sound();
        let known = self.told.is_some_and(|(told, at)| !beat.news_after(&told, at.elapsed()));
        let Some(now) = self.now.as_ref().filter(|_| self.fresh || !known) else { return Ok(()) };
        let (title, show) = now.lines();
        if let Some(shell) = shell::get() {
            (shell.playing)(&shell::Playing {
                open: true,
                playing: beat.playing,
                elsewhere: now.elsewhere,
                at: beat.position,
                length: beat.length,
                speed: beat.speed,
                title: title.to_string(),
                show: show.to_string(),
                next: now.next,
                previous: now.previous,
                cover: now.picture().and(now.cover.clone()),
            });
        }
        self.fresh = false;
        self.told = Some((beat, Instant::now()));
        Ok(())
    }

    pub fn clear(&mut self) {
        (self.now, self.told, self.fresh) = (None, None, false);
        if let Some(shell) = shell::get() {
            (shell.playing)(&shell::Playing::default());
        }
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        shell::hear(None);
        self.clear();
    }
}

pub struct Taskbar;

impl Taskbar {
    pub fn new(_: isize) -> Result<Self> {
        Ok(Self)
    }

    pub fn show(&mut self, _: Progress) -> Result<()> {
        Ok(())
    }
}

pub struct Awake {
    held: bool,
}

impl Awake {
    pub fn new(_: &str) -> Result<Self> {
        Ok(Self { held: false })
    }

    pub fn hold(&mut self, on: bool) -> Result<()> {
        if std::mem::replace(&mut self.held, on) != on
            && let Some(shell) = shell::get()
        {
            (shell.awake)(on);
        }
        Ok(())
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        let _ = self.hold(false);
    }
}
