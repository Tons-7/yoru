use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, AnyView, App, Entity, SharedString, Window, div};

use super::account::{Import, NameCards, Trackers};
use super::bits::{Below, GONE, gone, small, stack, told, tone};
use super::colour::Themes;
use super::devices::{self, Duck, Pair, Pairing, Wall};
use super::face::Face;
use super::facts::{Entry, Ground, Missing};
use super::folders::{self, Leftovers, Local, Places};
use super::lists::{self, Custom, Hidden, Jimaku, ListField};
use super::preview::Trial;
use super::sites::Sites;
use super::{about, act, carry, live, pc};
use crate::look::{self, Words, u};
use crate::parts::button::{button, icon_button};
use crate::parts::card::Tone;
use crate::parts::controls::{Choice, SettingRow, segments, select, setting_row};
use crate::parts::settle::{folds, settle};
use crate::player::panels::keys;
use crate::rules::options::Kind;
use crate::server::settings::Tracker;

const MOST_PARTS: usize = 3;
const MOST_LETTERS: usize = 26;
const CUSTOM: &str = "custom";
const AS_LIST: [&str; 2] = ["playback.autoskip_op", "playback.autoskip_ed"];
const SPEAK: [&str; 13] = [
    "profile-name",
    "profile-picture",
    "anilist",
    "anilist-import",
    "mal",
    "local-folders",
    "release-sites",
    "auto-download-preview",
    "orphaned-files",
    "folders",
    "pair-device",
    "https",
    "firewall",
];

const FROM_SOURCE: &str = "Built from source.";

pub struct How {
    pub back: bool,
    pub new: bool,
}

fn hold(ground: &Entity<Ground>, id: &str, part: &str, child: AnyElement, wide: bool, cx: &App) -> AnyElement {
    let Some(follow) = &ground.read(cx).follow else { return child };
    let held = follow.hold(format!("{id}-{part}"), child, cx);
    held.when(wide, |all| all.w_full()).into_any_element()
}

fn back_button(entry: &Entry, ground: &Entity<Ground>) -> AnyElement {
    let (id, ground) = (entry.id, ground.clone());
    let name = format!("Back to default ({})", entry.default_words);
    let made = icon_button("back-to-default", "rotate-ccw", name);
    made.on_click(move |_, window, cx| act::reset(id, &ground, window, cx)).into_any_element()
}

pub fn piece(entry: &Entry, ground: &Entity<Ground>, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    if entry.kind == Kind::List {
        return Some(cx.new(|cx| ListField::new(entry, ground, window, cx)).into());
    }
    Some(match entry.id {
        "display.theme" => cx.new(|cx| Themes::new(ground, cx)).into(),
        "jimaku" => cx.new(|cx| Jimaku::new(ground, window, cx)).into(),
        "not-interested" => cx.new(|cx| Hidden::new(ground, cx)).into(),
        "profile-name" => cx.new(|cx| NameCards::new(ground, window, cx)).into(),
        "profile-picture" => cx.new(|cx| Face::new(ground, cx)).into(),
        "anilist" => cx.new(|cx| Trackers::new(ground, Tracker::AniList, window, cx)).into(),
        "mal" => cx.new(|cx| Trackers::new(ground, Tracker::MyAnimeList, window, cx)).into(),
        "anilist-import" => cx.new(|cx| Import::new(ground, cx)).into(),
        "local-folders" => cx.new(|cx| Local::new(ground, window, cx)).into(),
        "folders" => cx.new(|cx| Places::new(ground, cx)).into(),
        "orphaned-files" => cx.new(|cx| Leftovers::new(ground, cx)).into(),
        "release-sites" => cx.new(|cx| Sites::new(ground, window, cx)).into(),
        "auto-download-preview" => cx.new(|cx| Trial::new(ground, cx)).into(),
        "pairing-link" => cx.new(|cx| Pairing::new(ground, cx)).into(),
        "pair-device" => cx.new(|cx| Pair::new(ground, window, cx)).into(),
        "https" => cx.new(|cx| Duck::new(ground, window, cx)).into(),
        "firewall" => cx.new(|cx| Wall::new(ground, cx)).into(),
        "update" => cx.new(|cx| about::Versions::new(ground, true, cx)).into(),
        "jobs" => cx.new(|cx| about::Jobs::new(ground, cx)).into(),
        "whats-new" => cx.new(|cx| about::Versions::new(ground, false, cx)).into(),
        _ => return None,
    })
}

