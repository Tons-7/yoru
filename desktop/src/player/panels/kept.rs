use gpui::App;

use crate::player::device;

pub fn word(key: &str, cx: &App) -> String {
    #[cfg(test)]
    return tried::word(key, cx);
    #[cfg(not(test))]
    device::of(cx).word(key).to_string()
}

pub fn on(key: &str, usual: bool, cx: &App) -> bool {
    match word(key, cx).as_str() {
        "true" => true,
        "false" => false,
        _ => usual,
    }
}

pub fn keep(key: &str, value: &str, cx: &mut App) {
    #[cfg(test)]
    tried::keep(key, value, cx);
    #[cfg(not(test))]
    device::keep(key, value, cx);
}

pub fn dock_open(cx: &App) -> bool {
    if cfg!(test) { on("dock", false, cx) } else { device::of(cx).panel_open() }
}

pub fn keep_dock(open: bool, cx: &mut App) {
    if cfg!(test) {
        keep("dock", if open { "true" } else { "false" }, cx);
    } else {
        device::keep_panel(open, cx);
    }
}

#[cfg(test)]
mod tried {
    use std::collections::HashMap;

    use gpui::{App, Global};

    #[derive(Default)]
    struct Tried(HashMap<String, String>);

    impl Global for Tried {}

    pub fn word(key: &str, cx: &App) -> String {
        cx.try_global::<Tried>().and_then(|tried| tried.0.get(key).cloned()).unwrap_or_default()
    }

    pub fn keep(key: &str, value: &str, cx: &mut App) {
        cx.default_global::<Tried>().0.insert(key.to_string(), value.to_string());
    }
}
