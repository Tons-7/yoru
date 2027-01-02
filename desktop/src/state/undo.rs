#![allow(dead_code)]

use std::time::Duration;

use gpui::{App, AppContext, Context, Entity, Global, SharedString, Task};

use super::store::{Change, here};

const PLAIN: Duration = Duration::from_secs(6);
const WITH_BUTTON: Duration = Duration::from_secs(10);
const HELD: Duration = Duration::from_secs(40);
const LEAVING: Duration = Duration::from_millis(160);
const MOST: usize = 3;
const UNDO: &str = "Undo";
const TRY_AGAIN: &str = "Try again";

type Act = Box<dyn FnOnce(&mut App)>;
type Decide = Box<dyn FnOnce(bool, &mut App)>;

enum Then {
    Nothing,
    Press(Act),
    Later(Decide),
}

pub struct Notice {
    pub id: u64,
    pub words: SharedString,
    pub bad: bool,
    pub button: Option<&'static str>,
    pub leaving: bool,
    key: String,
    then: Then,
    held: bool,
    timer: Task<()>,
}

#[derive(Default)]
pub struct Notices {
    list: Vec<Notice>,
    last: u64,
}

struct Said(Entity<Notices>);

impl Global for Said {}

pub fn start(cx: &mut App) {
    if !cx.has_global::<Said>() {
        let notices = cx.new(|_| Notices::default());
        cx.set_global(Said(notices));
    }
}

pub fn notices(cx: &App) -> Entity<Notices> {
    cx.global::<Said>().0.clone()
}

pub fn say(words: impl Into<SharedString>, cx: &mut App) -> u64 {
    add(words.into(), false, None, String::new(), Then::Nothing, cx)
}

pub fn copied(words: &'static str, cx: &mut App) {
    if !crate::system::tells_of_copies() {
        say(words, cx);
    }
}

pub fn warn(words: impl Into<SharedString>, again: Option<Act>, cx: &mut App) -> u64 {
    let button = again.is_some().then_some(TRY_AGAIN);
    add(words.into(), true, button, String::new(), again.map_or(Then::Nothing, Then::Press), cx)
}

pub fn offer(words: impl Into<SharedString>, key: &str, back: impl FnOnce(&mut App) + 'static, cx: &mut App) -> u64 {
    add(words.into(), false, Some(UNDO), key.to_string(), Then::Press(Box::new(back)), cx)
}

pub fn suggest(
    words: impl Into<SharedString>,
    button: &'static str,
    act: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) -> u64 {
    suggest_for("", words, button, act, cx)
}

pub fn suggest_for(
    key: &str,
    words: impl Into<SharedString>,
    button: &'static str,
    act: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) -> u64 {
    add(words.into(), false, Some(button), key.to_string(), Then::Press(Box::new(act)), cx)
}

pub fn later<T: Send + 'static>(change: Change<T>, words: impl Into<SharedString>, key: &str, cx: &mut App) -> u64 {
    let (words, key) = (words.into(), key.to_string());
    let (again, same_words, same_key) = (change.clone(), words.clone(), key.clone());
    let refused = change.clone();
    let begun = change
        .otherwise(move |fault, cx| {
            let (change, words, key) = (again.clone(), same_words.clone(), same_key.clone());
            let repeat = move |cx: &mut App| {
                later(change, words, &key, cx);
            };
            warn(refused.words_for(fault), Some(Box::new(repeat)), cx);
        })
        .begin(cx);
    let decide = move |undone: bool, cx: &mut App| if undone { begun.take_back(cx) } else { begun.send(cx) };
    add(words, false, Some(UNDO), key, Then::Later(Box::new(decide)), cx)
}

fn add(words: SharedString, bad: bool, button: Option<&'static str>, key: String, then: Then, cx: &mut App) -> u64 {
    let (id, pushed) = notices(cx).update(cx, |all, cx| {
        all.last += 1;
        let id = all.last;
        if button.is_none() {
            all.list.retain(|old| old.button.is_some() || old.words != words);
        }
        let stay = if button.is_some() { WITH_BUTTON } else { PLAIN };
        let timer = all.after(stay, id, Notices::ring, cx);
        all.list.push(Notice { id, words, bad, button, leaving: false, key, then, held: false, timer });
        cx.notify();
        (id, all.pushed_out(id))
    });
    if let Some(old) = pushed {
        dismiss(old, cx);
    }
    id
}

pub fn press(id: u64, cx: &mut App) {
    finish(id, true, cx);
}

pub fn dismiss(id: u64, cx: &mut App) {
    finish(id, false, cx);
}

pub fn press_newest(cx: &mut App) -> bool {
    let newest = notices(cx).read(cx).undoable().map(|notice| notice.id);
    newest.inspect(|&id| press(id, cx)).is_some()
}

pub fn bring_back(key: &str, cx: &mut App) {
    let waits = |notice: &&Notice| notice.key == key && matches!(notice.then, Then::Later(_));
    let ids: Vec<u64> = notices(cx).read(cx).list.iter().filter(waits).map(|notice| notice.id).collect();
    ids.into_iter().for_each(|id| press(id, cx));
}

