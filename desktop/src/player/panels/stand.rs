use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyWindowHandle, Context, Entity, FocusHandle, InputEvent as _, MouseMoveEvent, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, Window, div, point, px, size,
};
use gpui_kit::test::TestWindowExt;

use super::*;
use crate::look::Taste;
use crate::nav;
use crate::parts::layers::{self, Layers, Question};
use crate::server::room_board::{Event, News, Status};
use crate::server::rooms::{Member, Room, RoomState};
use crate::server::{Client, Place};
use crate::state::places::{self, Watch};
use crate::state::store;
use crate::state::tabs::{self, How, Keep};

struct Stand {
    root: FocusHandle,
    panels: Entity<Panels>,
    layers: Entity<Layers>,
}

impl Render for Stand {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.panels.update(cx, |panels, cx| panels.slide(window, cx));
        let player = div().size_full().track_focus(&self.root).child(self.panels.clone());
        div().size_full().child(player).child(self.layers.clone())
    }
}

struct Lab<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    desk: Entity<Desk>,
    panels: Entity<Panels>,
    root: FocusHandle,
    orders: Rc<RefCell<Vec<Do>>>,
}

fn playing() -> Playing {
    Playing {
        show: 7,
        episode: 3,
        title: "Frieren".into(),
        stream: "s".into(),
        source: "/x".into(),
        hash: "ab".into(),
        release: "[Group] Frieren - 03 (1080p).mkv".into(),
        ..Playing::default()
    }
}

impl<'a> Lab<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
            look::apply(Taste::default(), cx);
            store::start(Client::new(Place::at("http://127.0.0.1:9")), None, cx);
            let (mut desk, _) = tabs::Desk::read("", Keep::Pinned);
            let main = desk.main().id;
            desk.open(main, places::Place::Watch(Watch::new(7, 3)), How::Here);
            nav::install(desk, cx);
        });
        let desk = cx.new(|cx| Desk::new(playing(), cx));
        let orders: Rc<RefCell<Vec<Do>>> = Rc::default();
        let told = orders.clone();
        cx.update(|cx| cx.subscribe(&desk, move |_, order: &Do, _| told.borrow_mut().push(order.clone())).detach());
        let (own, kept) = (desk.clone(), Rc::new(RefCell::new(None)));
        let keep = kept.clone();
        let window = cx.open_window(size(px(1360.), px(860.)), |window, cx| {
            let layers = layers::install(window, cx);
            let panels = cx.new(|cx| Panels::new(own, window, cx));
            let root = cx.focus_handle();
            root.focus(window, cx);
            *keep.borrow_mut() = Some((panels.clone(), root.clone()));
            Stand { root, panels, layers }
        });
        let (panels, root) = kept.borrow().clone().unwrap();
        let mut lab = Self { window: window.into(), cx, desk, panels, root, orders };
        lab.open_episode();
        lab.draw();
        lab
    }

    fn open_episode(&mut self) {
        let track = |id, name: &str, language: &str| Track {
            id,
            name: name.to_string().into(),
            language: language.into(),
            ..Track::default()
        };
        let tracks = Tracks {
            ready: true,
            sounds: vec![track(1, "Japanese", "jpn"), track(2, "English", "eng")],
            sound: Some(1),
            words: vec![track(3, "English", "eng"), track(4, "French", "fra")],
            shown: Words::Track(3),
            ..Tracks::default()
        };
        self.desk.update(self.cx, |desk, cx| {
            desk.tell(tracks, Facts { height: 1080, fps: 23.976, ..Facts::default() }, cx);
            desk.moves(Moment { position: 100., length: 1440., playing: true, ready: true, ..Moment::default() }, cx);
        });
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.on(|_, window, cx| window.render_frame(cx));
    }

    fn on<T>(&mut self, run: impl FnOnce(&Entity<Panels>, &mut Window, &mut App) -> T) -> T {
        let panels = self.panels.clone();
        self.cx.update_window(self.window, |_, window, cx| run(&panels, window, cx)).unwrap()
    }

    fn panels(&mut self, run: impl FnOnce(&mut Panels, &mut Window, &mut Context<Panels>)) {
        self.on(|panels, window, cx| panels.update(cx, |panels, cx| run(panels, window, cx)));
        self.draw();
    }

    fn click(&mut self, id: &'static str) {
        self.on(|_, window, cx| window.click(id, cx));
        self.draw();
    }

    fn press(&mut self, key: &str) {
        self.on(|_, window, cx| window.press(key, cx));
        self.draw();
    }

    fn close_top(&mut self) {
        assert!(self.on(|_, window, cx| layers::close(window, cx)));
        self.draw();
    }

    fn there(&mut self, id: &'static str) -> bool {
        self.on(|_, window, _| window.try_find(id).is_some())
    }

    fn told(&self, order: &Do) -> bool {
        self.orders.borrow().contains(order)
    }

    fn in_a_room(&mut self, host: bool, pick: (i64, i64)) {
        let member = |id: &str, name: &str, host| Member {
            id: id.into(),
            name: name.into(),
            host,
            connected: true,
            ready: true,
            ..Member::default()
        };
        let room = Room {
            code: "ab12cd".into(),
            title: "Frieren".into(),
            state: RoomState { anime_id: pick.0, episode: pick.1, position: 100., ..RoomState::default() },
            members: vec![member("me", "Tom", host), member("mia", "Mia", !host)],
            ..Room::default()
        };
        self.cx.update(|cx| {
            let session = room::session(cx);
            session.update(cx, |session, cx| session.pretend(vec![News::Event(Event::Room(Box::new(room)), None)], cx));
        });
        self.draw();
    }
}