fn as_parts(entry: &Entry) -> bool {
    let letters: usize = entry.choices.iter().map(|choice| choice.label.chars().count()).sum();
    entry.kind == Kind::Choice
        && !AS_LIST.contains(&entry.id)
        && (2..=MOST_PARTS).contains(&entry.choices.len())
        && letters <= MOST_LETTERS
}

fn picker(entry: &Entry, ground: &Entity<Ground>, off: Option<SharedString>) -> AnyElement {
    let (id, ground) = (entry.id, ground.clone());
    let key = SharedString::from(format!("{id}-value"));
    if as_parts(entry) {
        let all = segments(key, entry.title.clone(), entry.value.clone());
        let all = entry.choices.iter().fold(all, |all, choice| all.part(choice.value.clone(), choice.label.clone()));
        let change = move |value: String, window: &mut Window, cx: &mut App| act::set(id, &value, &ground, window, cx);
        return all.off(off).on_change(change).into_any_element();
    }
    let items: Rc<[Choice]> = entry.choices.iter().cloned().map(Choice::from).collect();
    let asked = entry.clone();
    let change = move |value: SharedString, window: &mut Window, cx: &mut App| {
        if asked.amount.is_some() && value == CUSTOM {
            return Custom::open(&asked, &ground, window, cx);
        }
        act::set(id, &value, &ground, window, cx);
    };
    select(key, entry.title.clone(), entry.value.clone(), items).off(off).on_change(change).into_any_element()
}

fn from_piece(piece: &AnyView, cx: &App) -> Option<AnyElement> {
    if let Ok(left) = piece.clone().downcast::<Leftovers>() {
        return Leftovers::find_button(&left, cx);
    }
    if let Ok(card) = piece.clone().downcast::<Trackers>() {
        return Trackers::beside(&card, cx);
    }
    if let Ok(face) = piece.clone().downcast::<Face>() {
        return Some(Face::beside(&face, cx));
    }
    piece.clone().downcast::<Trial>().ok().map(|trial| Trial::run_button(&trial, cx))
}

fn is_empty(piece: &AnyView, cx: &App) -> bool {
    fn own<V: Below + 'static>(piece: &AnyView, cx: &App) -> Option<bool> {
        piece.clone().downcast::<V>().ok().map(|view| view.read(cx).empty(cx))
    }
    own::<Trackers>(piece, cx)
        .or_else(|| own::<Face>(piece, cx))
        .or_else(|| own::<Leftovers>(piece, cx))
        .or_else(|| own::<Pairing>(piece, cx))
        .or_else(|| own::<Wall>(piece, cx))
        .or_else(|| own::<Jimaku>(piece, cx))
        .or_else(|| own::<Hidden>(piece, cx))
        .or_else(|| own::<Trial>(piece, cx))
        .or_else(|| own::<about::Versions>(piece, cx))
        .unwrap_or(false)
}

fn unseen(piece: AnyView) -> AnyElement {
    div().absolute().size_0().child(piece).into_any_element()
}

fn control(entry: &Entry, ground: &Entity<Ground>, off: Option<SharedString>, cx: &App) -> Option<AnyElement> {
    match entry.id {
        "display.theme" | "profile-name" => return None,
        "in-use" => return Some(folders::clear_button(entry, cx).into_any_element()),
        "export" | "import" | "full-backup" | "restore-backup" => {
            return Some(folders::backup_buttons(entry, cx).into_any_element());
        }
        "alerts-here" => return entry.on().then(|| live::test_button(cx).into_any_element()),
        "incoming-peers" => return devices::peers(entry, ground, cx),
        "paired-devices" => return Some(devices::sign_out(entry, cx).into_any_element()),
        "update" => return about::update_control(entry, ground, cx),
        pc::ROW => return Some(pc::control()),
        carry::ROW => return Some(carry::control(off.or_else(|| gone(cx))).into_any_element()),
        "setup-guide" => return Some(about::setup_guide()),
        "log" => return Some(about::log_buttons(entry, cx)),
        "converting" => return about::encoder(ground, cx),
        _ => {}
    }
    match entry.kind {
        Kind::Choice | Kind::Number => Some(picker(entry, ground, off)),
        Kind::Status if !entry.value.is_empty() => {
            let ink = look::of(cx).muted;
            Some(div().label_words().text_color(ink).child(entry.value_words()).into_any_element())
        }
        _ => None,
    }
}

