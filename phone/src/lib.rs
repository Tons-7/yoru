#![cfg_attr(not(target_os = "android"), allow(dead_code))]

mod news;
mod server;

#[cfg(target_os = "android")]
mod film;
#[cfg(target_os = "android")]
mod shell;
#[cfg(target_os = "android")]
mod ui;

#[cfg(target_os = "android")]
#[allow(unused_imports)]
pub use shell::{
    BACK, FORWARD, NEXT, PREVIOUS, ask_frame, awake, brighter, broke, browse, buzz, copy, fade, field, float, follow,
    leave, louder, on_ui, paint, pasted, raise, say, scene, shape, title, trouble, turn, under_drop, under_lay,
    under_make,
};
#[cfg(all(target_os = "android", feature = "app"))]
pub use shell::{
    again, alert, alert_settings, alerts, alerts_blocked, hand_over, near, playing, push, serve_again, turns, unalert,
};
