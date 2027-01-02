use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, Window, actions};
use gpui_kit::base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};

use crate::pages::people;
use crate::parts::layers;
use crate::state::fetching::PrefsOf;
use crate::state::store;

use super::{
    Bigger, CloseTab, FullScreen, GoBack, GoBrowse, GoDownloads, GoForward, GoHome, GoLibrary, GoSchedule, GoSettings,
    NewTab, NextTab, OpenSearch, PreviousTab, Refresh, ReopenTab, ShowKeys, Smaller, UsualSize,
};

actions!(yoru_menu, [Quit, HideYoru, HideOthers, ShowAll, Minimise, Zoom]);

fn in_front(cx: &mut App, work: fn(&mut Window)) {
    if let Some(window) = cx.active_window() {
        cx.defer(move |cx| {
            window.update(cx, |_, window, _| work(window)).ok();
        });
    }
}

fn keeps_running(cx: &App) -> bool {
    store::known(&PrefsOf(0), cx).is_some_and(|prefs| prefs.word("window.on_close") == "tray")
}

fn quit(cx: &mut App) {
    if keeps_running(cx) {
        return cx.quit();
    }
    let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
        return cx.quit();
    };
    cx.activate(true);
    cx.defer(move |cx| {
        let asked = window.update(cx, |_, window, cx| {
            window.activate_window();
            layers::close_all(window, cx);
            people::ask_exit(window, cx);
        });
        if asked.is_err() {
            cx.quit();
        }
    });
}

fn yoru() -> Menu {
    Menu::new("Yoru").items([
        MenuItem::action("Settings…", GoSettings),
        MenuItem::separator(),
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action("Hide Yoru", HideYoru),
        MenuItem::action("Hide Others", HideOthers),
        MenuItem::action("Show All", ShowAll),
        MenuItem::separator(),
        MenuItem::action("Quit Yoru", Quit),
    ])
}

fn file() -> Menu {
    Menu::new("File").items([
        MenuItem::action("New Tab", NewTab),
        MenuItem::action("Reopen Closed Tab", ReopenTab),
        MenuItem::separator(),
        MenuItem::action("Close Tab", CloseTab),
    ])
}

fn edit() -> Menu {
    Menu::new("Edit").items([
        MenuItem::os_action("Undo", Undo, OsAction::Undo),
        MenuItem::os_action("Redo", Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action("Cut", Cut, OsAction::Cut),
        MenuItem::os_action("Copy", Copy, OsAction::Copy),
        MenuItem::os_action("Paste", Paste, OsAction::Paste),
        MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
    ])
}

fn view() -> Menu {
    Menu::new("View").items([
        MenuItem::action("Bigger", Bigger),
        MenuItem::action("Smaller", Smaller),
        MenuItem::action("Usual Size", UsualSize),
        MenuItem::separator(),
        MenuItem::action("Refresh", Refresh),
        MenuItem::action("Full Screen", FullScreen),
    ])
}

fn go() -> Menu {
    Menu::new("Go").items([
        MenuItem::action("Back", GoBack),
        MenuItem::action("Forward", GoForward),
        MenuItem::separator(),
        MenuItem::action("Home", GoHome),
        MenuItem::action("Library", GoLibrary),
        MenuItem::action("Browse", GoBrowse),
        MenuItem::action("Schedule", GoSchedule),
        MenuItem::action("Downloads", GoDownloads),
        MenuItem::separator(),
        MenuItem::action("Search…", OpenSearch),
    ])
}

fn window() -> Menu {
    Menu::new("Window").items([
        MenuItem::action("Minimise", Minimise),
        MenuItem::action("Zoom", Zoom),
        MenuItem::separator(),
        MenuItem::action("Next Tab", NextTab),
        MenuItem::action("Previous Tab", PreviousTab),
    ])
}

fn help() -> Menu {
    Menu::new("Help").items([MenuItem::action("Keyboard Shortcuts", ShowKeys)])
}

pub fn start(cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    cx.on_action(|_: &Quit, cx| quit(cx));
    cx.on_action(|_: &HideYoru, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimise, cx| in_front(cx, |window| window.minimize_window()));
    cx.on_action(|_: &Zoom, cx| in_front(cx, |window| window.zoom_window()));
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", HideYoru, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimise, None),
        KeyBinding::new("cmd-[", GoBack, None),
        KeyBinding::new("cmd-]", GoForward, None),
        KeyBinding::new("cmd-r", Refresh, None),
        KeyBinding::new("ctrl-cmd-f", FullScreen, None),
    ]);
    cx.set_menus([yoru(), file(), edit(), view(), go(), window(), help()]);
}
