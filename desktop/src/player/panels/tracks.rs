use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, Context, Div, Entity, FocusHandle, Focusable, Hsla, PathPromptOptions, Role, ScrollHandle,
    SharedString, Task, Toggled, Window, div, px,
};
use gpui_kit::TestSupportExt as _;

use super::bits::{EPISODE, PC, SHOW, bad, heading, line, more, note, pick, plain, segments};
use super::desk::{DELAY_STEP, Desk, Do, SCALE, SCALES, Track, Words, delay_saved, delay_words, stepped};
use super::keeper::Keeper;
use super::own_file;
use super::room::{self, Session};
use super::work::{ask, away, language};
use crate::look::{self, Look, Words as _, u};
use crate::parts::button::{button, icon_button, spinner};
use crate::parts::glide::Glide;
use crate::parts::ring_inside;
use crate::rules::room::{HOST_PICKS_AUDIO, pick_audio};
use crate::server::episodes::Audio;
use crate::server::stream::Jimaku;
use crate::state::fetching::SubtitleKeySet;
use crate::state::store::{Watch, watch};
use crate::state::undo;
use crate::video::SubtitleLook;

const NO_DUB: &str = "There is no English dub of this episode.";
const ONE_VOICE: &str = "This saved copy has no English dub. A smaller copy keeps one voice.";
const NOT_OPEN: &str = "The episode's tracks show here once it opens.";
const NO_WORDS: &str = "This release has no subtitle tracks.";
const PICTURES: &str = "Picture subtitles keep the look they were made with.";
const SAMPLE: &str = "Where to next?";

enum Found {
    Looking,
    Failed(SharedString),
    Files(Vec<Jimaku>),
}

pub struct TracksPanel {
    desk: Entity<Desk>,
    session: Entity<Session>,
    key: Watch<SubtitleKeySet>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    glide: Glide,
    two: bool,
    all: bool,
    jimaku: Option<Found>,
    keeper: Entity<Keeper>,
    asked: (String, i64, i64),
    working: Task<()>,
    looking: Task<()>,
    reading: Task<()>,
}

impl Focusable for TracksPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn languages(codes: &[String]) -> Vec<String> {
    let found: Vec<String> = codes.iter().filter_map(|code| language(code)).collect();
    if found.is_empty() { vec!["English".into()] } else { found }
}

pub fn split<'a>(tracks: &'a [Track], wanted: &[String], shown: Words) -> (Vec<&'a Track>, Vec<&'a Track>) {
    let (others, first): (Vec<_>, Vec<_>) = tracks.iter().partition(|track| {
        let foreign = language(&track.language).is_some_and(|name| !wanted.contains(&name));
        foreign && shown != Words::Track(track.id)
    });
    if others.len() > 1 { (first, others) } else { (tracks.iter().collect(), Vec::new()) }
}

