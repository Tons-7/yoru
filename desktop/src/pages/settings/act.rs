use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, SharedString, Window, div};

use super::facts::{Ground, keys_of};
use super::own;
use super::table::own_row;
use crate::look::{self, Words, u};
use crate::parts::button::{Button, button};
use crate::parts::layers;
use crate::rules::options::{Kept, Row};
use crate::rules::storage::{
    LOOK_AGAIN_AFTER_CLEANING, LOOK_AGAIN_AFTER_WATCHED, over_budget_words, watched_already_words,
};
use crate::server::devices::{Access, Approval};
use crate::server::downloads::Remove;
use crate::server::live::Stale;
use crate::server::settings::Prefs;
use crate::server::{Client, Fault, Reply, Trouble};
use crate::state::fetching::{AccessNow, DeviceList, PrefsOf, StartupNow};
use crate::state::store::{self, Change};
use crate::state::undo;

pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;

const OUT_OF_FULLSCREEN: Duration = Duration::from_millis(if cfg!(target_os = "macos") { 100 } else { 80 });
const LOOKS: usize = if cfg!(target_os = "macos") { 20 } else { 1 };

pub fn put(prefs: &mut Prefs, key: &str, value: &str) {
    if value.is_empty() {
        let usual = prefs.defaults.get(key).cloned().unwrap_or_default();
        prefs.effective.insert(key.into(), usual);
        prefs.overrides.remove(key);
    } else {
        prefs.effective.insert(key.into(), value.into());
    }
}

pub fn save_pref(row: &'static str, key: &'static str, value: &str, cx: &mut App) {
    save_then(row, key, value, |_| {}, cx);
}

fn save_on(row: &'static str, key: &'static str, value: &str, ground: &Entity<Ground>, cx: &mut App) {
    let ground = ground.downgrade();
    let then = move |cx: &mut App| {
        let _ = ground.update(cx, |ground, cx| ground.after_pref(key, cx));
    };
    save_then(row, key, value, then, cx);
}

fn save_then(row: &'static str, key: &'static str, value: &str, then: impl Fn(&mut App) + 'static, cx: &mut App) {
    let (sent, shown) = (value.to_string(), value.to_string());
    Change::new(move |yoru| yoru.set_pref(0, key, &sent))
        .show::<PrefsOf>(move |ask, prefs| {
            if ask.0 == 0 || !prefs.overridden(key) {
                put(prefs, key, &shown);
            }
        })
        .in_line("settings")
        .makes_old(Stale::after_pref(key, 0))
        .then(move |_, cx| {
            own::done(row, cx);
            then(cx);
        })
        .otherwise(move |fault, cx| blamed(row, fault, format!("That didn't save. {}", fault.words), cx))
        .send(cx);
}

fn blamed(id: &str, fault: &Fault, words: String, cx: &mut App) {
    if fault.trouble == Trouble::Unreachable {
        own::blame_reach(id, words, cx);
    } else {
        own::blame(id, words, cx);
    }
}

pub fn send<T: Send + 'static>(id: &str, change: Change<T>, then: impl Fn(&T, &mut App) + 'static, cx: &mut App) {
    own::begin(id, cx);
    let (id, same) = (id.to_string(), id.to_string());
    change
        .then(move |got, cx| {
            own::done(&id, cx);
            then(got, cx);
        })
        .otherwise(move |fault, cx| blamed(&same, fault, fault.words.clone(), cx))
        .send(cx);
}

pub fn ask_yoru<T: Send + 'static>(
    id: &str,
    run: impl Fn(&Client) -> Reply<T> + Send + Sync + 'static,
    then: impl Fn(&T, &mut App) + 'static,
    cx: &mut App,
) {
    send(id, Change::new(run), then, cx);
}

fn fill_screen(window: &Window) {
    if !window.is_fullscreen() && !window.is_maximized() {
        window.zoom_window();
    }
}

pub fn window_mode(full: bool, window: &mut Window, cx: &mut App) {
    if crate::hidden() {
        return;
    }
    if window.is_fullscreen() == full {
        return fill_screen(window);
    }
    window.toggle_fullscreen();
    if full {
        return;
    }
    let (handle, timer) = (window.window_handle(), cx.background_executor().clone());
    cx.spawn(async move |cx| {
        let mut before = None;
        for _ in 0..LOOKS {
            timer.timer(OUT_OF_FULLSCREEN).await;
            let look =
                |cx: &mut App| handle.update(cx, |_, window, _| (!window.is_fullscreen()).then(|| window.bounds()));
            let Ok(now) = cx.update(look) else { return };
            if now.is_some() && now == before {
                break;
            }
            before = now;
        }
        cx.update(|cx| {
            let _ = handle.update(cx, |_, window, _| fill_screen(window));
        });
    })
    .detach();
}

fn soon(wait: i64, cx: &mut App) {
    let wait = cx.background_executor().timer(Duration::from_millis(wait.unsigned_abs()));
    cx.spawn(async move |cx| {
        wait.await;
        cx.update(|cx| store::make_old(Stale::after_download_change(), cx));
    })
    .detach();
}