#[gpui::test]
fn panels_open_one_at_a_time_and_close_with_escape(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.panels(|panels, window, cx| assert!(panels.letter("a", window, cx)));
    assert!(lab.there("panel") && lab.there("audio-dub"));
    lab.panels(|panels, window, cx| assert!(panels.letter("o", window, cx)));
    assert!(lab.there("panel") && !lab.there("audio-dub"));
    lab.press("escape");
    assert!(!lab.there("panel"));
}

#[gpui::test]
fn tab_reaches_the_other_button_of_a_question(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    let done = Rc::new(RefCell::new(false));
    let told = done.clone();
    lab.on(|_, window, cx| {
        let question = Question {
            title: "Delete?".into(),
            words: "It is gone for good.".into(),
            yes: "Delete".into(),
            no: "Keep".into(),
            red: true,
        };
        layers::ask(question, move |_, _| *told.borrow_mut() = true, window, cx);
    });
    lab.draw();
    lab.on(|_, window, cx| layers::walk(window, cx, |window, cx| window.focus_next(cx)));
    lab.draw();
    lab.press("enter");
    assert!(*done.borrow() && !lab.on(|_, window, cx| layers::any(window, cx)));
}

#[gpui::test]
fn a_kept_subtitle_file_shows_again_unless_other_words_were_picked(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    let shown = |lab: &mut Lab| lab.desk.read_with(lab.cx, |desk, _| desk.tracks.shown);
    let stream = |lab: &mut Lab, stream: &str| {
        let next = Playing { stream: stream.into(), ..playing() };
        lab.desk.update(lab.cx, |desk, cx| {
            desk.plays(next, cx);
            desk.tell(Tracks::default(), Facts::default(), cx);
        });
        lab.open_episode();
        lab.draw();
    };
    lab.panels(|panels, _, cx| {
        panels.keeper.clone().update(cx, |keeper, cx| keeper.found("own.srt".into(), "x".into(), cx));
    });
    assert_eq!(shown(&mut lab), Words::Own);
    stream(&mut lab, "t");
    assert_eq!(shown(&mut lab), Words::Own);
    lab.desk.update(lab.cx, |desk, cx| desk.show_words(Words::Off, cx));
    stream(&mut lab, "u");
    assert_eq!(shown(&mut lab), Words::Track(3));
    lab.panels(|panels, window, cx| assert!(panels.letter("a", window, cx)));
    assert!(lab.there("words-own") && lab.there("forget-file"));
    lab.click("forget-file");
    assert!(lab.there("words-own"));
}

