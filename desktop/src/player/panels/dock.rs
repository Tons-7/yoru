use gpui::prelude::*;
use gpui::{App, Context, Div, Entity, FocusHandle, Focusable, Role, Window, div, relative};
use gpui_kit::TestSupportExt as _;

use super::about::About;
use super::bits::more;
use super::chat::{Chat, Hide, unread_words};
use super::desk::{Desk, Do, this_one};
use super::kept;
use super::room::{self, CHAT, Session};
use crate::look::{self, Look, u};
use crate::nav;
use crate::pages::episodes::Episodes;
use crate::parts::button::icon_button;
use crate::parts::controls::segments;
use crate::parts::{keyboard_open, on_phone};
use crate::server::library::Pick;
use crate::server::room_board::Status;
use crate::state::tabs::Shape;

const ROOMY: f32 = 350.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    Chat,
    #[default]
    Episodes,
    About,
}

pub struct Dock {
    desk: Entity<Desk>,
    session: Entity<Session>,
    chat: Entity<Chat>,
    about: Entity<About>,
    list: Option<(i64, Entity<Episodes>)>,
    focus: FocusHandle,
    before: Option<FocusHandle>,
    open: bool,
    tab: Tab,
    inside: bool,
    must: bool,
    fold: bool,
    stays: bool,
    away: bool,
    above: f32,
}

fn tab_after(tab: Tab, was_inside: bool, inside: bool, wants_chat: bool) -> Tab {
    match (was_inside, inside) {
        (false, true) if wants_chat => Tab::Chat,
        (_, false) if tab == Tab::Chat => Tab::Episodes,
        _ => tab,
    }
}

fn tab_shown(tab: Tab, lone: bool) -> Tab {
    if lone && tab == Tab::Episodes { Tab::About } else { tab }
}

fn news_to_read(status: Status) -> bool {
    matches!(status, Status::Pending | Status::Refused | Status::Unseated)
}

impl Focusable for Dock {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dock {
    pub fn new(desk: Entity<Desk>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = room::session(cx);
        let chat = cx.new(|cx| Chat::new(desk.clone(), window, cx));
        let about = cx.new(|cx| About::new(desk.clone(), cx));
        cx.observe_in(&desk, window, |dock, _, window, cx| dock.follow(window, cx)).detach();
        cx.observe(&session, |dock, _, cx| dock.look(cx)).detach();
        cx.subscribe_in(&chat, window, |dock, _, _: &Hide, window, cx| {
            if dock.chatting() {
                dock.toggle_chat(window, cx);
            }
        })
        .detach();
        let left = session.clone();
        let leave = |session: &mut Session, cx: &mut Context<Session>| {
            session.set_in_sight(false);
            session.set_seeing(false, cx);
        };
        cx.on_release(move |_, cx| left.update(cx, leave)).detach();
        if let Some(yoru) = nav::known(cx) {
            cx.observe(&yoru, |dock, _, cx| dock.tell(cx)).detach();
        }
        let mut dock = Self {
            desk,
            session,
            chat,
            about,
            list: None,
            focus: cx.focus_handle(),
            before: None,
            open: kept::dock_open(cx),
            tab: Tab::Episodes,
            inside: false,
            must: false,
            fold: false,
            stays: false,
            away: false,
            above: 0.,
        };
        dock.follow(window, cx);
        dock.look(cx);
        dock
    }

    pub fn open(&self) -> bool {
        self.open || self.stays
    }

    pub fn stay(&mut self, stays: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stays = stays;
        if let Some((_, list)) = &self.list {
            list.update(cx, |list, _| list.on_page = stays);
        }
        cx.defer_in(window, |dock, window, cx| dock.follow(window, cx));
        self.tell(cx);
        cx.notify();
    }

    pub fn put_away(&mut self, away: bool, cx: &mut Context<Self>) {
        self.away = away;
        self.tell(cx);
    }

    pub fn starts_at(&mut self, above: f32, cx: &mut Context<Self>) {
        self.above = above;
        cx.notify();
    }