fn under(entry: &Entry, ground: &Entity<Ground>, cx: &App) -> Vec<AnyElement> {
    match entry.id {
        "subtitle.look" => vec![lists::subtitle_look(&entry.value).into_any_element()],
        "playback.player" if entry.value == "mpv" => {
            let setup = ground.read(cx).setup.data(cx);
            let missing = setup.filter(|setup| setup.components.iter().any(|part| part.name == "mpv" && !part.present));
            missing.and_then(|setup| about::part("mpv", &setup, cx)).into_iter().collect()
        }
        "playback.player" if entry.value == "vlc" && !entry.notes.is_empty() => {
            let link = button("vlc-site", "videolan.org").plain().after("external-link");
            let open = |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                cx.open_url("https://www.videolan.org/vlc/");
            };
            vec![div().flex().child(link.on_click(open)).into_any_element()]
        }
        "known-devices" => vec![devices::known(entry, ground, cx).into_any_element()],
        "proxy" => devices::proxy(ground, cx).map(|made| made.into_any_element()).into_iter().collect(),
        "update" => about::update_progress(ground, cx).into_iter().collect(),
        "programs" => vec![about::programs(entry, cx)],
        "sources" => vec![lists::sources(entry, cx).into_any_element()],
        _ => match entry.kind {
            Kind::Order => vec![lists::languages(entry, ground, cx).into_any_element()],
            Kind::Several => vec![lists::home_rows(entry, ground, cx).into_any_element()],
            _ => Vec::new(),
        },
    }
}

fn waiting(id: &'static str, missing: Missing, ground: &Entity<Ground>, cx: &App) -> AnyElement {
    let words = match missing {
        Missing::Yet => return small("Loading…", cx).into_any_element(),
        Missing::Away => return small(GONE, cx).into_any_element(),
        Missing::Failed(words) => words,
    };
    let ground = ground.clone();
    let again = button(SharedString::from(format!("again-{id}")), "Try again").plain();
    let again = again.on_click(move |_, _, cx| ground.update(cx, |ground, cx| ground.again(cx)));
    let words = told(SharedString::from(format!("missing-{id}")), Tone::Bad, words, cx);
    stack().gap(u(4.)).child(words).child(div().flex().ml(u(-16.)).child(again)).into_any_element()
}

fn noted(entry: &Entry, ground: &Entity<Ground>, piece: Option<AnyView>, cx: &App) -> Vec<AnyElement> {
    let id = entry.id;
    if let Some(missing) = ground.read(cx).missing(id, cx) {
        return vec![waiting(id, missing, ground, cx)];
    }
    let note = |(at, note): (usize, &crate::rules::options::Note)| {
        told(SharedString::from(format!("{id}-note-{at}")), tone(note.tone), note.text.clone(), cx)
    };
    let mut all: Vec<AnyElement> = entry.notes.iter().enumerate().map(note).collect();
    all.extend(under(entry, ground, cx));
    all.extend(piece.map(|piece| piece.into_any_element()));
    if let Some(words) = entry.told.clone().filter(|_| !SPEAK.contains(&id)) {
        all.push(told(SharedString::from(format!("told-{id}")), Tone::Good, words, cx));
    }
    all
}

fn belows(entry: &Entry, ground: &Entity<Ground>, piece: Option<AnyView>, cx: &App) -> AnyElement {
    let missing = ground.read(cx).missing(entry.id, cx).is_some();
    let parts = noted(entry, ground, piece, cx);
    let key = parts.len() as u64 * 2 + u64::from(missing);
    let parts = parts.into_iter().enumerate().map(|(at, part)| {
        div().w_full().pt(u(8.)).child(hold(ground, entry.id, &format!("below-{at}"), part, true, cx))
    });
    let all = div().w_full().children(parts);
    div().w_full().child(settle("belows", key, all)).into_any_element()
}

