use gpui::prelude::*;
use gpui::{Context, Div, Entity, div};

use super::bits::{bad, clock, line, note, plain};
use super::desk::Desk;
use super::{keymap, marks};
use crate::look::{Look, Words as _, u};
use crate::parts::on_phone;
use crate::rules::keys::Action;
use crate::rules::skipping::{has_own_marks, none_words, part_name, source_words};
use crate::state::store;

pub const HINT: &str = "Skip times couldn't be loaded.";
const FORGET: &str = "Forget my marks";
const SURE: &str = "Press again to forget every mark";
const EDGES: &str = "Marks move onto the music's edges.";

#[derive(Default)]
pub struct Skips {
    sure: bool,
}

impl Skips {
    pub fn view<V: 'static>(
        &self,
        desk: &Entity<Desk>,
        look: &Look,
        reach: impl Fn(&mut V) -> &mut Self + Copy + 'static,
        cx: &mut Context<V>,
    ) -> Div {
        let (times, mark, open) = {
            let desk = desk.read(cx);
            (desk.skips().map(|skips| skips.look(cx)), desk.mark, desk.moment.length > 0.)
        };
        let found = times.as_ref().and_then(|times| times.data().cloned());
        let failed = matches!(times, Some(store::Look::Failed(_) | store::Look::Away));
        let ranges = found.as_ref().map(|found| found.ranges.as_slice()).unwrap_or_default();
        let finding = found.as_ref().is_none_or(|found| found.finding);
        let rows = ranges.iter().map(|range| {
            let words = format!("{} {}–{}", part_name(&range.kind), clock(range.start), clock(range.end));
            let source = source_words(&range.source).to_string();
            let row = div().flex().items_center().justify_between().gap(u(12.)).min_h(u(36.)).px(u(12.));
            row.child(div().body_words().text_color(look.text).child(words))
                .child(div().tiny_words().text_color(look.quiet).child(source))
        });
        let again = desk.clone();
        let list = div()
            .children(rows)
            .when(failed, |all| {
                all.child(bad(HINT, look)).child(plain("skips-again", "Try again", Some("refresh-cw")).does(
                    move |_, cx| {
                        again.update(cx, |desk, cx| {
                            if let Some(skips) = desk.skips() {
                                skips.again(cx);
                            }
                        });
                    },
                ))
            })
            .when(!open, |all| all.child(note("The times show here once the episode opens.", look)))
            .when(open && ranges.is_empty() && !failed, |all| all.child(note(none_words(finding), look)));
        let keys = keymap(cx);
        let (start, end) = (keys.hint(Action::MarkStart), keys.hint(Action::MarkEnd));
        let hint = match on_phone() {
            true => EDGES.to_string(),
            false => format!("Or press {start} and {end} as it plays. {EDGES}"),
        };
        let act = |run: fn(&Entity<Desk>, &mut gpui::App)| {
            let desk = desk.clone();
            move |_: &mut gpui::Window, cx: &mut gpui::App| run(&desk, cx)
        };
        let marking = match mark {
            Some(mark) => div()
                .child(note(mark.next_step(), look))
                .child(plain("mark-end", "Mark where it ends", Some("flag")).does(act(|desk, cx| {
                    marks::end(desk, cx);
                })))
                .child(plain("mark-cancel", "Cancel", Some("x")).does(act(marks::cancel))),
            None => {
                let why = (!open).then(|| gpui::SharedString::from("Once the episode is open"));
                let view = cx.weak_entity();
                let (sure, forget) = (self.sure, desk.clone());
                let forget =
                    plain("forget-marks", if sure { SURE } else { FORGET }, Some("trash")).does(move |_, cx| {
                        view.update(cx, |view, cx| {
                            reach(view).sure = !sure;
                            cx.notify();
                        })
                        .ok();
                        if sure {
                            marks::forget(&forget, cx);
                        }
                    });
                div()
                    .child(plain("mark-opening", "Mark where the opening starts", Some("flag")).off(why.clone()).does(
                        act(|desk, cx| {
                            marks::start_as(desk, Some(false), cx);
                        }),
                    ))
                    .child(plain("mark-ending", "Mark where the ending starts", Some("flag")).off(why).does(act(
                        |desk, cx| {
                            marks::start_as(desk, Some(true), cx);
                        },
                    )))
                    .when(has_own_marks(ranges), |all| all.child(forget))
            }
        };
        div().child(list).child(line(look)).child(marking).child(note(hint, look))
    }
}