fn names(tracks: &[&Track]) -> String {
    let mut names: Vec<String> = Vec::new();
    for name in tracks.iter().filter_map(|track| language(&track.language)) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

impl TracksPanel {
    pub fn new(desk: Entity<Desk>, keeper: Entity<Keeper>, cx: &mut Context<Self>) -> Self {
        let scroll = ScrollHandle::new();
        let session = room::session(cx);
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        cx.observe(&desk, |panel, _, cx| panel.settle(cx)).detach();
        cx.observe(&keeper, |_, _, cx| cx.notify()).detach();
        let mut panel = Self {
            desk,
            session,
            key: watch(SubtitleKeySet, cx),
            focus: cx.focus_handle(),
            glide: Glide::new(scroll.clone(), Axis::Vertical),
            scroll,
            two: false,
            all: false,
            jimaku: None,
            keeper,
            asked: Default::default(),
            working: Task::ready(()),
            looking: Task::ready(()),
            reading: Task::ready(()),
        };
        panel.settle(cx);
        panel
    }

    pub fn two_columns(&mut self, two: bool) {
        self.two = two;
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let playing = &self.desk.read(cx).playing;
        let now = (playing.stream.clone(), playing.show, playing.episode);
        if self.asked != now {
            self.asked = now;
            (self.jimaku, self.all) = (None, false);
        }
        cx.notify();
    }

    fn look_for_jimaku(&mut self, cx: &mut Context<Self>) {
        let stream = self.asked.0.clone();
        self.jimaku = Some(Found::Looking);
        self.looking = ask(
            cx,
            move |yoru| yoru.jimaku_files(&stream),
            |panel, got, cx| {
                panel.jimaku = Some(match got {
                    Ok(files) => Found::Files(files),
                    Err(fault) => Found::Failed(fault.words.into()),
                });
                cx.notify();
            },
        );
        cx.notify();
    }

    fn take_jimaku(&mut self, file: &Jimaku, cx: &mut Context<Self>) {
        let (index, name, url) = (file.index, file.name.clone(), file.url.clone());
        self.working = ask(
            cx,
            move |yoru| yoru.text(&url),
            move |panel, got, cx| match got {
                Ok(ass) => panel.desk.update(cx, |desk, cx| desk.show_script(Words::Jimaku(index), name, ass, cx)),
                Err(fault) => {
                    undo::warn(format!("Couldn't load {name}: {}", fault.words), None, cx);
                }
            },
        );
    }

    fn choose_file(&mut self, cx: &mut Context<Self>) {
        if crate::hidden() {
            if let Some(path) = std::env::var_os("YORU_SUBTITLE_FILE") {
                self.load(path.into(), cx);
            }
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Load a subtitle file".into()),
        });
        self.working = cx.spawn(async move |panel, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                panel.update(cx, |panel, cx| panel.load(path, cx)).ok();
            }
        });
    }

    fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let at = (self.asked.1, self.asked.2);
        self.reading = away(
            cx,
            move || own_file::read(&path),
            move |panel, got, cx| match got {
                Err(words) => {
                    undo::warn(words, None, cx);
                }
                Ok((name, ass)) if (panel.asked.1, panel.asked.2) == at => {
                    panel.keeper.update(cx, |keeper, cx| keeper.take(name, ass, cx));
                }
                Ok(_) => {}
            },
        );
    }

    fn take_audio(&mut self, audio: Audio, cx: &mut Context<Self>) {
        let (inside, can_pick) = (self.session.read(cx).inside(), self.session.read(cx).can_pick());
        let Ok(act) = pick_audio(audio, inside, can_pick) else { return };
        if let Some(act) = act {
            self.session.update(cx, |session, cx| session.act(act, cx));
        }
        self.desk.update(cx, |desk, cx| {
            desk.save("audio.prefer", audio.word(), cx);
            cx.emit(Do::PickAudio(audio.word().to_string()));
        });
    }

    fn audio(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let prefs = desk.prefs(cx);
        let chosen = match Audio::from(prefs.word("audio.prefer")) {
            Audio::Other => Audio::Sub,
            told => told,
        };
        let session = self.session.read(cx);
        let guest = (session.inside() && !session.can_pick()).then(|| SharedString::from(HOST_PICKS_AUDIO));
        let first = languages(&prefs.list("subtitle.languages")).remove(0);
        let tracks = &desk.tracks;
        let own = cx.weak_entity();
        let choice = |id: &'static str, label: &'static str, audio: Audio| {
            let panel = own.clone();
            pick(id, label, chosen == audio).off(guest.clone().map(|_| SharedString::default())).does(move |_, cx| {
                panel.update(cx, |panel, cx| panel.take_audio(audio, cx)).ok();
            })
        };
        let japanese = choice("audio-sub", "Japanese", Audio::Sub).under(format!("{first} subtitles"));
        let dub = choice("audio-dub", "English dub", Audio::Dub);
        let either = choice("audio-either", "Whichever is ready first", Audio::Either);
        let rows: Vec<AnyElement> = sounds_rows(&self.desk, &tracks.sounds, tracks.sound);
        div()
            .child(heading("Audio", SHOW, look))
            .children(guest.map(|why| note(why, look)))
            .child(japanese)
            .child(dub)
            .child(either)
            .when(tracks.no_dub, |all| all.child(bad(if tracks.one_voice { ONE_VOICE } else { NO_DUB }, look)))
            .when(!rows.is_empty(), |all| {
                all.child(line(look)).child(heading("Its tracks", EPISODE, look)).children(rows)
            })
    }

    fn words(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let tracks = &desk.tracks;
        let shown = tracks.shown;
        let all = div().child(heading("Subtitles", EPISODE, look));
        if !tracks.ready {
            return all.child(note(NOT_OPEN, look));
        }
        let wanted = languages(&desk.prefs(cx).list("subtitle.languages"));
        let (first, others) = split(&tracks.words, &wanted, shown);
        let row = |track: &Track| {
            let (desk, words) = (self.desk.clone(), Words::Track(track.id));
            pick(("words", track.id as usize), track.name.clone(), shown == words)
                .does(move |_, cx| desk.update(cx, |desk, cx| desk.show_words(words, cx)))
        };
        let off = self.desk.clone();
        let off = pick("words-off", "Off", shown == Words::Off)
            .does(move |_, cx| off.update(cx, |desk, cx| desk.show_words(Words::Off, cx)));
        let mut unshown: Vec<String> =
            tracks.unshown.iter().map(|tag| language(tag).unwrap_or_else(|| "Some".into())).collect();
        unshown.dedup();
        let files = desk.cannot.files.clone();
        let keeper = self.keeper.read(cx);
        let kept = keeper.kept();
        let own = keeper.file().map(|(name, ass)| {
            let (desk, name, ass) = (self.desk.clone(), name.clone(), ass.clone());
            pick("words-own", name.clone(), shown == Words::Own).under("Your file").off(files.clone()).does(
                move |_, cx| {
                    desk.update(cx, |desk, cx| desk.show_script(Words::Own, name.clone(), ass.clone(), cx));
                },
            )
        });
        let folded = (!others.is_empty()).then(|| {
            let words = if self.all { "Fewer languages".into() } else { format!("More languages · {}", others.len()) };
            let panel = cx.weak_entity();
            more("more-languages", words, self.all).under(if self.all { String::new() } else { names(&others) }).does(
                move |_, cx| {
                    panel
                        .update(cx, |panel, cx| {
                            panel.all = !panel.all;
                            cx.notify();
                        })
                        .ok();
                },
            )
        });
        let rest: Vec<_> = others.iter().filter(|_| self.all).map(|track| row(track)).collect();
        let (load, forget) = (cx.weak_entity(), self.keeper.clone());
        all.child(off)
            .children(first.into_iter().map(row))
            .children(own)
            .when(tracks.words.is_empty(), |all| all.child(note(NO_WORDS, look)))
            .children(folded)
            .children(rest)
            .when(!unshown.is_empty(), |all| {
                let words = format!("{} subtitles are pictures. They show at Original quality.", unshown.join(", "));
                all.child(note(words, look))
            })
            .children(self.jimaku(files.clone(), look, cx))
            .child(plain("load-file", "Load a subtitle file…", Some("upload")).off(files).does(move |_, cx| {
                load.update(cx, |panel, cx| panel.choose_file(cx)).ok();
            }))
            .when(kept, |all| {
                all.child(plain("forget-file", "Forget the loaded file", Some("trash")).does(move |_, cx| {
                    forget.update(cx, |keeper, cx| keeper.forget(cx));
                }))
            })
    }

    fn jimaku(&self, off: Option<SharedString>, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        self.key.data(cx).filter(|set| **set)?;
        let shown = self.desk.read(cx).tracks.shown;
        let panel = cx.weak_entity();
        let open = more("jimaku", "Japanese from Jimaku", self.jimaku.is_some()).off(off).does(move |_, cx| {
            panel
                .update(cx, |panel, cx| match panel.jimaku.take() {
                    Some(_) => cx.notify(),
                    None => panel.look_for_jimaku(cx),
                })
                .ok();
        });
        let all = div().child(open);
        Some(match &self.jimaku {
            None => all,
            Some(Found::Looking) => all.child(
                note("", look)
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(spinner("looking", 16., look.muted))
                    .child("Looking…"),
            ),
            Some(Found::Failed(why)) => {
                let again = cx.weak_entity();
                all.child(bad(why.clone(), look)).child(plain("jimaku-again", "Try again", Some("refresh-cw")).does(
                    move |_, cx| {
                        again.update(cx, |panel, cx| panel.look_for_jimaku(cx)).ok();
                    },
                ))
            }
            Some(Found::Files(files)) if files.is_empty() => all.child(note("None for this episode", look)),
            Some(Found::Files(files)) => all.children(files.iter().map(|file| {
                let (panel, file) = (cx.weak_entity(), file.clone());
                let chosen = shown == Words::Jimaku(file.index);
                pick(("jimaku-file", file.index as usize), file.name.clone(), chosen).does(move |_, cx| {
                    panel.update(cx, |panel, cx| panel.take_jimaku(&file, cx)).ok();
                })
            })),
        })
    }

    fn style(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let tune = desk.tune(cx);
        let chosen = SubtitleLook::parse(&tune.look);
        let pictures = match desk.tracks.shown {
            Words::Track(id) => desk.tracks.words.iter().any(|track| track.id == id && track.pictures),
            _ => false,
        };
        let tiles = SubtitleLook::ALL.into_iter().map(|one| {
            let (desk, on, ring) = (self.desk.clone(), one == chosen, ring_inside(look));
            let over = look.control;
            div()
                .id(SharedString::from(format!("look-{}", one.saved())))
                .role(Role::RadioButton)
                .aria_label(one.label())
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .tab_index(0)
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(u(6.))
                .p(u(4.))
                .rounded(u(8.))
                .border_2()
                .border_color(if on { look.accent_text } else { gpui::transparent_black() })
                .cursor_pointer()
                .hover(move |tile| tile.bg(over))
                .focus_visible(move |tile| tile.shadow(ring))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    desk.update(cx, |desk, cx| desk.save("subtitle.look", one.saved(), cx));
                })
                .child(scene().w_full().h(u(44.)).items_center().rounded(u(6.)).child(sample("Aa", 18., one)))
                .child(div().tiny_words().text_center().text_color(look.body).child(one.label()))
                .test_support()
        });
        let preview = scene()
            .mx(u(12.))
            .h(u(64.))
            .items_end()
            .rounded(u(8.))
            .pb(u(if tune.raised { 24. } else { 8. }))
            .child(sample(SAMPLE, 16. * tune.scale as f32, chosen));
        let (size, place) = (self.desk.clone(), self.desk.clone());
        let steps = SCALES.map(|(scale, label, _)| (scale.to_string(), label));
        let all = div().child(heading("Look", "", look));
        let all = match pictures {
            true => all.child(note(PICTURES, look)),
            false => all.child(preview).child(div().flex().px(u(8.)).pt(u(8.)).children(tiles)),
        };
        all.child(line(look))
            .child(heading("Size", PC, look))
            .child(
                div().px(u(12.)).child(
                    segments("size", "Size", steps, tune.scale.to_string(), move |value, _, cx| {
                        size.update(cx, |desk, cx| desk.device(SCALE, value, cx));
                    })
                    .bare(),
                ),
            )
            .when(!pictures, |all| {
                let options = [("false", "Low"), ("true", "Raised")];
                let choose = segments("place", "Position", options, tune.raised.to_string(), move |value, _, cx| {
                    place.update(cx, |desk, cx| desk.save("subtitle.raise", value, cx));
                });
                all.child(beside("Position", "", choose.bare(), look))
            })
            .child(self.delay(look, cx))
    }

    fn delay(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let (delay, kept) = (desk.delay, desk.kept_delay(cx));
        let group = desk.playing.group().map(String::from);
        let step = |by: f64| {
            let desk = self.desk.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                desk.update(cx, |desk, cx| desk.set_delay(stepped(desk.delay, by), cx));
            }
        };
        let reset = self.desk.clone();
        let differs = delay != kept.unwrap_or_default();
        let keep = group.filter(|_| differs).map(|group| {
            let desk = self.desk.clone();
            let words =
                if delay == 0. { "Stop keeping a delay for this show" } else { "Keep this delay for this show" };
            plain("keep-delay", words, Some("save")).does(move |_, cx| {
                desk.update(cx, |desk, cx| desk.save("subtitle.delay", delay_saved(&group, delay), cx));
            })
        });
        let kept_words = if kept.is_some_and(|kept| kept != 0.) && !differs { SHOW } else { EPISODE };
        let told = div()
            .id("delay")
            .role(Role::Status)
            .aria_label(format!("Subtitle delay {}", delay_words(delay)))
            .flex_1()
            .min_w_0()
            .text_center()
            .whitespace_nowrap()
            .label_words()
            .text_color(look.control_text)
            .child(delay_words(delay))
            .test_support();
        let steps = div()
            .flex()
            .items_center()
            .p(u(2.))
            .rounded(u(10.))
            .bg(look.card)
            .border_1()
            .border_color(look.line)
            .child(icon_button("earlier", "minus", "Subtitles earlier").plain().on_click(step(-DELAY_STEP)))
            .child(told)
            .child(icon_button("later", "plus", "Subtitles later").plain().on_click(step(DELAY_STEP)));
        let undo = (delay != 0.).then(|| {
            div().flex().justify_end().px(u(12.)).pt(u(4.)).child(button("no-delay", "Reset delay").plain().on_click(
                move |_, _, cx| {
                    reset.update(cx, |desk, cx| desk.set_delay(0., cx));
                },
            ))
        });
        div().pb(u(8.)).child(beside("Delay", kept_words, steps, look)).children(undo).children(keep)
    }
}

