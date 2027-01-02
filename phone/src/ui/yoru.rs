use std::cell::Cell;
use std::rc::Rc;

use anyhow::Result;
use gpui::{AnyWindowHandle, App, Task, Window};
use yoru_desktop::phone::{self, Press};

use crate::server;

#[derive(Default)]
pub struct Inside {
    main: Cell<u64>,
    window: Rc<Cell<Option<AnyWindowHandle>>>,
    waits: Rc<Cell<Option<String>>>,
}

impl Inside {
    pub fn begin(&self, cx: &mut App) {
        let Some((base, files)) = server::whereabouts() else { return };
        self.main.set(phone::start(&base, files, cx));
        phone::follow_colour(crate::paint, cx);
        phone::set_shell(phone::Shell {
            turn: |turn| crate::turn(turn as i32),
            turns: crate::turns,
            scene: |scene| crate::scene(scene as i32),
            shape: crate::shape,
            float: crate::float,
            awake: crate::awake,
            playing: crate::playing,
            brighter: crate::brighter,
            louder: crate::louder,
            near: || match crate::near() {
                1 => phone::Near::Yes,
                2 => phone::Near::No,
                _ => phone::Near::Asking,
            },
            again: crate::again,
            alerts: crate::alerts,
            alerts_blocked: crate::alerts_blocked,
            alert_settings: crate::alert_settings,
            app_settings: crate::app_settings,
            alert: crate::alert,
            unalert: crate::unalert,
            push: crate::push,
            hand_over: crate::hand_over,
            save: crate::save_file,
            serve: crate::serve_again,
        });
        if !phone::uses_pc() {
            crate::push("");
        }
    }

    pub fn restored(&self, cx: &mut App) {
        if self.window.get().is_none() && self.main.get() != 0 {
            self.main.set(phone::restore(cx));
        }
    }

    pub fn link(&self, link: String, cx: &mut App) {
        if self.window.get().is_some() {
            self.within(cx, |window, cx| phone::link(&link, window, cx));
        } else {
            self.waits.set(Some(link));
        }
    }

    fn within(&self, cx: &mut App, work: impl FnOnce(&mut Window, &mut App)) {
        if let Some(window) = self.window.get() {
            let _ = window.update(cx, |_, window, cx| work(window, cx));
        }
    }

    pub fn secret(&self, cx: &mut App) -> bool {
        self.window
            .get()
            .is_some_and(|window| window.update(cx, |_, window, cx| phone::secret(window, cx)).unwrap_or(false))
    }

    pub fn small(&self, small: bool, cx: &mut App) {
        self.within(cx, |window, cx| phone::small(small, window, cx));
    }

    pub fn left(&self, cx: &mut App) {
        phone::left(cx);
    }

    pub fn returned(&self, cx: &mut App) {
        phone::returned(cx);
    }

    pub fn run(&self, on: bool) {
        phone::press(if on { Press::Play } else { Press::Pause });
    }

    pub fn seek(&self, to: i64) {
        phone::press(Press::Seek(to as f64 / 1000.));
    }

    pub fn keyboard(&self, open: bool, cx: &mut App) {
        phone::keyboard(open, cx);
    }

    pub fn open(&self, cx: &mut App) -> Task<Result<AnyWindowHandle>> {
        let (opened, window, waits) = (phone::open(self.main.get(), cx), self.window.clone(), self.waits.clone());
        cx.spawn(async move |cx| {
            let handle = opened.await?;
            window.set(Some(handle));
            if let Some(link) = waits.take() {
                let _ = handle.update(cx, |_, window, cx| phone::link(&link, window, cx));
            }
            Ok(handle)
        })
    }

    pub fn press(&self, key: i32) {
        let press = match key {
            crate::BACK => Press::Back,
            crate::FORWARD => Press::Forward,
            crate::NEXT => Press::Next,
            crate::PREVIOUS => Press::Previous,
            _ => return,
        };
        phone::press(press);
    }

    pub fn back(&self, cx: &mut App) -> bool {
        self.window
            .get()
            .is_some_and(|window| window.update(cx, |_, window, cx| phone::back(window, cx)).unwrap_or(false))
    }

    pub fn elsewhere(&self, cx: &mut App) -> bool {
        let elsewhere = phone::uses_pc();
        if elsewhere {
            phone::reach_pc(cx);
        }
        elsewhere
    }

    pub fn served(&self, started: Result<(), String>, cx: &mut App) {
        phone::served(started, cx);
    }

    pub fn stopped(&self, cx: &mut App) {
        phone::stopped(cx);
    }

    pub fn network_changed(&self, cx: &mut App) {
        phone::network_changed(cx);
    }
}
