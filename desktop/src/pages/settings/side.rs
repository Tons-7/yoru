use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::InputState;

use super::page::{Settings, View};
use super::table::{self, LEFT_LIST};
use crate::here::alone;
use crate::look::{self, Words, u};
use crate::parts::controls::field;
use crate::parts::{TARGET, icon, on_phone, ring_inside};
use crate::state::places::Tab;

pub const HINT: &str = "Search settings";
const ABOVE: f32 = TARGET + 12.;

pub struct Side {
    changed: FocusHandle,
    tabs: Vec<(Tab, FocusHandle)>,
}

pub struct Told {
    pub view: View,
    pub changed: usize,
    pub news: usize,
    pub unseen: bool,
    pub whole: bool,
    pub tight: bool,
}

impl Told {
    fn row(&self) -> f32 {
        if self.tight { 38. } else { TARGET }
    }

    fn title(&self) -> f32 {
        if self.tight { 34. } else { 40. }
    }

    pub fn tall(&self) -> f32 {
        ABOVE + LEFT_LIST.len() as f32 * self.title() + self.order().len() as f32 * self.row()
    }

    pub fn moved(&self, now: f32, room: f32) -> f32 {
        let foot = self.foot();
        let least = (foot - room).max(0.);
        let most = (foot - 2. * self.row() - self.title() - ABOVE).max(0.);
        let most = most.max(least);
        let to = now.clamp(least, most);
        if to > 0. && to < ABOVE { ABOVE.min(most) } else { to }
    }

    fn foot(&self) -> f32 {
        let View::Tab(tab) = &self.view else { return 0. };
        let order = self.order();
        let Some(at) = order.iter().position(|one| *one == Some(*tab)) else { return 0. };
        let titles = LEFT_LIST.iter().position(|(_, tabs)| tabs.contains(tab)).map_or(0, |group| group + 1);
        ABOVE + titles as f32 * self.title() + (at + 1) as f32 * self.row()
    }

    fn order(&self) -> Vec<Option<Tab>> {
        let new = (self.news > 0).then_some(Some(Tab::New));
        let listed = LEFT_LIST.iter().flat_map(|(_, tabs)| table::listed(tabs).map(Some));
        std::iter::once(None).chain(new).chain(listed).collect()
    }

    fn stop(&self) -> Option<Tab> {
        match self.view {
            View::Tab(tab) if self.order().contains(&Some(tab)) => Some(tab),
            _ => None,
        }
    }
}

fn stepped(order: &[Option<Tab>], at: Option<Tab>, by: isize) -> Option<Option<Tab>> {
    let now = order.iter().position(|one| *one == at)?;
    order.get(now.checked_add_signed(by)?).copied()
}

impl Side {
    pub fn new(cx: &mut App) -> Self {
        Self { changed: cx.focus_handle(), tabs: Tab::ALL.into_iter().map(|tab| (tab, cx.focus_handle())).collect() }
    }

    fn handle(&self, tab: Option<Tab>) -> &FocusHandle {
        let found = tab.and_then(|tab| self.tabs.iter().find(|(one, _)| *one == tab));
        found.map_or(&self.changed, |(_, handle)| handle)
    }

