use gpui::{App, Context, SharedString, Window};

use super::sift::Line;
use super::{FOLDS, Library, files, sift};
use crate::nav;
use crate::pages::settings::own;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::rules::library::STATUSES;
use crate::state::places::Place;

const SIZES: [(&str, &str); 3] = [("small", "Small"), ("medium", "Medium"), ("large", "Large")];

impl Library {
    pub(super) fn page_menu(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        let page = cx.weak_entity();
        let nothing = self.ids.is_empty();
        items.push(
            Item::run("Select", move |_, cx| {
                page.update(cx, |page, cx| {
                    page.picked.start(None);
                    page.rebuild(cx);
                })
                .ok();
            })
            .icon("square-check")
            .off(nothing.then(|| SharedString::from("Nothing to select"))),
        );
        if self.grid {
            let now = if self.size.is_empty() { "medium" } else { self.size.as_str() };
            let size = |(value, words): (&'static str, &'static str)| {
                let page = cx.weak_entity();
                let kept = if value == "medium" { "" } else { value };
                Item::run(words, move |_: &mut Window, cx: &mut App| {
                    page.update(cx, |page, cx| page.keep_own(own::COVERS, kept, cx)).ok();
                })
                .ticked(now == value)
            };
            items.push(Item::more("Cover size", SIZES.into_iter().map(size).collect()).icon("layout-grid"));
        } else {
            items.push(Item::more("Columns", self.all_columns_items(cx)).icon("table"));
        }
        if self.sectioned() && self.roll.lines.iter().any(|line| matches!(line, Line::Head { .. })) {
            let open = self.folds.is_empty();
            let page = cx.weak_entity();
            let folds = if open { sift::write_folds(&STATUSES.into_iter().collect()) } else { String::new() };
            let words = if open { "Fold all" } else { "Open all" };
            items.push(
                Item::run(words, move |_, cx| {
                    page.update(cx, |page, cx| page.keep_own(FOLDS, &folds, cx)).ok();
                })
                .icon(if open { "chevron-up" } else { "chevron-down" }),
            );
        }
        items.push(Item::line());
        items.push(Item::more("Import and export", files::items()).icon("import"));
        items.push(
            Item::run("Statistics", |window, cx| {
                nav::open(Place::Statistics, window, cx);
            })
            .icon("chart-column"),
        );
        layers::menu("Library", items, at, window, cx);
    }
}