pub fn panel(entry: &Entry, ground: &Entity<Ground>, piece: Option<AnyView>, cx: &App) -> gpui::Stateful<gpui::Div> {
    let look = look::of(cx);
    let fault = entry.fault.clone().filter(|_| !SPEAK.contains(&entry.id));
    let (quiet, piece): (Option<_>, Option<_>) =
        if piece.as_ref().is_some_and(|piece| is_empty(piece, cx)) { (piece, None) } else { (None, piece) };
    let parts = belows(entry, ground, piece, cx);
    div()
        .id(entry.id)
        .role(gpui::Role::Group)
        .aria_label(entry.title.clone())
        .relative()
        .w_full()
        .px(u(16.))
        .py(u(8.))
        .rounded(u(12.))
        .bg(look.card)
        .when(look.outline > 0., |all| all.border_1().border_color(look.line))
        .child(
            div().mx(u(-8.)).px(u(8.)).mb(u(-8.)).pb(u(8.)).overflow_hidden().child(
                stack()
                    .gap(u(0.))
                    .mt(gpui::px(-1.))
                    .child(div().w_full().mt(u(-8.)).child(parts))
                    .children(quiet.map(unseen))
                    .child(folds("fault-slot", 8., fault.map(|why| told("panel-fault", Tone::Bad, why, cx)))),
            ),
        )
}

pub fn row(entry: &Entry, ground: &Entity<Ground>, piece: Option<AnyView>, how: How, cx: &App) -> SettingRow {
    let id = entry.id;
    let kept =
        matches!(entry.kind, Kind::Switch | Kind::Choice | Kind::Number | Kind::List | Kind::Order | Kind::Several);
    let off = entry.off.clone().or_else(|| gone(cx).filter(|_| kept && !entry.this_pc));
    let off = off.map(|why| if why == FROM_SOURCE { entry.about.clone() } else { why });
    let unread = id == "in-use" && ground.read(cx).missing(id, cx).is_some();
    let said = unread || off.as_ref() == Some(&entry.about);
    let help = if said { SharedString::default() } else { entry.about.clone() };
    let mut made = setting_row(id, entry.title.clone())
        .help(help)
        .this_pc(entry.this_pc)
        .under(entry.under)
        .new_since_update(how.new)
        .busy(entry.busy && entry.kind == Kind::Switch)
        .off(off.clone().map(|why| if why == GONE { SharedString::default() } else { why }));
    if entry.kind == Kind::Switch {
        let ground = ground.clone();
        made = made.switch(entry.on(), move |on, window, cx| {
            act::set(id, if on { "true" } else { "false" }, &ground, window, cx);
        });
    }
    if id == "keyboard-shortcuts" {
        made = made.opens(keys::open);
    }
    let control = piece.as_ref().and_then(|piece| from_piece(piece, cx)).or_else(|| control(entry, ground, off, cx));
    if let Some(control) = control {
        made = made.control(hold(ground, id, "control", control, false, cx));
    }
    if how.back && entry.changed {
        let back = hold(ground, id, "back", back_button(entry, ground), false, cx);
        made = made.changed(entry.default_words.clone(), back);
    }
    let (quiet, piece): (Option<_>, Option<_>) =
        if piece.as_ref().is_some_and(|piece| is_empty(piece, cx)) { (piece, None) } else { (None, piece) };
    let versions =
        piece.clone().filter(|_| id == "whats-new").and_then(|piece| piece.downcast::<about::Versions>().ok());
    made = match versions {
        Some(versions) => {
            let (open, words) = (versions.read(cx).is_open(cx), versions.read(cx).about(cx));
            let notes = div().children(open.then(|| versions.clone()));
            let made = made.help(words).drawer(settle("whats-new-notes", open, notes));
            made.folds(open, move |_, cx| versions.update(cx, |versions, cx| versions.turn(cx)))
        }
        None => made.beneath(belows(entry, ground, piece, cx)),
    };
    if let Some(quiet) = quiet {
        made = made.beneath(unseen(quiet));
    }
    if let Some(follow) = &ground.read(cx).follow {
        made = made.beneath(follow.row(id, cx));
    }
    if !SPEAK.contains(&id) {
        made = made.error(entry.fault.clone());
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::options;

    #[test]
    fn rows_that_speak_for_themselves_are_real_rows() {
        for id in SPEAK.iter().chain(&AS_LIST) {
            assert!(options::Row::find(id).is_some(), "{id}");
        }
    }
}
