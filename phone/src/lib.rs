#![cfg_attr(not(target_os = "android"), allow(dead_code))]

mod fingers;
mod server;

#[cfg(target_os = "android")]
mod shell;
#[cfg(target_os = "android")]
mod ui;

#[cfg(target_os = "android")]
pub use shell::{
    BACK, FORWARD, NEXT, PREVIOUS, again, alert, alert_settings, alerts, alerts_blocked, app_settings, ask_frame,
    awake, brighter, broke, browse, buzz, choose_file, copy, field, float, follow, hand_over, leave, louder, near,
    on_ui, outgoing, paint, pasted, playing, push, raise, save_file, say, scene, serve_again, shape, trouble, turn,
    turns, unalert, under_drop, under_lay, under_make,
};
