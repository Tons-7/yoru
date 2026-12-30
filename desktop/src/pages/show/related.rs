use std::sync::Arc;

use gpui::prelude::*;
use gpui::{App, Context, Entity, KeyDownEvent, Role, SharedString, Window, div};

use super::bits::{head, padded};
use super::covers;
use super::jump::There;
use super::rail::Rail;
use super::seasons;
use super::whole::Whole;
use crate::look::u;
use crate::parts::Space;
use crate::parts::controls::toggle_pill;
use crate::rules::show::Related as Kinds;
use crate::server::shows::Franchise;

pub struct Related {
    whole: Entity<Whole>,
    rail: Rail,
    only: Option<&'static str>,
}

impl Related {
    pub fn new(whole: Entity<Whole>, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        Self { whole, rail: Rail::new(cx), only: None }
    }

    pub fn there(&self, cx: &App) -> There {
        let whole = self.whole.read(cx);
        match seasons::there(whole.id, &whole.seasons(cx), |told| !told.related.is_empty()) {
            There::Failed => There::No,
            there => there,
        }
    }

    fn told(&self, cx: &App) -> Option<Arc<Franchise>> {
        self.whole.read(cx).seasons(cx).data().cloned()
    }

    fn pick(&mut self, only: Option<&'static str>, cx: &mut Context<Self>) {
        self.only = only;
        self.rail.to_start();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.rail.key(event, cx.entity_id(), window, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let Some(told) = self.told(cx) else { return };
        let show = Kinds::of(&told.related)
            .and_then(|all| all.shown(self.only).get(self.rail.at).map(|(_, season)| covers::related(season)));
        if let Some(show) = show {
            covers::key(show, event, window, cx);
        }
    }
}

impl Render for Related {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let Some(told) = self.told(cx) else { return div() };
        let Some(all) = Kinds::of(&told.related) else { return div() };
        let shown = all.shown(self.only);
        let pills: Vec<_> = all
            .pills()
            .into_iter()
            .map(|(kind, name, count)| {
                let id = SharedString::from(format!("only-{}", kind.unwrap_or("all")));
                let view = cx.entity();
                toggle_pill(id, format!("{name} {count}"), self.only == kind)
                    .on_change(move |_, _, cx| view.update(cx, |related, cx| related.pick(kind, cx)))
            })
            .collect();
        self.rail.fill(shown.len());
        let rail = self.rail.clone();
        let tools = rail.arrows(window, cx);
        let cut = covers::cut(space, told.related.len());
        let title = all.title();
        let row = rail.draw(
            title.clone(),
            cut,
            Self::key,
            |at, on, _, cx| covers::of_season(shown[at].1, shown[at].0, cut.card, on, cx),
            window,
            cx,
        );
        div()
            .child(head(title, "", tools, space, cx))
            .when(!pills.is_empty(), |all| {
                all.child(
                    padded(space).pb(u(8.)).child(
                        div()
                            .id("kinds")
                            .role(Role::Group)
                            .aria_label("Show only")
                            .flex()
                            .flex_wrap()
                            .gap(u(8.))
                            .children(pills),
                    ),
                )
            })
            .child(row)
    }
}