    pub fn focused(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    fn lone(&self, cx: &App) -> bool {
        self.desk.read(cx).playing.lone
    }

    fn shown(&self, cx: &App) -> Tab {
        tab_shown(self.tab, self.lone(cx))
    }

    pub fn chatting(&self) -> bool {
        self.open() && self.tab == Tab::Chat
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open() {
            return;
        }
        let playing = self.desk.read(cx).playing.pick();
        if playing.anime_id == 0 {
            return;
        }
        if let Some((show, list)) = &self.list
            && *show == playing.anime_id
        {
            list.update(cx, |list, cx| list.now_playing(playing.episode, cx));
            return;
        }
        let show = playing.anime_id;
        let list = cx.new(|cx| Episodes::beside(show, playing.episode, window, cx));
        let (desk, stays) = (self.desk.clone(), self.stays);
        list.update(cx, |list, _| {
            list.on_page = stays;
            list.on_play(move |episode, _, cx| {
                let pick = Pick { anime_id: show, episode };
                desk.update(cx, |desk, cx| {
                    if desk.playing.pick() != pick {
                        desk.asked(Do::Open { pick, release: String::new(), from: None }, cx);
                    }
                });
            });
        });
        self.list = Some((show, list));
        cx.notify();
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let inside = self.session.read(cx).seated();
        let wants = kept::on(CHAT, true, cx);
        let must = self.session.read(cx).board().is_some_and(|board| news_to_read(board.status));
        self.tab = tab_after(self.tab, self.inside, inside, wants);
        if inside && !self.inside && wants {
            self.open = true;
        }
        if must && !self.must {
            (self.tab, self.open) = (Tab::Chat, true);
        } else if self.must && !must && inside && !wants && self.chatting() {
            (self.tab, self.open) = (Tab::Episodes, kept::dock_open(cx));
        }
        if inside && self.session.update(cx, |session, _| session.take_chat()) {
            (self.tab, self.open) = (Tab::Chat, true);
        }
        (self.inside, self.must) = (inside, must);
        self.tell(cx);
        cx.notify();
    }

    fn tell(&self, cx: &mut Context<Self>) {
        let shape = nav::known(cx).and_then(|yoru| yoru.read(cx).desk.video().map(|video| video.shape));
        let in_sight = shape.is_none_or(|shape| shape == Shape::Full);
        let seeing = in_sight && self.chatting() && !self.away;
        let session = self.session.clone();
        cx.defer(move |cx| {
            session.update(cx, |session, cx| {
                session.set_in_sight(in_sight);
                session.set_seeing(seeing, cx);
            });
        });
    }

    fn turn(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.open == open {
            return;
        }
        self.open = open;
        if open {
            self.follow(window, cx);
            self.before = window.focused(cx);
        } else if self.focus.contains_focused(window, cx)
            && let Some(before) = self.before.take()
        {
            before.focus(window, cx);
        }
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open && self.tab == Tab::Chat {
            self.tab = Tab::Episodes;
        }
        if self.open && self.tab == Tab::Chat {
            self.tab = Tab::Episodes;
            self.follow(window, cx);
        } else {
            self.turn(!self.open, window, cx);
        }
        kept::keep_dock(self.open, cx);
        if self.open {
            self.go_in(window, cx);
        }
        self.tell(cx);
        cx.notify();
    }

    pub fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.tab {
            Tab::Chat => self.toggle_chat(window, cx),
            _ => self.toggle(window, cx),
        }
    }

    fn go_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.shown(cx);
        let focus = match (tab, &self.list) {
            (Tab::Episodes, Some((_, list))) => list.focus_handle(cx),
            _ => self.focus.clone(),
        };
        focus.focus(window, cx);
        if let (Tab::Episodes, Some((_, list))) = (tab, &self.list) {
            list.update(cx, |list, cx| list.to_next(window, cx));
        }
    }