fn request(id: &'static str, value: &str, ground: &Entity<Ground>, cx: &mut App) {
    let on = value == "true";
    let again = ground.downgrade();
    match id {
        "start-at-sign-in" => ask_yoru(
            id,
            move |yoru| yoru.set_startup(on),
            |got, cx| {
                let got = got.clone();
                store::amend::<StartupNow>(move |_, now| *now = got.clone(), cx);
            },
            cx,
        ),
        "start-menu" => ask_yoru(
            id,
            move |yoru| yoru.set_start_menu(on),
            |got, cx| {
                let got = got.clone();
                store::amend::<StartupNow>(move |_, now| *now = got.clone(), cx);
            },
            cx,
        ),
        "allow-devices" => ask_yoru(
            id,
            move |yoru| yoru.set_reachable(on),
            move |got, cx| {
                let got = got.clone();
                store::amend::<AccessNow>(
                    move |_, now: &mut Access| {
                        now.reachable = got.reachable;
                        now.listening = got.listening.clone();
                        now.urls = got.urls.clone();
                    },
                    cx,
                );
                let _ = again.update(cx, |ground, cx| ground.access.again(cx));
            },
            cx,
        ),
        "approval" => {
            let mode = Approval::from(value);
            ask_yoru(
                id,
                move |yoru| yoru.set_approval(mode),
                move |_, cx| {
                    store::amend::<DeviceList>(move |_, now| now.mode = mode, cx);
                    let _ = again.update(cx, |ground, cx| {
                        ground.access.again(cx);
                        if let Some(devices) = &ground.devices {
                            devices.again(cx);
                        }
                    });
                },
                cx,
            );
        }
        _ => {}
    }
}

pub fn commit(id: &'static str, value: &str, ground: &Entity<Ground>, cx: &mut App) {
    if let Some(row) = own_row(id) {
        let kept = if value == row.usual() { "" } else { value };
        match own::set(row.key, kept, cx) {
            Ok(()) => own::done(id, cx),
            Err(why) => own::blame(id, why, cx),
        }
        return;
    }
    let Some(row) = Row::find(id) else { return };
    let saves = ground.read(cx).with(cx, |facts| row.saves(value, facts));
    for (kept, value) in saves {
        match kept {
            Kept::Server(key) => save_on(id, key, &value, ground, cx),
            Kept::Device(key) => match own::set(key, &value, cx) {
                Ok(()) => own::done(id, cx),
                Err(why) => own::blame(id, why, cx),
            },
            Kept::Request(_) => request(id, &value, ground, cx),
            Kept::Nowhere => {}
        }
    }
    match id {
        "cache.budget_bytes" => soon(LOOK_AGAIN_AFTER_CLEANING, cx),
        "cache.autodelete" | "cache.autodelete_downloads" => soon(LOOK_AGAIN_AFTER_WATCHED, cx),
        _ => {}
    }
}

pub fn set(id: &'static str, value: &str, ground: &Entity<Ground>, window: &mut Window, cx: &mut App) {
    let now = ground.read(cx).entry(id, cx).map(|entry| entry.value).unwrap_or_default();
    if now == value {
        return;
    }
    if id == "window.mode" {
        window_mode(value == "fullscreen", window, cx);
    }
    match Row::find(id) {
        Some(row) if row.asks_first(&now, value) => ask_first(id, value, ground, window, cx),
        _ => commit(id, value, ground, cx),
    }
}

pub fn reset(id: &'static str, ground: &Entity<Ground>, window: &mut Window, cx: &mut App) {
    let entry = ground.read(cx).entry(id, cx);
    let Some(entry) = entry else { return };
    if id == "keyboard-shortcuts" {
        let _ = own::set(own::KEYS, "", cx);
        return;
    }
    if id == "display.theme" {
        let _ = own::set(own::WALLPAPER, "", cx);
    }
    let Some(usual) = entry.default else { return };
    let Some(row) = Row::find(id) else { return set(id, &usual, ground, window, cx) };
    let keys = keys_of(row);
    if keys.is_empty() || row.asks_first(&entry.value, &usual) {
        return set(id, &usual, ground, window, cx);
    }
    if id == "window.mode" {
        window_mode(usual == "fullscreen", window, cx);
    }
    keys.into_iter().for_each(|key| save_on(id, key, "", ground, cx));
}

struct Asked {
    words: SharedString,
    note: SharedString,
    buttons: Vec<(SharedString, bool, Run)>,
    safe: FocusHandle,
}

impl Focusable for Asked {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.safe.clone()
    }
}

impl Render for Asked {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        let made = |at: usize, words: &SharedString, red: bool, run: &Run| -> Button {
            let run = run.clone();
            let made = button(("answer", at), words.clone()).on_click(move |_, window, cx| {
                layers::close(window, cx);
                run(window, cx);
            });
            if red { made.full_red() } else { made }
        };
        let buttons: Vec<_> =
            self.buttons.iter().enumerate().map(|(at, (words, red, run))| made(at, words, *red, run)).collect();
        div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(div().body_words().text_color(look.body).child(self.words.clone()))
            .when(!self.note.is_empty(), |all| {
                all.child(div().small_words().text_color(look.muted).child(self.note.clone()))
            })
            .child(
                div()
                    .pt(u(12.))
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(u(8.))
                    .child(button("cancel", "Cancel").plain().focus(&self.safe).on_click(|_, window, cx| {
                        layers::close(window, cx);
                    }))
                    .children(buttons),
            )
    }
}