#[gpui::test]
fn arrows_turn_the_pages_of_the_settings(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.panels(|panels, window, cx| assert!(panels.letter("o", window, cx)));
    assert!(!lab.there("speed"));
    lab.on(|_, window, cx| window.focus_next(cx));
    lab.draw();
    lab.press("left");
    assert!(lab.there("speed"));
    lab.press("right");
    assert!(!lab.there("speed"));
}

#[gpui::test]
fn the_dock_stays_open_and_shows_both_sides(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.panels(|panels, window, cx| panels.toggle_dock(window, cx));
    assert!(lab.there("dock-body") && lab.there("dock-tabs"));
    lab.click("dock-close");
    assert!(!lab.there("dock-body"));
}

#[gpui::test]
fn the_picture_menu_and_info_and_keys_open(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.panels(|panels, window, cx| panels.picture_menu(point(px(300.), px(300.)), window, cx));
    lab.close_top();
    lab.panels(|panels, window, cx| panels.toggle(Which::Info, window, cx));
    assert!(lab.there("playback-info"));
    lab.click("info-close");
    assert!(!lab.there("playback-info"));
    lab.panels(|panels, window, cx| assert!(panels.letter("?", window, cx)));
    assert!(lab.there("keys-said"));
    lab.click("key-mute");
    lab.press("p");
    lab.cx.update(|cx| assert_eq!(keymap(cx).key(Action::Mute), "p"));
    let down = gpui::ScrollDelta::Pixels(point(px(0.), px(-9000.)));
    lab.on(|_, window, cx| window.scroll("keys-said", down, cx));
    lab.draw();
    lab.click("keys-reset");
    lab.cx.update(|cx| assert_eq!(keymap(cx).key(Action::Mute), "m"));
}

#[gpui::test]
fn hiding_the_chat_gives_the_keys_back_to_the_player(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.in_a_room(true, (7, 3));
    lab.click("room-options");
    lab.close_top();
    assert!(lab.on(|panels, window, cx| panels.read(cx).dock.focus_handle(cx).contains_focused(window, cx)));
    lab.panels(|panels, window, cx| assert_eq!(panels.key(Action::Chat, window, cx), Answer::Done));
    lab.draw();
    let root = lab.root.clone();
    assert!(!lab.there("dock-body") && lab.on(|_, window, _| root.is_focused(window)));
}

#[gpui::test]
fn looking_at_another_tab_does_not_hide_the_chat_for_good(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.in_a_room(true, (7, 3));
    lab.panels(|panels, window, cx| {
        panels.dock.clone().update(cx, |dock, cx| dock.choose(super::dock::Tab::About, window, cx));
        assert!(kept::on(room::CHAT, true, cx));
        assert_eq!(panels.key(Action::Chat, window, cx), Answer::Done);
        assert_eq!(panels.key(Action::Chat, window, cx), Answer::Done);
        assert!(!kept::on(room::CHAT, true, cx));
    });
}

#[gpui::test]
fn the_episodes_button_turns_the_chat_into_the_list(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.in_a_room(true, (7, 3));
    let seen = |lab: &mut Lab| lab.on(|panels, _, cx| (panels.read(cx).dock_open(cx), panels.read(cx).lists(cx)));
    assert_eq!(seen(&mut lab), (true, false));
    lab.panels(|panels, window, cx| panels.toggle_dock(window, cx));
    assert_eq!(seen(&mut lab), (true, true));
    lab.panels(|panels, window, cx| panels.toggle_dock(window, cx));
    assert_eq!(seen(&mut lab), (false, false));
}

#[gpui::test]
fn waiting_to_be_let_in_shows_even_with_the_chat_hidden(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.cx.update(|cx| kept::keep(room::CHAT, "false", cx));
    let tell = |lab: &mut Lab, status| {
        lab.cx.update(|cx| {
            room::session(cx).update(cx, |session, cx| session.pretend(vec![News::Status(status)], cx));
        });
        lab.draw();
    };
    tell(&mut lab, Status::Pending);
    assert!(lab.there("dock-body") && lab.there("room-state"));
    lab.in_a_room(false, (7, 3));
    assert!(!lab.there("dock-body"));
    tell(&mut lab, Status::Refused);
    assert!(lab.there("room-state"));
}