fn beside(label: &'static str, reach: &'static str, control: impl IntoElement, look: &Look) -> Div {
    div()
        .pt(u(12.))
        .px(u(12.))
        .flex()
        .items_center()
        .gap(u(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().small_words().text_color(look.muted).child(label))
                .when(!reach.is_empty(), |all| all.child(div().tiny_words().text_color(look.quiet).child(reach))),
        )
        .child(div().flex_none().w(u(200.)).child(control))
}

fn sounds_rows(desk: &Entity<Desk>, sounds: &[Track], chosen: Option<i32>) -> Vec<AnyElement> {
    let row = |track: &Track| {
        let (desk, id) = (desk.clone(), track.id);
        pick(("sound", id as usize), track.name.clone(), chosen == Some(id))
            .does(move |_, cx| desk.update(cx, |desk, cx| desk.set_sound(id, cx)))
            .into_any_element()
    };
    sounds.iter().map(row).collect()
}

fn scene() -> Div {
    let stop = gpui::linear_color_stop;
    let (dusk, clay): (Hsla, Hsla) = (gpui::rgb(0x384868).into(), gpui::rgb(0x6e5546).into());
    div().flex().justify_center().bg(gpui::linear_gradient(135., stop(dusk, 0.), stop(clay, 1.)))
}