    fn line(&self, tab: Option<Tab>, words: String, dot: bool, told: &Told, cx: &mut Context<Settings>) -> AnyElement {
        let look = look::of(cx).clone();
        let on = match (tab, &told.view) {
            (None, View::Changed) => true,
            (Some(tab), View::Tab(open)) => tab == *open,
            _ => false,
        };
        let (ring, over, whole) = (ring_inside(&look), look.hover_row, told.whole);
        let order = told.order();
        let count = match tab {
            None => Some(told.changed),
            Some(Tab::New) => Some(told.news),
            _ => None,
        };
        let name = count.map_or_else(|| words.clone(), |count| format!("{words}, {count}"));
        let name = SharedString::from(if dot { format!("{name}, not seen yet") } else { name });
        let ink = if on { look.on_tint } else { look.body };
        div()
            .id(SharedString::from(match tab {
                Some(tab) => format!("tab-{}", tab.word()),
                None => "tab-changed".into(),
            }))
            .role(Role::Link)
            .aria_label(name)
            .aria_selected(on)
            .track_focus(&self.handle(tab).clone().tab_stop(told.stop() == tab))
            .relative()
            .w_full()
            .min_h(u(if whole { 52. } else { told.row() }))
            .px(u(12.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(10.))
            .cursor_pointer()
            .when(on, |all| {
                let bar = div().absolute().left_0().top(u(12.)).bottom(u(12.)).w(u(3.)).rounded_full().bg(look.accent);
                all.bg(look.tint).child(bar)
            })
            .when(!on, |all| all.hover(move |all| all.bg(over)))
            .focus_visible(move |all| all.shadow(ring))
            .on_click(cx.listener(move |page, _, window, cx| page.choose(tab, window, cx)))
            .on_key_down(cx.listener(move |page, event: &KeyDownEvent, window, cx| {
                let by = match event.keystroke.key.as_str() {
                    "up" => -1,
                    "down" => 1,
                    _ => return,
                };
                cx.stop_propagation();
                if let Some(next) = stepped(&order, tab, by) {
                    page.side().handle(next).clone().focus(window, cx);
                }
            }))
            .child(icon(tab.map_or("pencil", table::icon)).size(u(20.)).text_color(look.muted))
            .child(div().flex_1().min_w_0().label_words().text_color(ink).child(words))
            .when(dot, |all| all.child(div().flex_none().size(u(8.)).rounded_full().bg(look.accent)))
            .children(
                count.map(|count| div().flex_none().small_words().text_color(look.muted).child(count.to_string())),
            )
            .when(whole, |all| all.child(icon("chevron-right").size(u(18.)).text_color(look.muted)))
            .test_support()
            .into_any_element()
    }

    pub fn draw(&self, input: &Entity<InputState>, told: &Told, cx: &mut Context<Settings>) -> gpui::Div {
        let muted = look::of(cx).muted;
        let page = cx.entity();
        let search = field("settings-search", input, HINT).icon("search").clears().on_clear(move |window, cx| {
            page.update(cx, |page, cx| page.clear(window, cx));
        });
        let changed = self.line(None, "Changed by you".into(), false, told, cx);
        let news = (told.news > 0).then(|| {
            let words = Tab::New.title().to_string();
            self.line(Some(Tab::New), words, told.unseen, told, cx)
        });
        let mut groups = Vec::new();
        for (title, tabs) in LEFT_LIST {
            let title = if title == here!(This) && on_phone() && !alone() { "Yoru" } else { title };
            let made: Vec<_> =
                table::listed(tabs).map(|tab| self.line(Some(tab), tab.title().to_string(), false, told, cx)).collect();
            groups.push(
                div()
                    .id(SharedString::from(title))
                    .role(Role::Group)
                    .aria_label(title)
                    .w_full()
                    .pt(u(if told.tight { 10. } else { 16. }))
                    .child(div().px(u(12.)).pb(u(4.)).small_words().text_color(muted).child(title))
                    .children(made),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(div().pb(u(12.)).child(search))
            .child(changed)
            .children(news)
            .children(groups)
    }

    pub fn focus(&self, view: &View, window: &mut Window, cx: &mut App) {
        let tab = match view {
            View::Tab(tab) => Some(*tab),
            _ => None,
        };
        self.handle(tab).focus(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(news: usize) -> Told {
        Told { view: View::Changed, changed: 0, news, unseen: false, whole: false, tight: false }
    }

    #[test]
    fn the_list_moves_only_as_far_as_the_open_section_needs() {
        let mut about = Told { view: View::Tab(Tab::About), ..told(0) };
        assert_eq!(about.foot(), about.tall());
        about.tight = true;
        assert_eq!(about.foot(), about.tall());
        assert_eq!(about.moved(0., about.tall()), 0.);
        assert_eq!(about.moved(0., about.tall() - 100.), 100.);
        assert_eq!(about.moved(100., about.tall() - 100.), 100.);
        assert_eq!(about.moved(0., about.tall() - 20.), ABOVE);
        let first = Told { view: View::Tab(Tab::Playback), ..told(0) };
        assert_eq!(first.moved(200., 400.), 0.);
        assert_eq!(told(0).moved(30., 400.), 0.);
    }

    #[test]
    fn the_arrows_walk_the_list_in_the_order_it_is_seen() {
        let order = told(0).order();
        assert_eq!(stepped(&order, None, 1), Some(Some(Tab::Playback)));
        assert_eq!(stepped(&order, Some(Tab::Sound), 1), Some(Some(Tab::Quality)));
        assert_eq!(stepped(&order, Some(Tab::About), 1), None);
        assert_eq!(stepped(&order, None, -1), None);
        assert_eq!(stepped(&told(3).order(), None, 1), Some(Some(Tab::New)));
    }

    #[test]
    fn the_tab_key_stops_once_in_the_list_on_the_open_part() {
        assert_eq!(told(0).stop(), None);
        assert_eq!(Told { view: View::Tab(Tab::Sound), ..told(0) }.stop(), Some(Tab::Sound));
        assert_eq!(Told { view: View::Tab(Tab::New), ..told(0) }.stop(), None);
        assert_eq!(Told { view: View::Tab(Tab::New), ..told(2) }.stop(), Some(Tab::New));
        assert_eq!(Told { view: View::Found("x".into()), ..told(2) }.stop(), None);
    }
}