    pub fn toggle_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hide = self.chatting();
        kept::keep(CHAT, if hide { "false" } else { "true" }, cx);
        if hide {
            let stays = kept::dock_open(cx) || self.stays;
            if stays {
                self.tab = Tab::Episodes;
            }
            self.turn(kept::dock_open(cx), window, cx);
        } else {
            self.tab = Tab::Chat;
            self.turn(true, window, cx);
        }
        self.tell(cx);
        cx.notify();
    }

    pub fn show_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chatting() {
            self.toggle_chat(window, cx);
        }
    }

    pub fn type_in_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.chatting() {
            return false;
        }
        self.chat.update(cx, |chat, cx| chat.write(window, cx));
        true
    }

    pub fn typing(&self, window: &Window, cx: &App) -> bool {
        let in_field = || window.context_stack().iter().any(|context| context.contains("Input"));
        self.open() && self.focus.contains_focused(window, cx) && in_field()
    }

    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.chatting() && self.chat.update(cx, |chat, cx| chat.escape(window, cx))
    }

    fn with_chat(&self, low: bool, look: &Look, cx: &mut Context<Self>) -> Div {
        let dock = cx.weak_entity();
        let fold = more("dock-fold", "Episodes", self.fold).does(move |window, cx| {
            dock.update(cx, |dock, cx| {
                dock.fold = !dock.fold;
                dock.follow(window, cx);
                if let Some((_, list)) = dock.list.as_ref().filter(|_| dock.fold) {
                    list.update(cx, |list, cx| list.to_next(window, cx));
                    let list = list.clone();
                    window.on_next_frame(move |window, cx| {
                        list.update(cx, |list, cx| list.to_next(window, cx));
                    });
                }
                cx.notify();
            })
            .ok();
        });
        let more = !self.lone(cx) && !low;
        let list = self.list.as_ref().filter(|_| self.fold && more).map(|(_, list)| {
            div().h(relative(0.45)).flex_none().border_t_1().border_color(look.line).child(list.clone())
        });
        div().size_full().flex().flex_col().child(div().flex_1().min_h_0().child(self.chat.clone())).when(more, |all| {
            all.child(div().flex_none().px(u(4.)).border_t_1().border_color(look.line).child(fold)).children(list)
        })
    }

    pub fn choose(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        if self.inside && tab == Tab::Chat {
            kept::keep(CHAT, "true", cx);
        }
        self.follow(window, cx);
        self.tell(cx);
        cx.notify();
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let unread = unread_words(self.session.read(cx));
        let chat = unread.map_or("Chat".to_string(), |new| format!("Chat ({new})"));
        let dock = cx.weak_entity();
        let (tab, lone, this) = (self.shown(cx), self.lone(cx), this_one(self.desk.read(cx).playing.film));
        let writes = keyboard_open() && self.chatting() && self.chat.read(cx).typing(window, cx);
        let (low, bare) = super::cramped(super::window_height(window) - self.above, writes);
        self.chat.update(cx, |chat, cx| chat.fits(low, bare, cx));
        let narrow = on_phone() && !self.stays && super::dock_width(window) < ROOMY;
        let last = if narrow { "Info" } else { this };
        let named = lone && !self.inside;
        self.about.update(cx, |about, _| about.name_above(named || self.stays));
        let over_tabs = (self.stays && !named)
            .then(|| self.about.update(cx, |about, cx| about.name_line(&look, cx).into_any_element()));
        let head = if named {
            self.about.update(cx, |about, cx| about.name_line(&look, cx).into_any_element())
        } else {
            let tabs = segments("dock-tabs", "Panel", tab).wide();
            let tabs = if self.inside { tabs.part(Tab::Chat, chat) } else { tabs };
            let tabs = if lone { tabs } else { tabs.part(Tab::Episodes, "Episodes") };
            tabs.part(Tab::About, last)
                .on_change(move |tab, window, cx| {
                    dock.update(cx, |dock, cx| dock.choose(tab, window, cx)).ok();
                })
                .into_any_element()
        };
        let close = cx.listener(|dock, _: &gpui::ClickEvent, window, cx| dock.hide(window, cx));
        let body = match tab {
            Tab::Chat => self.with_chat(low, &look, cx).into_any_element(),
            Tab::About => self.about.clone().into_any_element(),
            Tab::Episodes => match &self.list {
                Some((_, list)) => div().size_full().px(u(8.)).child(list.clone()).into_any_element(),
                None => div().into_any_element(),
            },
        };
        div()
            .id("dock-body")
            .role(Role::Complementary)
            .aria_label(if lone { this } else { "Episodes panel" })
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .children(over_tabs.filter(|_| !writes).map(|name| div().flex_none().px(u(8.)).pt(u(4.)).child(name)))
            .children((!writes).then(|| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(8.))
                    .p(u(8.))
                    .border_b_1()
                    .border_color(look.line)
                    .child(div().flex_1().min_w_0().child(head))
                    .when(!self.stays, |all| {
                        all.child(icon_button("dock-close", "x", "Close the panel").plain().on_click(close))
                    })
            }))
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_opens_on_the_chat_and_leaves_without_it() {
        assert_eq!(tab_shown(Tab::Episodes, true), Tab::About);
        assert_eq!((tab_shown(Tab::Episodes, false), tab_shown(Tab::Chat, true)), (Tab::Episodes, Tab::Chat));
        assert_eq!(tab_after(Tab::About, false, true, true), Tab::Chat);
        assert_eq!(tab_after(Tab::About, false, true, false), Tab::About);
        assert_eq!(tab_after(Tab::Episodes, true, true, true), Tab::Episodes);
        assert_eq!(tab_after(Tab::Chat, true, false, true), Tab::Episodes);
        assert_eq!(tab_after(Tab::About, true, false, true), Tab::About);
    }
}
