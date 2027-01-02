use gpui::prelude::*;
use gpui::{AnyElement, Context, div};

use super::Player;
use super::bits::glass;
use super::core::Step;
use super::panels::{Getting, getting};
use crate::look::Words as _;
use crate::parts::button::button;
use crate::server::system::{Install, InstallStage};
use crate::state::fetching::SetupNow;
use crate::state::store::{Change, watch};
use crate::video::NO_PLAYER;

const PART: &str = "player";
const PLAYS_AFTER: &str = "The episode starts when it's here.";

fn came(there: bool, part: Option<&Install>) -> bool {
    there && part.is_none_or(|part| part.stage == InstallStage::Done)
}

impl Player {
    pub fn follow_parts(&mut self, cx: &mut Context<Self>) {
        let step = self.core.read(cx).step();
        if !matches!(step, Step::Broken { cause, .. } if cause.contains(NO_PLAYER)) {
            self.parts = None;
            return;
        }
        let setup = self.parts.get_or_insert_with(|| watch(SetupNow, cx)).data(cx);
        let Some(setup) = setup else { return };
        let there = setup.components.iter().any(|known| known.name == PART && known.present);
        let part = setup.progress.iter().find(|part| part.component == PART);
        if came(there, part) && crate::video::has_player() {
            self.parts = None;
            self.core.update(cx, |core, cx| core.try_again(cx));
        }
    }

    fn ask_for_player(&mut self, cx: &mut Context<Self>) {
        let player = cx.weak_entity();
        Change::new(|yoru| yoru.install(PART))
            .in_line("setup")
            .failing("The download didn't start")
            .then(move |_, cx| {
                player
                    .update(cx, |player, cx| {
                        if let Some(parts) = &player.parts {
                            parts.again(cx);
                        }
                    })
                    .ok();
            })
            .send(cx);
    }

    pub fn get_player(&self, cx: &mut Context<Self>) -> (AnyElement, Option<AnyElement>) {
        let setup = self.parts.as_ref().and_then(|parts| parts.data(cx));
        let part = setup.as_ref().and_then(|setup| setup.progress.iter().find(|part| part.component == PART));
        let known = setup.as_ref().and_then(|setup| setup.components.iter().find(|known| known.name == PART));
        let size = known.map_or("", |known| known.size.trim());
        let Getting { label, under, runs } = getting("Get Yoru's player", size, part);
        let pressed = cx.listener(|player, _, _, cx| player.ask_for_player(cx));
        let button = button("get-player", label).main().tall().busy(runs).on_click(pressed);
        let words = if runs { PLAYS_AFTER.to_string() } else { under };
        let words =
            (!words.is_empty()).then(|| div().small_words().text_color(glass(0.8)).child(words).into_any_element());
        (button.into_any_element(), words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_is_here_once_its_download_is_done() {
        let part = |stage| Install { stage, ..Install::default() };
        assert!(came(true, None) && came(true, Some(&part(InstallStage::Done))));
        assert!(!came(true, Some(&part(InstallStage::Extracting))) && !came(false, None));
    }
}