pub fn withdraw(key: &str, cx: &mut App) {
    let offered = |notice: &&Notice| notice.key == key && matches!(notice.then, Then::Press(_));
    let ids: Vec<u64> = notices(cx).read(cx).list.iter().filter(offered).map(|notice| notice.id).collect();
    ids.into_iter().for_each(|id| dismiss(id, cx));
}

pub fn finish_all(cx: &mut App) {
    let ids: Vec<u64> = notices(cx).read(cx).list.iter().map(|notice| notice.id).collect();
    ids.into_iter().for_each(|id| dismiss(id, cx));
}

pub fn send_waiting(cx: &mut App) -> bool {
    let waits = |notice: &&Notice| matches!(notice.then, Then::Later(_));
    let ids: Vec<u64> = notices(cx).read(cx).list.iter().filter(waits).map(|notice| notice.id).collect();
    ids.iter().for_each(|id| dismiss(*id, cx));
    !ids.is_empty()
}

pub fn hold(id: u64, cx: &mut App) {
    notices(cx).update(cx, |all, cx| all.hold(id, true, cx));
}

pub fn let_go(id: u64, cx: &mut App) {
    notices(cx).update(cx, |all, cx| all.hold(id, false, cx));
}

fn finish(id: u64, pressed: bool, cx: &mut App) {
    let then = notices(cx).update(cx, |all, cx| {
        let timer = all.after(LEAVING, id, Notices::remove, cx);
        let notice = all.list.iter_mut().find(|notice| notice.id == id && !notice.leaving)?;
        notice.leaving = true;
        notice.timer = timer;
        cx.notify();
        Some(std::mem::replace(&mut notice.then, Then::Nothing))
    });
    match then {
        Some(Then::Press(act)) if pressed => act(cx),
        Some(Then::Later(decide)) => decide(pressed, cx),
        _ => {}
    }
}

impl Notices {
    pub fn list(&self) -> &[Notice] {
        &self.list
    }

    fn undoable(&self) -> Option<&Notice> {
        self.list.iter().rev().find(|notice| notice.button == Some(UNDO) && !notice.leaving)
    }

    fn pushed_out(&mut self, new: u64) -> Option<u64> {
        let here: Vec<_> = self.list.iter().filter(|notice| !notice.leaving && notice.id != new).collect();
        let plain = here.iter().find(|notice| notice.button.is_none()).map(|notice| notice.id);
        plain.or_else(|| Some(here.first()?.id)).filter(|_| here.len() >= MOST)
    }

    fn after(
        &self,
        wait: Duration,
        id: u64,
        then: fn(&mut Self, u64, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> Task<()> {
        let wait = cx.background_executor().timer(wait);
        cx.spawn(async move |all, cx| {
            wait.await;
            let _ = all.update(cx, |all, cx| then(all, id, cx));
        })
    }

    fn ring(&mut self, id: u64, cx: &mut Context<Self>) {
        let unseen = |notice: &Notice| notice.id == id && !matches!(notice.then, Then::Later(_));
        if here(cx).read(cx).hidden() && self.list.iter().any(unseen) {
            return self.stay(id, WITH_BUTTON, cx);
        }
        cx.defer(move |cx| dismiss(id, cx));
    }

    fn stay(&mut self, id: u64, stay: Duration, cx: &mut Context<Self>) {
        let timer = self.after(stay, id, Self::ring, cx);
        if let Some(notice) = self.list.iter_mut().find(|notice| notice.id == id && !notice.leaving) {
            notice.timer = timer;
        }
    }

    fn hold(&mut self, id: u64, on: bool, cx: &mut Context<Self>) {
        let Some(notice) = self.list.iter_mut().find(|notice| notice.id == id && notice.held != on) else { return };
        notice.held = on;
        let usual = if notice.button.is_some() { WITH_BUTTON } else { PLAIN };
        self.stay(id, if on { HELD } else { usual }, cx);
    }

    fn remove(&mut self, id: u64, cx: &mut Context<Self>) {
        self.list.retain(|notice| notice.id != id);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use gpui::TestAppContext;

    use super::*;
    use crate::server::{Client, Place};
    use crate::state::store;

    #[gpui_kit::test]
    fn leaving_sends_what_waits_for_undo_and_keeps_the_rest(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let sent = Arc::new(AtomicBool::new(false));
        cx.update(|cx| {
            store::start(Client::new(Place::at("http://127.0.0.1:9")), None, cx);
            let heard = sent.clone();
            let change = Change::<()>::new(move |_| {
                heard.store(true, Ordering::Release);
                Ok(())
            });
            later(change, "Removed", "library:1", cx);
            let kept = offer("Cleared", "feed", |_| {}, cx);
            store::put_away(cx);
            assert!(sent.load(Ordering::Acquire) && here(cx).read(cx).hidden());
            let all = notices(cx);
            let left = all.read(cx).list().iter().filter(|notice| !notice.leaving).map(|notice| notice.id);
            assert_eq!(left.collect::<Vec<_>>(), [kept]);
        });
    }
}
