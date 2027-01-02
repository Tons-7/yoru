use gpui::prelude::*;
use gpui::{App, ClickEvent, Context, Div, Hsla, Role, Stateful, div, linear_color_stop, linear_gradient};
use gpui_kit::TestSupportExt as _;

use super::Frame;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::parts::motion::Spot;
use crate::parts::{BAR, RAIL, TARGET, docked, icon, on_phone, ring_inside};
use crate::state::places::Section;

const SHADE: f32 = 116.;
const WORDS: f32 = 12.;
const LEAST_WORDS: f32 = 10.5;
const LONGEST_WORD: f32 = 67.;
const OPEN_WORD: f32 = 50.;

pub fn lit(look: &Look) -> Hsla {
    if look.plain { look.accent } else { look.accent.opacity(0.24) }
}

pub fn round() -> f32 {
    if docked() { 14. } else { 12. }
}

fn word_size(tab: f32, open: bool) -> Option<f32> {
    let size = (WORDS * tab / LONGEST_WORD).min(WORDS);
    match size >= LEAST_WORDS {
        true => Some(size),
        false => (open && tab >= OPEN_WORD).then_some(LEAST_WORDS),
    }
}

fn name(section: Section) -> &'static str {
    match section {
        Section::Home => "Home",
        Section::Library => "Library",
        Section::Browse => "Browse",
        Section::Schedule => "Schedule",
        Section::Downloads => "Downloads",
        Section::Settings => "Settings",
    }
}

impl Frame {
    pub fn rail_box(&self, name: &'static str, face: &'static str, open: bool, stage: bool, cx: &App) -> Stateful<Div> {
        let look = look::of(cx);
        let (ink, words) = match (open, look.plain) {
            (true, true) => (look.on_accent, look.on_accent),
            (true, false) => (look.accent_text, look.text),
            (false, _) if stage => (look.body, look.body),
            (false, _) => (look.muted, look.muted),
        };
        let (over, press) = (gpui::white().opacity(0.06), gpui::white().opacity(0.12));
        let plain = look.plain;
        div()
            .relative()
            .id(name)
            .role(Role::Link)
            .aria_label(name)
            .aria_selected(open)
            .tab_index(0)
            .map(|item| match (on_phone(), docked()) {
                (true, true) => item.flex_1().min_w_0(),
                (true, false) => item.w(u(72.)).flex_shrink(1.).min_h(u(TARGET)),
                _ => item.w(u(72.)),
            })
            .h(u(if docked() || on_phone() { 52. } else { 60. }))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(u(if docked() || on_phone() { 2. } else { 4. }))
            .rounded(u(round()))
            .cursor_pointer()
            .when(!open && !plain, |item| item.hover(|item| item.bg(over)).active(|item| item.bg(press)))
            .focus_visible(|item| item.shadow(ring_inside(look)))
            .child(icon(face).size(u(22.)).text_color(ink))
            .children(
                word_size(self.tab_wide.get(), open).map(|size| {
                    div().tiny_words().text_size(u(size)).whitespace_nowrap().text_color(words).child(name)
                }),
            )
    }

    pub fn rail_item(
        &self,
        section: Section,
        stage: bool,
        spot: &Spot,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = nav::yoru(cx).read(cx).tabs(self.id).open().section() == Some(section);
        let press_on = cx.listener(move |frame: &mut Self, event: &ClickEvent, window, cx| {
            let how = nav::how(event, cx);
            frame.go(section, how, window, cx);
        });
        let press_off = cx.listener(move |frame: &mut Self, event: &ClickEvent, window, cx| {
            if event.is_middle_click() {
                frame.go(section, nav::how(event, cx), window, cx);
            }
        });
        let mark = match section {
            Section::Downloads => Some(self.stuck.clone().into_any_element()),
            Section::Settings => Some(self.fresh.clone().into_any_element()),
            _ => None,
        };
        self.rail_box(name(section), section.place().icon(), open, stage, cx)
            .when(open, |item| item.child(spot.here()))
            .on_click(press_on)
            .on_aux_click(press_off)
            .children(
                mark.map(|mark| div().absolute().top(u(if docked() { 5. } else { 8. })).right(u(18.)).child(mark)),
            )
            .test_support()
    }

    pub fn rail(&self, stage: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.tab_wide.set(f32::INFINITY);
        let spot = Spot::default();
        let look = look::of(cx);
        let mark = spot.mark(lit(look), round());
        let (page, plain) = (look.page, look.plain);
        let items: Vec<_> = Section::ALL
            .into_iter()
            .filter(|section| *section != Section::Settings)
            .map(|section| self.rail_item(section, stage, &spot, cx))
            .collect();
        let shade =
            linear_gradient(90., linear_color_stop(page.opacity(0.86), 0.4), linear_color_stop(page.opacity(0.), 1.));
        div()
            .id("rail")
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(u(RAIL))
            .track_focus(&self.rail_focus)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .block_mouse_except_scroll()
            .when(stage && !plain, |rail| {
                rail.child(div().absolute().left_0().top_0().bottom_0().w(u(SHADE)).bg(shade))
            })
            .when(!stage || plain, |rail| rail.bg(page))
            .child(
                div()
                    .relative()
                    .size_full()
                    .pt(u(BAR + if on_phone() { 2. } else { 8. }))
                    .pb(u(8.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(u(if on_phone() { 2. } else { 4. }))
                    .child(mark)
                    .children(items)
                    .children(self.room_item(stage, cx))
                    .when(!on_phone(), |rail| {
                        rail.child(div().flex_1()).child(self.rail_item(Section::Settings, stage, &spot, cx))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_shrink_a_little_and_then_only_the_open_tab_keeps_its_own() {
        assert_eq!(word_size(f32::INFINITY, false), Some(WORDS));
        assert_eq!(word_size(70., false), Some(WORDS));
        assert!(word_size(63., false).is_some_and(|size| size < WORDS && size >= LEAST_WORDS));
        assert_eq!(word_size(57., false), None);
        assert_eq!(word_size(57., true), Some(LEAST_WORDS));
        assert_eq!(word_size(39., true), None);
    }
}
