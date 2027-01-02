use std::sync::Arc;

use futures::StreamExt as _;
use gpui::{Context, SharedString, Task, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::Player;
use super::core::{Core, Step};
use super::errands::away;
use super::hands::JUMP;
use super::own::shape_of;
use crate::images::fetch_once;
use crate::rules::watching::By;
use crate::state::store::here;
use crate::system::playing::{Awake, Beat, Controls, Now, Press, Progress, Taskbar};
use crate::system::{post, shell};
use crate::video::Status;

pub struct Media {
    controls: Option<Controls>,
    taskbar: Option<Taskbar>,
    awake: Option<Awake>,
    cover: Cover,
    _presses: Task<()>,
}

struct Cover {
    url: SharedString,
    bytes: Option<Arc<[u8]>>,
    coming: Task<()>,
}

pub fn number_of(window: &Window) -> Option<isize> {
    if cfg!(target_os = "android") {
        return Some(0);
    }
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        RawWindowHandle::AppKit(handle) => Some(handle.ns_view.as_ptr() as isize),
        RawWindowHandle::Wayland(handle) => Some(handle.surface.as_ptr() as isize),
        RawWindowHandle::Xcb(handle) => Some(handle.window.get() as isize),
        RawWindowHandle::Xlib(handle) => Some(handle.window as isize),
        _ => None,
    }
}

fn told<T, E: std::fmt::Display>(what: &str, made: Result<T, E>) -> Option<T> {
    made.inspect_err(|error| eprintln!("{what}: {error}")).ok()
}

pub fn progress(step: &Step, status: &Status) -> Progress {
    let part = if status.length > 0. { status.seconds / status.length } else { 0. };
    match step {
        Step::Settings | Step::Finding | Step::Loading => Progress::Unknown,
        Step::Refused(_) | Step::Broken { .. } => Progress::Failed(1.),
        Step::Outside(_) | Step::Tv(_) => Progress::None,
        Step::Ready if status.playing => Progress::Going(part),
        Step::Ready => Progress::Paused(part),
    }
}

fn moves_here(step: &Step) -> bool {
    !matches!(step, Step::Outside(_) | Step::Tv(_))
}

fn keeps_on(plays: bool, ended: bool, goes_on: bool) -> bool {
    plays || goes_on && !ended
}

impl Media {
    pub fn new(window: &Window, cx: &mut Context<Player>) -> Self {
        let number = number_of(window).filter(|_| !crate::hidden());
        let (tell, mut news) = post::<Press>();
        let presses = cx.spawn(async move |player, cx| {
            while let Some(press) = news.next().await {
                if player.update(cx, |player, cx| player.media_key(press, cx)).is_err() {
                    return;
                }
            }
        });
        let mut awake = number.and_then(|_| told("staying awake", Awake::new("Playing an episode")));
        if let Some(awake) = &mut awake {
            awake.over(window);
        }
        Self {
            controls: number.and_then(|number| told("media controls", Controls::new(number, tell))),
            taskbar: number.and_then(|number| told("taskbar", Taskbar::new(number))),
            awake,
            cover: Cover { url: SharedString::default(), bytes: None, coming: Task::ready(()) },
            _presses: presses,
        }
    }

    pub fn shows_in(&mut self, window: &Window) {
        if let Some(awake) = &mut self.awake {
            awake.over(window);
        }
    }

    pub fn follow_cover(&mut self, url: SharedString, cx: &mut Context<Player>) {
        if self.controls.is_none() || self.cover.url == url {
            return;
        }
        (self.cover.url, self.cover.bytes) = (url.clone(), None);
        self.cover.coming = Task::ready(());
        if url.is_empty() {
            return;
        }
        let base = here(cx).read(cx).yoru().base().to_string();
        let got = away("media cover", move || fetch_once(&base, &url));
        self.cover.coming = cx.spawn(async move |player, cx| {
            let Ok(Some(bytes)) = got.await else { return };
            player.update(cx, |player, _| player.media.cover.bytes = Some(bytes.into())).ok();
        });
    }

    pub fn beat(&mut self, core: &Core) {
        let (status, facts) = (core.status(), core.facts());
        if let Some(controls) = &mut self.controls {
            let now = Now {
                episode: facts.line.to_string(),
                show: facts.title.to_string(),
                cover: self.cover.bytes.clone(),
                next: facts.next.is_some() && !core.room().guest(),
                previous: facts.previous.is_some() && !core.room().guest(),
                elsewhere: !moves_here(core.step()),
            };
            let beat =
                Beat { playing: status.playing, position: status.seconds, length: status.length, speed: core.speed() };
            told("media controls", controls.show(&now).and_then(|()| controls.beat(beat)));
        }
        if let Some(shape) = shell::get().and_then(|_| shape_of(core)) {
            shell::shape((shape * 1000.).round() as u32, 1000);
        }
        if let Some(taskbar) = &mut self.taskbar {
            told("taskbar", taskbar.show(progress(core.step(), &status)));
        }
        if let Some(awake) = &mut self.awake {
            let goes_on = core.goes_on() && moves_here(core.step()) && !core.asks();
            let plays = status.playing && core.tv().is_none();
            told("staying awake", awake.hold(keeps_on(plays, status.ended, goes_on)));
        }
    }
}

impl Player {
    fn media_key(&mut self, press: Press, cx: &mut Context<Self>) {
        self.touched(cx);
        match press {
            Press::Play => self.press_play(true, cx),
            Press::Pause | Press::Stop => self.press_play(false, cx),
            Press::Next => self.next(By::Media, cx),
            Press::Previous => self.previous(cx),
            Press::Forward => self.step(JUMP, cx),
            Press::Back => self.step(-JUMP, cx),
            Press::Seek(to) => self.seek_to(to, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_stays_on_while_the_next_episode_loads() {
        assert!(keeps_on(true, false, true) && keeps_on(false, false, true));
        assert!(!keeps_on(false, true, true) && !keeps_on(false, false, false));
    }

    #[test]
    fn the_screen_may_go_off_while_another_player_has_the_episode() {
        assert!(moves_here(&Step::Loading) && moves_here(&Step::Ready));
        assert!(!moves_here(&Step::Outside(crate::server::watching::Outside::default())));
    }

    #[test]
    fn the_taskbar_shows_what_the_player_does() {
        let status = Status { seconds: 30., length: 120., playing: true, ..Status::default() };
        assert_eq!(progress(&Step::Loading, &status), Progress::Unknown);
        assert_eq!(progress(&Step::Ready, &status), Progress::Going(0.25));
        assert_eq!(progress(&Step::Ready, &Status { playing: false, ..status }), Progress::Paused(0.25));
        assert_eq!(progress(&Step::Ready, &Status::default()), Progress::Paused(0.));
        let broken = Step::Broken { words: "a".into(), cause: "b".into() };
        assert_eq!(progress(&broken, &Status::default()), Progress::Failed(1.));
    }
}
