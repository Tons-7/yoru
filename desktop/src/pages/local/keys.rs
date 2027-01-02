use gpui::{App, Context, KeyDownEvent, Window};

use super::list::{Line, forget_words};
use super::{LocalFiles, PER_PAGE};
use crate::nav;
use crate::parts::layers::{self, At, Question};
use crate::parts::menu::Item;
use crate::parts::{typing, walks_the_page};
use crate::rules::library::grouped;
use crate::rules::storage::file_row;
use crate::server::library::{Local, LocalFile, LocalKind};
use crate::server::live::Stale;
use crate::state::fetching::{LocalFiles as Files, LocalFolders};
use crate::state::places::{self, Place, Settings, Tab, Watch};
use crate::state::store::Change;
use crate::state::undo;

pub fn scan(cx: &mut App) {
    Change::new(|yoru| yoru.scan_local())
        .show::<LocalFolders>(|_, local: &mut Local| local.scanning = true)
        .makes_old(Stale::after_local_change())
        .failing("Couldn't scan your folders")
        .send(cx);
}

pub fn open_folders(window: &mut Window, cx: &mut App) {
    nav::open(Place::Settings(Settings::on(Tab::Library)), window, cx);
}

pub fn ask_to_forget(missing: i64, window: &mut Window, cx: &mut App) {
    let question = Question {
        title: format!("{}?", forget_words(missing)).into(),
        words: "Takes them off this list, with any matches you set. No files are deleted.".into(),
        yes: format!("Forget {}", grouped(missing)).into(),
        no: "Cancel".into(),
        red: true,
    };
    let run = |window: &mut Window, cx: &mut App| {
        let handle = window.window_handle();
        Change::new(|yoru| yoru.forget_missing_files())
            .makes_old(Stale::after_local_change())
            .failing("Couldn't forget them")
            .then(move |forgotten: &i64, cx| {
                undo::say(format!("Forgot {} missing", grouped(*forgotten)), cx);
                let _ = handle.update(cx, |_, window, cx| {
                    let place = nav::tabs(window, cx, |tabs| tabs.entry().place.clone());
                    if matches!(place, Some(Place::Local(local)) if local.kind == LocalKind::Missing) {
                        nav::change(Place::Local(places::Local::default()), window, cx);
                    }
                });
            })
            .send(cx);
    };
    layers::ask(question, run, window, cx);
}

pub fn plays(file: &LocalFile) -> Option<Watch> {
    (file.anime_id != 0 && file.episode != 0).then(|| Watch::new(file.anime_id, file.episode))
}

impl LocalFiles {
    pub(super) fn go(&mut self, key: &str, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(last) = self.files.len().checked_sub(1) else { return false };
        let now = self.at.and_then(|id| self.files.iter().position(|file| file.id == id)).unwrap_or(0);
        let page = ((self.roll.room() / self.row_tall()).floor() as usize).max(2) - 1;
        let to = match key {
            "up" => now.saturating_sub(1),
            "down" => (now + 1).min(last),
            "pageup" => now.saturating_sub(page),
            "pagedown" => (now + page).min(last),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        let from = self.files[now].id;
        self.at = Some(self.files[to].id);
        if shift {
            let ids = self.ids();
            self.picked.stepped(&from, &self.files[to].id, &ids);
            self.rebuild(cx);
        }
        self.bring(to, window, cx);
        true
    }

    pub(super) fn bring(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.roll.lines.iter().position(|line| *line == Line::File(at));
        if let Some(line) = line {
            let foot = self.below + if self.picked.on { super::PICKING } else { 0. };
            self.roll.bring(line, 0., foot, cx.entity_id(), window, cx);
        }
    }

    pub(super) fn first_file(&self) -> Option<i64> {
        let line = self.roll.at(self.roll.scrolled() + self.row_tall() / 2.)?;
        let file = self.roll.lines[line..].iter().find_map(|line| match line {
            Line::File(at) => self.files.get(*at),
            _ => None,
        });
        file.map(|file| file.id)
    }

    pub(super) fn ids(&self) -> Vec<i64> {
        self.files.iter().map(|file| file.id).collect()
    }

    pub(super) fn file(&self, id: i64) -> Option<&LocalFile> {
        self.files.iter().find(|file| file.id == id)
    }

    pub(super) fn row_menu(&self, id: i64, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.file(id).cloned() else { return };
        let told = file_row(&file);
        let mut items = Vec::new();
        if let Some(watch) = plays(&file) {
            let sign = if file.missing { "globe" } else { "play" };
            let play = Item::run(told.play, move |window, cx| nav::play(watch.clone(), window, cx));
            items.push(play.icon(sign).keys("P"));
            let show = file.anime_id;
            let go = move |window: &mut Window, cx: &mut App| {
                nav::open(Place::Show(show), window, cx);
            };
            items.push(Item::run("Go to show", go).icon("tv"));
        }
        let page = cx.weak_entity();
        let assign = move |window: &mut Window, cx: &mut App| {
            page.update(cx, |page, cx| page.assign(id, window, cx)).ok();
        };
        items.push(Item::run(told.change, assign).icon("pencil").keys("Enter"));
        let page = cx.weak_entity();
        let select = move |_: &mut Window, cx: &mut App| {
            page.update(cx, |page, cx| {
                page.picked.start(Some(id));
                page.rebuild(cx);
            })
            .ok();
        };
        items.push(Item::run("Select", select).icon("square-check"));
        if self.host(cx) {
            let path = file.path.clone();
            items.push(Item::line());
            items.push(
                Item::run("Copy the path", move |_, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
                    undo::copied("Copied the path", cx);
                })
                .icon("copy"),
            );
        }
        layers::menu(told.name, items, at, window, cx);
    }

    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.assign.is_some() {
            self.stop_assigning(window, cx);
        } else if self.picked.on {
            self.picked.stop();
            self.rebuild(cx);
        } else {
            return cx.propagate();
        }
        cx.notify();
    }

    pub(super) fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let all = held.secondary(cx) && !held.alt && !held.shift && key == "a";
        let walks = walks_the_page(&event.keystroke) && !typing(window);
        if (all || walks) && self.assign.is_none() && !self.files.is_empty() {
            self.focus.focus(window, cx);
        } else if !self.focus.is_focused(window) {
            return;
        }
        if self.at.is_none() {
            self.at = self.first_file();
        }
        let ids = self.ids();
        if self.picked.key(&event.keystroke, self.at.as_ref(), &ids) {
            if all {
                self.take_all(cx);
            }
            self.rebuild(cx);
            return cx.stop_propagation();
        }
        let bare = !held.control && !held.platform && !held.alt;
        if bare && self.go(key, held.shift, window, cx) {
            cx.notify();
            return cx.stop_propagation();
        }
        let Some(file) = self.at.and_then(|id| self.file(id)).cloned().filter(|_| bare && !held.shift) else { return };
        match key {
            "enter" => self.assign(file.id, window, cx),
            "p" => match plays(&file) {
                Some(watch) => nav::play(watch, window, cx),
                None => return,
            },
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn show_kind(&mut self, kind: LocalKind, window: &mut Window, cx: &mut Context<Self>) {
        nav::change(Place::Local(places::Local { kind, page: 0 }), window, cx);
    }

    pub(super) fn ask_of(&self, page: usize) -> Files {
        Files(0, self.kind, page as i64, PER_PAGE)
    }
}
