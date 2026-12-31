use gpui::prelude::*;
use gpui::{App, Context, Window};

use super::Frame;
use crate::nav;
use crate::parts::{DOCK_ROOM, Space, docked, on_phone};
use crate::player::phone::SMALL_ROOM;
use crate::player::small::{picture_size, room_below, viewport};
use crate::player::trailer::{Shut, Trailer};
use crate::player::{Closed, Player, device};
use crate::state::tabs::{Shape, Video};
use crate::video::{Source, Voice, Wanted, WithDub};

impl Frame {
    pub fn room_below(&self, window: &Window, cx: &App) -> f32 {
        let small = |video: &&Video| video.window == self.id && video.shape == Shape::Small;
        let bar = if docked() { DOCK_ROOM } else { 0. };
        let video = nav::yoru(cx).read(cx).desk.video().filter(small);
        video.map_or(bar, |_| {
            if on_phone() {
                return bar + SMALL_ROOM;
            }
            let (device, whole) = (device::of(cx), viewport(window));
            let size = picture_size(device.small_wide(), Space::of(window).class, whole);
            room_below(device.corner(), size, whole.0).max(bar)
        })
    }

    pub fn settle_trailer(&mut self, moved: bool, window: &mut Window, cx: &mut Context<Self>) {
        let asked = nav::yoru(cx).read(cx).trailer.clone().filter(|(id, _)| *id == self.id).map(|(_, clip)| clip);
        if asked.is_some() && moved {
            return window.defer(cx, |window, cx| nav::trailer(None, window, cx));
        }
        let Some(clip) = asked else {
            if self.trailer.take().is_some() {
                self.focus_page(window, cx);
            }
            return;
        };
        if self.trailer.as_ref().is_some_and(|trailer| trailer.read(cx).clip == clip) {
            return;
        }
        if let (Some((entry, _)), Some(focus)) = (&self.shown, window.focused(cx)) {
            self.left.insert(*entry, focus);
        }
        cx.defer(crate::player::pause);
        let trailer = cx.new(|cx| Trailer::new(clip, window, cx));
        cx.subscribe_in(&trailer, window, |_, _, _: &Shut, window, cx| {
            window.defer(cx, |window, cx| nav::trailer(None, window, cx));
        })
        .detach();
        self.trailer = Some(trailer);
    }

    pub fn settle_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let video = nav::yoru(cx).read(cx).desk.video().filter(|video| video.window == self.id).cloned();
        let full = video.as_ref().is_some_and(|video| video.shape == Shape::Full);
        self.toasts.update(cx, |toasts, cx| toasts.over_video(full, cx));
        let Some(video) = video else {
            if self.player.take().is_some() {
                self.focus_page(window, cx);
            }
            return;
        };
        let here = window.window_handle();
        if let Some(player) = self.player.clone() {
            return cx.defer(move |cx| {
                let _ = here.update(cx, |_, window, cx| {
                    player.update(cx, |player, cx| player.open(video.watch, window, cx));
                });
            });
        }
        let player = match std::env::var("YORU_VIDEO") {
            Ok(url) if !url.is_empty() => cx.new(|cx| Player::new("Video".into(), address(url), window, cx)),
            _ => cx.new(|cx| Player::watch(video.watch, window, cx)),
        };
        cx.subscribe(&player, move |_, _, _: &Closed, cx| {
            cx.defer(move |cx| {
                let _ = here.update(cx, |_, window, cx| nav::stop(window, cx));
            });
        })
        .detach();
        self.player = Some(player);
    }
}

fn address(url: String) -> Source {
    let volume = if crate::hidden() { 0. } else { 1. };
    let wanted = Wanted { languages: vec!["en".into()], with_dub: WithDub::Signs, voice: Voice::Either };
    Source { url, headers: String::new(), volume, wanted }
}
