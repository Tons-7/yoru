use std::cell::Cell;
use std::rc::Rc;

use anyhow::Result;
use gpui::prelude::*;
use gpui::{AnyWindowHandle, App, Task, WindowBackgroundAppearance, WindowHandle, WindowOptions};

use super::controls::Controls;
use super::look;
use super::window::Pane;
use crate::film;

pub const OWN_FONTS: bool = false;
pub const ASSETS: look::Icons = look::Icons;

#[derive(Default)]
pub struct Inside {
    window: Rc<Cell<Option<WindowHandle<Controls>>>>,
}

impl Inside {
    pub fn begin(&self, _: &mut App) {}

    pub fn open(&self, pane: Rc<Pane>, cx: &mut App) -> Task<Result<AnyWindowHandle>> {
        let options = WindowOptions {
            titlebar: None,
            window_background: WindowBackgroundAppearance::Transparent,
            ..WindowOptions::default()
        };
        let opened = cx
            .open_window(options, move |window, cx| cx.new(|cx| Controls::new(pane.words(), pane.solid(), window, cx)));
        let window = self.window.clone();
        cx.spawn(async move |_| {
            let handle = opened.await?;
            window.set(Some(handle));
            Ok(handle.into())
        })
    }

    fn with<R: Default>(&self, cx: &mut App, work: impl FnOnce(&mut Controls, &mut gpui::Context<Controls>) -> R) -> R {
        let Some(window) = self.window.get() else { return R::default() };
        window.update(cx, |controls, _, cx| work(controls, cx)).unwrap_or_default()
    }

    pub fn look(&self, cx: &mut App) {
        self.with(cx, |controls, cx| controls.look(cx));
    }

    pub fn rest(&self, cx: &mut App) {
        self.with(cx, |controls, cx| {
            controls.give_up(cx);
            controls.rest();
        });
    }

    pub fn small(&self, _: bool, _: &mut App) {}

    pub fn left(&self, _: &mut App) {
        if film::state().open {
            film::play(false);
        }
    }

    pub fn returned(&self, _: &mut App) {}

    pub fn run(&self, on: bool) {
        film::play(on);
    }

    pub fn seek(&self, to: i64) {
        film::seek(to);
    }

    pub fn press(&self, key: i32, cx: &mut App) {
        self.with(cx, |controls, cx| controls.press(key, cx));
    }

    pub fn back(&self, cx: &mut App) -> bool {
        self.with(cx, |controls, cx| controls.give_up(cx))
    }

    pub fn elsewhere(&self, _: &mut App) -> bool {
        false
    }

    pub fn served(&self, _: Result<(), String>, _: &mut App) {}

    pub fn stopped(&self, _: &mut App) {}
}