pub struct Ask {
    pub title: &'static str,
    pub words: SharedString,
    pub note: SharedString,
    pub buttons: Vec<(SharedString, bool, Run)>,
}

pub fn ask(ask: Ask, window: &mut Window, cx: &mut App) {
    let Ask { title, words, note, buttons } = ask;
    let view = cx.new(|cx| Asked { words, note, buttons, safe: cx.focus_handle() });
    layers::dialog(title, view, 480., window, cx);
}

pub fn sure(
    title: &'static str,
    words: impl Into<SharedString>,
    yes: impl Into<SharedString>,
    run: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let buttons = vec![(yes.into(), true, Rc::new(run) as Run)];
    ask(Ask { title, words: words.into(), note: SharedString::default(), buttons }, window, cx);
}

fn ask_first(id: &'static str, value: &str, ground: &Entity<Ground>, window: &mut Window, cx: &mut App) {
    let (next, ground, handle) = (value.to_string(), ground.clone(), window.window_handle());
    let save = {
        let (next, ground) = (next.clone(), ground.clone());
        Rc::new(move |_: &mut Window, cx: &mut App| commit(id, &next, &ground, cx)) as Run
    };
    match id {
        "cache.budget_bytes" => {
            let budget: i64 = next.parse().unwrap_or_default();
            own::begin(id, cx);
            Change::new(move |yoru| yoru.over_budget(budget))
                .then(move |going, cx| {
                    own::done(id, cx);
                    let (going, save) = (going.clone(), save.clone());
                    let _ = handle.update(cx, |_, window, cx| {
                        if going.episodes == 0 {
                            return save(window, cx);
                        }
                        let (words, yes) = over_budget_words(budget, going.episodes, going.bytes);
                        let buttons = vec![(yes.into(), true, save)];
                        let asked = Ask {
                            title: "Less room for watched episodes",
                            words: words.into(),
                            note: "".into(),
                            buttons,
                        };
                        ask(asked, window, cx);
                    });
                })
                .otherwise(move |_, cx| {
                    own::done(id, cx);
                    undo::warn("Couldn't check what that would delete, so nothing changed", None, cx);
                })
                .send(cx);
        }
        "cache.autodelete" => {
            let mode = Remove::from(next.as_str());
            own::begin(id, cx);
            Change::new(move |yoru| yoru.watched_to_go(mode))
                .then(move |going, cx| {
                    own::done(id, cx);
                    let (going, save) = (going.clone(), save.clone());
                    let _ = handle.update(cx, |_, window, cx| {
                        if going.episodes == 0 {
                            return save(window, cx);
                        }
                        let keep = {
                            let save = save.clone();
                            Rc::new(move |window: &mut Window, cx: &mut App| keep(id, mode, save.clone(), window, cx))
                        };
                        let words = format!("{}.", watched_already_words(going.episodes, going.bytes));
                        let keep = ("Keep them".into(), false, keep as Run);
                        let buttons = vec![("Delete them".into(), true, save), keep];
                        ask(
                            Ask { title: "Already watched episodes", words: words.into(), note: "".into(), buttons },
                            window,
                            cx,
                        );
                    });
                })
                .otherwise(move |_, cx| {
                    own::done(id, cx);
                    undo::warn("Couldn't check what's already watched, so nothing changed", None, cx);
                })
                .send(cx);
        }
        _ => {
            let words = "Kept ones already watched go now, for good.".into();
            let buttons = vec![("Delete them too".into(), true, save)];
            ask(Ask { title: "Also delete kept episodes?", words, note: "".into(), buttons }, window, cx);
        }
    }
}

fn keep(id: &'static str, mode: Remove, save: Run, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    own::begin(id, cx);
    Change::new(move |yoru| yoru.keep_watched(mode))
        .makes_old(Stale::after_download_change())
        .then(move |stay, cx| {
            own::done(id, cx);
            let save = save.clone();
            let _ = handle.update(cx, |_, window, cx| save(window, cx));
            if stay.kept_stay {
                undo::say("Kept episodes stay too now", cx);
            }
        })
        .otherwise(move |fault, cx| own::blame(id, fault.words.clone(), cx))
        .send(cx);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn an_empty_value_is_the_servers_own_default() {
        let defaults = BTreeMap::from([("playback.autoplay".to_string(), "true".to_string())]);
        let mut prefs = Prefs { effective: defaults.clone(), defaults, ..Prefs::default() };
        put(&mut prefs, "playback.autoplay", "false");
        assert!(!prefs.on("playback.autoplay"));
        put(&mut prefs, "playback.autoplay", "");
        assert!(prefs.on("playback.autoplay"));
    }
}