#[gpui::test]
fn a_guest_follows_the_room_and_the_chat_opens(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.in_a_room(false, (7, 4));
    let moved = |order: &Do| matches!(order, Do::Open { pick, .. } if pick.episode == 4);
    assert!(lab.orders.borrow().iter().any(moved));
    assert!(lab.there("dock-body") && lab.there("dock-fold"));
}

#[gpui::test]
fn a_guest_is_put_in_step_with_the_room(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.in_a_room(false, (7, 3));
    assert!(lab.told(&Do::Pause));
    lab.panels(|panels, window, cx| {
        assert_eq!(panels.key(Action::Faster, window, cx), Answer::Said(crate::rules::room::NORMAL_SPEED.into()));
    });
    lab.panels(|panels, window, cx| panels.watch_together(window, cx));
    lab.panels(|panels, window, cx| assert_eq!(panels.key(Action::Chat, window, cx), Answer::Done));
    assert!(!lab.there("dock-body"));
}

#[gpui::test]
fn another_episode_in_a_room_asks_first(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.in_a_room(false, (7, 3));
    let other = Playing { episode: 5, ..playing() };
    lab.desk.update(lab.cx, |desk, cx| desk.plays(other, cx));
    lab.open_episode();
    lab.draw();
    lab.draw();
    assert!(lab.there("stray-suggest") && lab.there("stray-leave"));
    lab.click("stray-back");
    let back = |order: &Do| matches!(order, Do::Open { pick, .. } if pick.episode == 3);
    assert!(lab.orders.borrow().iter().any(back));
}

#[gpui::test]
fn the_emoji_picker_stands_any_hovering(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.cx.update(|cx| cx.set_reduce_motion(false));
    lab.in_a_room(true, (7, 3));
    let say = |lab: &mut Lab, id: i64| {
        let said = format!(r#"{{"type":"chat","from":"Mia","member":"mia","text":"hi","id":{id}}}"#);
        let news = News::Event(serde_json::from_str(&said).unwrap(), None);
        lab.cx.update(|cx| room::session(cx).update(cx, |session, cx| session.hear(news, cx)));
    };
    let mut seed = 7_u64;
    let mut any = move |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % below
    };
    for round in 0..12 {
        say(&mut lab, round + 1);
        for _ in 0..8 {
            lab.cx.executor().advance_clock(Duration::from_millis(100));
            lab.draw();
        }
        lab.click("emoji");
        let (all, kinds) = lab.on(|_, window, _| {
            let [first, last] = [0_usize, 7].map(|part| window.find(("emoji-part", part)).bounds());
            (window.find("emoji-picker").bounds(), first.union(&last))
        });
        for _ in 0..400 {
            let place = if any(3) > 0 { kinds } else { all };
            let part = |from: Pixels, long: Pixels, at: u64| from + long * (at as f32 / 1000.);
            let position = point(
                part(place.left() - px(20.), place.size.width + px(40.), any(1000)),
                part(place.top() - px(20.), place.size.height + px(40.), any(1000)),
            );
            let wheel = point(px(0.), px(any(600) as f32 - 300.));
            let (what, part_number) = (any(20), any(8));
            lab.on(|_, window, cx| {
                let event = match what {
                    0 => ScrollEvent { position, delta: ScrollDelta::Pixels(wheel), ..Default::default() }
                        .to_platform_input(),
                    _ => MouseMoveEvent { position, ..Default::default() }.to_platform_input(),
                };
                window.dispatch_event(event, cx);
            });
            match what {
                1 => say(&mut lab, round + 100),
                2 => lab.on(|_, window, cx| window.click(("emoji-part", part_number as usize), cx)),
                _ => {}
            }
            lab.cx.executor().advance_clock(Duration::from_millis([4, 16, 40, 600][any(4) as usize]));
            lab.cx.run_until_parked();
        }
        lab.close_top();
    }
}

#[gpui::test]
fn watching_together_starts_with_a_name(cx: &mut TestAppContext) {
    let mut lab = Lab::new(cx);
    lab.panels(|panels, window, cx| panels.watch_together(window, cx));
    lab.draw();
    assert!(lab.there("room-open"));
    lab.close_top();
    assert!(!lab.there("room-open"));
}
