use gpui::prelude::*;
use gpui::{App, Context, Entity, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::bits::padded;
use super::download::Download;
use super::whole::Whole;
use crate::actions::{self, Action, Loaded, Thing};
use crate::look::{self, Words, u};
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::notice;
use crate::parts::{Space, icon};
use crate::rules::downloads::offer_card;
use crate::server::downloads::Better;
use crate::server::shows::Source;
use crate::state::fetching::{AccessNow, BetterCopies, DriveSpace};
use crate::state::store::{Look, Watch, watch};

const LIMITED: &str = "Limited info: the catalogue can't be reached.";
const OLD: &str = "This show couldn't be refreshed. You see the saved copy.";

#[derive(Clone, Debug, PartialEq)]
pub enum Say {
    Limited,
    Old,
    Better(Better),
    Unfound(String),
}

pub struct Note {
    whole: Entity<Whole>,
    download: Entity<Download>,
    copies: Watch<BetterCopies>,
    drive: Watch<DriveSpace>,
    access: Watch<AccessNow>,
}

impl Note {
    pub fn new(whole: Entity<Whole>, download: Entity<Download>, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        cx.observe(&download, |_, _, cx| cx.notify()).detach();
        let id = whole.read(cx).id;
        Self {
            whole,
            download,
            copies: watch(BetterCopies(id), cx),
            drive: watch(DriveSpace, cx),
            access: watch(AccessNow, cx),
        }
    }

    pub fn knows(&self, cx: &App) -> bool {
        !matches!(self.copies.look(cx), Look::Loading)
    }

    pub fn says(&self, cx: &App) -> Option<Say> {
        let whole = self.whole.read(cx);
        let look = whole.look(cx);
        if look.data().is_some_and(|page| page.source == Source::Corpus) {
            return Some(Say::Limited);
        }
        if matches!(look, Look::Old(..)) && look.words().is_some() {
            return Some(Say::Old);
        }
        let copies = self.copies.data(cx);
        let offer = copies.and_then(|copies| copies.iter().find(|offer| offer.anime_id == whole.id).cloned());
        offer.map(Say::Better).or_else(|| self.download.read(cx).film_unfound(cx).map(Say::Unfound))
    }

    fn again(&self, words: &'static str, tone: Tone) -> gpui::AnyElement {
        let own = self.whole.clone();
        let again = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            own.update(cx, |whole, cx| whole.page_again(cx));
        };
        notice("limited", tone, words)
            .button(button("page-again", "Try again").plain().on_click(again))
            .into_any_element()
    }

    fn better(&self, offer: &Better, cx: &App) -> gpui::AnyElement {
        let look = look::of(cx);
        let host = self.access.data(cx).is_none_or(|access| access.host);
        let card = offer_card(offer, self.drive.data(cx).as_deref(), host);
        let details = SharedString::from(format!("Better copy · SeaDex's best · {}", card.details));
        let kept = SharedString::from(card.file.clone());
        let thing: Thing = actions::Download::new(Loaded::Offer(offer.clone()), card).into();
        let run = |action: Action| {
            let thing = thing.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| actions::run(action, &thing, window, cx)
        };
        div()
            .id("better-copy")
            .role(gpui::Role::Status)
            .aria_label(details.clone())
            .min_h(u(64.))
            .pl(u(16.))
            .pr(u(8.))
            .py(u(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(12.))
            .rounded(u(12.))
            .bg(look.card)
            .when(look.outline > 0., |all| all.border_1().border_color(look.line))
            .child(icon("arrow-left-right").size(u(20.)).text_color(look.accent_text))
            .child(
                div()
                    .flex_1()
                    .min_w(u(280.))
                    .child(div().label_words().text_color(look.text).child(details))
                    .child(div().small_words().text_color(look.muted).child(kept)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(u(8.))
                    .child(button("replace", "Replace").main().on_click(run(Action::Replace)))
                    .child(button("dont-offer", "Don't offer again").plain().on_click(run(Action::DontOffer))),
            )
            .test_support()
            .into_any_element()
    }
}

impl Render for Note {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let said = self.says(cx).map(|said| match said {
            Say::Limited => self.again(LIMITED, Tone::Wait),
            Say::Old => self.again(OLD, Tone::Wait),
            Say::Better(offer) => self.better(&offer, cx),
            Say::Unfound(words) => notice("unfound", Tone::Wait, words).icon("clock").into_any_element(),
        });
        padded(space).children(said)
    }
}