fn sample(words: &'static str, size: f32, one: SubtitleLook) -> Div {
    let yellow = matches!(one, SubtitleLook::Yellow | SubtitleLook::YellowBox);
    let boxed = matches!(one, SubtitleLook::Box | SubtitleLook::YellowBox);
    let colour: Hsla = if yellow { gpui::rgb(0xffff00).into() } else { gpui::white() };
    let text = || div().text_size(u(size)).line_height(u(size * 1.25)).whitespace_nowrap().child(words);
    let text = || text().font_weight(gpui::FontWeight::SEMIBOLD);
    if boxed {
        return text().px(u(size * 0.4)).text_color(colour).bg(gpui::black().opacity(0.62)).rounded(px(2.));
    }
    let wide = if one == SubtitleLook::AsMade { 1. } else { 1.5 };
    let around = [(-1., -1.), (0., -1.), (1., -1.), (-1., 0.), (1., 0.), (-1., 1.), (0., 1.), (1., 1.)];
    let edge = around
        .map(|(x, y)| text().absolute().left(px(x * wide)).top(px(y * wide)).text_color(gpui::black().opacity(0.9)));
    div().relative().children(edge).child(text().relative().text_color(colour))
}

impl Render for TracksPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let audio = self.audio(&look, cx);
        let words = self.words(&look, cx);
        let style = self.style(&look, cx);
        let right = div().child(words).child(line(&look)).child(style);
        let content = match self.two {
            true => div()
                .flex()
                .child(div().flex_none().w(u(248.)).p(u(8.)).child(audio))
                .child(div().flex_1().min_w_0().p(u(8.)).border_l_1().border_color(look.line).child(right)),
            false => div().p(u(8.)).child(audio).child(line(&look)).child(right),
        };
        div()
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .id("tracks")
                    .min_h_0()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .child(content),
            )
            .child(self.glide.wheel())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: i32, language: &str) -> Track {
        Track { id, name: language.to_string().into(), language: language.into(), pictures: false }
    }

    fn ids(tracks: &[&Track]) -> Vec<i32> {
        tracks.iter().map(|track| track.id).collect()
    }

    #[test]
    fn other_languages_fold_away_but_never_the_shown_one() {
        let tracks = [track(1, "eng"), track(2, "fre"), track(3, "ger"), track(4, "spa"), track(5, "und")];
        let wanted = languages(&["en".into()]);
        let (first, others) = split(&tracks, &wanted, Words::Track(1));
        assert_eq!((ids(&first), ids(&others)), (vec![1, 5], vec![2, 3, 4]));
        assert_eq!(names(&others), "French, German, Spanish");
        let (first, others) = split(&tracks, &wanted, Words::Track(3));
        assert_eq!((ids(&first), ids(&others)), (vec![1, 3, 5], vec![2, 4]));
    }

    #[test]
    fn one_other_language_is_not_folded() {
        let tracks = [track(1, "eng"), track(2, "fre")];
        let (first, others) = split(&tracks, &languages(&[]), Words::Off);
        assert_eq!((ids(&first), others.len()), (vec![1, 2], 0));
    }
}
