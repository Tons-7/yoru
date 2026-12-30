use gpui::{App, Entity, Pixels, Point, SharedString, Window};

use super::desk::{Desk, Do, SPEEDS};
use super::{Panels, Which, keymap, keys, marks};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::rules::keys::Action;
use crate::rules::room::NORMAL_SPEED;
use crate::state::undo;

pub const HOST_CHOOSES: &str = "The host changes what's playing.";
const NOT_OPEN: &str = "Once the episode is open";

fn says(words: Option<String>, cx: &mut App) {
    if let Some(words) = words {
        undo::say(words, cx);
    }
}

pub fn picture(desk: Entity<Desk>, panels: Entity<Panels>, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let session = super::room::session(cx);
    let session = session.read(cx);
    let (inside, guest) = (session.inside(), session.inside() && !session.can_pick());
    let keys = keymap(cx);
    let own = desk.read(cx);
    let (moment, cannot, speed, marking) = (own.moment, own.cannot.clone(), own.speed, own.mark);
    let closed = (moment.length <= 0.).then(|| SharedString::from(NOT_OPEN));
    let host = guest.then(|| SharedString::from(HOST_CHOOSES));
    let tell = |words: &'static str, order: Do| {
        let desk = desk.clone();
        Item::run(words, move |_, cx| desk.update(cx, |desk, cx| desk.asked(order.clone(), cx)))
    };
    let opens = |words: &'static str, which: Which| {
        let panels = panels.clone();
        Item::run(words, move |window, cx| panels.update(cx, |panels, cx| panels.toggle(which, window, cx)))
    };
    let speeds = SPEEDS.map(|to| {
        let desk = desk.clone();
        let words = if to == 1. { "Normal".to_string() } else { format!("{to}×") };
        Item::run(words, move |_, cx| desk.update(cx, |desk, cx| desk.set_speed(to, cx))).ticked(speed == to)
    });
    let no_speed = if inside { Some(SharedString::from(NORMAL_SPEED)) } else { cannot.speed.clone() };
    let speeds = match no_speed {
        Some(why) => Item::run("Speed", |_, _| {}).off(why),
        None => Item::more("Speed", speeds.into()),
    };
    let marks = {
        let start = |words: &'static str, ending: bool| {
            let desk = desk.clone();
            Item::run(words, move |_, cx| {
                let said = marks::start_as(&desk, Some(ending), cx);
                says(said, cx);
            })
        };
        let (end, drop) = (desk.clone(), desk.clone());
        match marking {
            None => vec![start("The opening starts here", false), start("The ending starts here", true)],
            Some(_) => vec![
                Item::run("It ends here", move |_, cx| {
                    let said = marks::end(&end, cx);
                    says(said, cx);
                }),
                Item::run("Cancel the mark", move |_, cx| marks::cancel(&drop, cx)),
            ],
        }
    };
    let marks = match closed.clone() {
        Some(why) => Item::run("Mark opening or ending", |_, _| {}).off(why),
        None => Item::more("Mark opening or ending", marks),
    };
    let (play, order, sign) = match moment.playing {
        true => ("Pause", Do::Pause, "pause"),
        false => ("Play", Do::Play, "play"),
    };
    let items = vec![
        tell(play, order).icon(sign).keys(keys.hint(Action::Play)).off(closed.clone()),
        tell("From the start", Do::Seek(0.)).icon("rotate-ccw").off(closed),
        tell("Next episode", Do::Next)
            .icon("skip-forward")
            .keys(keys.hint(Action::Next))
            .off(host.clone().or(cannot.next)),
        tell("Previous episode", Do::Previous)
            .icon("skip-back")
            .keys(keys.hint(Action::Previous))
            .off(host.or(cannot.previous)),
        Item::line(),
        opens("Audio & subtitles", Which::Tracks).icon("captions").keys("A"),
        speeds.icon("gauge"),
        tell("Choose release", Do::ChooseRelease).icon("arrow-left-right").keys("R").off(cannot.release),
        marks.icon("flag"),
        Item::line(),
        tell("Screenshot", Do::Screenshot).icon("camera").keys(keys.hint(Action::Screenshot)).off(cannot.screenshot),
        tell("Picture in picture", Do::OwnWindow).icon("picture-in-picture-2").keys("W").off(cannot.own_window),
        opens("Playback info", Which::Info).icon("info").keys(keys.hint(Action::Info)),
        Item::run("Keyboard shortcuts", keys::open).icon("keyboard").keys("?"),
    ];
    layers::menu("Picture", items, At::Point(at), window, cx);
}
