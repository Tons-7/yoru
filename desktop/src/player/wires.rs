use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{App, AppContext as _, AsyncApp, ClipboardItem, Context, Image, ImageFormat, SharedString, Window};

use super::core::{Core, Room, converted};
use super::{FIRST, LONG_NOTICE, Player};
use crate::actions::{Choose, Show, choose_release};
use crate::nav;
use crate::player::panels::desk::Tune;
use crate::player::panels::{Cannot, Did, Do, Facts, Moment, Playing, Track, Tracks, Words, room};
use crate::rules::options::encoder_name;
use crate::rules::watching::By;
use crate::server::Client;
use crate::server::episodes::Audio;
use crate::server::stream::{Plan, Stream, Track as Sent};
use crate::state::places::Watch as Place;
use crate::state::store::{Change, here};
use crate::state::undo;
use crate::system::shell;
use crate::video::sharper::{self, Level, Mode, Stage as Sharp};
use crate::video::smooth::{self, Rate, Stage as Motion};
use crate::video::voice::{Boost, Settings};
use crate::video::{AnyTrack, Brightening, Own, Softening, Stage, Status, files, titles_name};

const PICTURES: [&str; 4] = ["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"];
const NO_LIST: &str = "Only episodes have releases";
pub const HOST_CHANGES: &str = "The host changes what's playing.";
const NO_SCREENSHOT: &str = "Couldn't take a screenshot";
pub const NOT_ON_A_TV: &str = "Not while it plays on a TV";
const NOT_IN_A_ROOM: &str = "Leave the room to cast";
const NOT_AWAY: &str = "A TV can be used only from the same network as Yoru";
const SAVED_HERE: &str = "Plays from this device's own copy";
const METHOD: &str = "Played as it is, by Yoru's own player";
const TITLE_MOST: usize = 60;
pub const OWN_FILE: i32 = 900_000;
const JIMAKU: i32 = 1_000_000;
const RATES: [(&str, Rate); 4] =
    [("auto", Rate::Auto), ("low", Rate::Lowest), ("mid", Rate::Middle), ("high", Rate::Highest)];

const LANGUAGES: [(&str, &[&str]); 65] = [
    ("English", &["en", "eng", "english"]),
    ("Spanish", &["es", "spa", "spanish"]),
    ("Portuguese", &["pt", "por", "portuguese"]),
    ("French", &["fr", "fre", "fra", "french"]),
    ("German", &["de", "ger", "deu", "german"]),
    ("Italian", &["it", "ita", "italian"]),
    ("Russian", &["ru", "rus", "russian"]),
    ("Arabic", &["ar", "ara", "arabic"]),
    ("Chinese", &["zh", "chi", "zho", "chinese"]),
    ("Korean", &["ko", "kor", "korean"]),
    ("Indonesian", &["id", "ind", "indonesian"]),
    ("Vietnamese", &["vi", "vie", "vietnamese"]),
    ("Thai", &["th", "tha", "thai"]),
    ("Japanese", &["ja", "jpn", "jap", "japanese"]),
    ("Polish", &["pl", "pol", "polish"]),
    ("Turkish", &["tr", "tur", "turkish"]),
    ("Hindi", &["hi", "hin", "hindi"]),
    ("Tamil", &["ta", "tam", "tamil"]),
    ("Telugu", &["te", "tel", "telugu"]),
    ("Bengali", &["bn", "ben", "bengali"]),
    ("Malayalam", &["ml", "mal", "malayalam"]),
    ("Kannada", &["kn", "kan", "kannada"]),
    ("Marathi", &["mr", "mar", "marathi"]),
    ("Gujarati", &["gu", "guj", "gujarati"]),
    ("Punjabi", &["pa", "pan", "punjabi"]),
    ("Urdu", &["ur", "urd", "urdu"]),
    ("Dutch", &["nl", "nld", "dut", "dutch"]),
    ("Swedish", &["sv", "swe", "swedish"]),
    ("Norwegian", &["no", "nor", "nb", "nob", "nn", "nno", "norwegian"]),
    ("Danish", &["da", "dan", "danish"]),
    ("Finnish", &["fi", "fin", "finnish"]),
    ("Icelandic", &["is", "isl", "ice", "icelandic"]),
    ("Czech", &["cs", "ces", "cze", "czech"]),
    ("Slovak", &["sk", "slk", "slo", "slovak"]),
    ("Slovenian", &["sl", "slv", "slovenian"]),
    ("Hungarian", &["hu", "hun", "hungarian"]),
    ("Romanian", &["ro", "ron", "rum", "romanian"]),
    ("Bulgarian", &["bg", "bul", "bulgarian"]),
    ("Serbian", &["sr", "srp", "serbian"]),
    ("Croatian", &["hr", "hrv", "croatian"]),
    ("Bosnian", &["bs", "bos", "bosnian"]),
    ("Macedonian", &["mk", "mkd", "mac", "macedonian"]),
    ("Albanian", &["sq", "sqi", "alb", "albanian"]),
    ("Greek", &["el", "ell", "gre", "greek"]),
    ("Ukrainian", &["uk", "ukr", "ukrainian"]),
    ("Belarusian", &["be", "bel", "belarusian"]),
    ("Lithuanian", &["lt", "lit", "lithuanian"]),
    ("Latvian", &["lv", "lav", "latvian"]),
    ("Estonian", &["et", "est", "estonian"]),
    ("Catalan", &["ca", "cat", "catalan"]),
    ("Basque", &["eu", "eus", "baq", "basque"]),
    ("Galician", &["gl", "glg", "galician"]),
    ("Welsh", &["cy", "cym", "wel", "welsh"]),
    ("Hebrew", &["he", "heb", "iw", "hebrew"]),
    ("Persian", &["fa", "fas", "per", "persian"]),
    ("Malay", &["ms", "msa", "may", "zsm", "malay"]),
    ("Filipino", &["fil", "tl", "tgl", "filipino", "tagalog"]),
    ("Khmer", &["km", "khm", "khmer"]),
    ("Burmese", &["my", "mya", "bur", "burmese"]),
    ("Mongolian", &["mn", "mon", "mongolian"]),
    ("Georgian", &["ka", "kat", "geo", "georgian"]),
    ("Armenian", &["hy", "hye", "arm", "armenian"]),
    ("Kazakh", &["kk", "kaz", "kazakh"]),
    ("Cantonese", &["yue", "cantonese"]),
    ("Latin", &["la", "lat", "latin"]),
];

pub fn language(tag: &str) -> Option<String> {
    let main = tag.trim().split(['-', '_']).next().unwrap_or_default().to_lowercase();
    if main.is_empty() || main == "und" {
        return None;
    }
    let known = LANGUAGES.iter().find(|(_, tags)| tags.contains(&main.as_str()));
    Some(known.map_or_else(|| main.to_uppercase(), |(name, _)| (*name).to_string()))
}

pub fn track_name(tag: &str, title: &str, at: usize, shared: bool) -> String {
    let title: String = title.trim().chars().take(TITLE_MOST).collect();
    match language(tag) {
        Some(name) if !title.is_empty() && name == name.to_uppercase() => title,
        Some(name) if title.is_empty() || !shared => name,
        Some(name) => format!("{name} · {title}"),
        None if title.is_empty() => format!("Track {at}"),
        None => title,
    }
}

fn number_of(words: Words) -> Option<i32> {
    match words {
        Words::Off => None,
        Words::Track(track) => Some(track),
        Words::Own => Some(OWN_FILE),
        Words::Jimaku(file) => Some(JIMAKU.saturating_add(i32::try_from(file).unwrap_or(i32::MAX))),
    }
}

fn words_of(track: Option<i32>) -> Words {
    match track {
        None => Words::Off,
        Some(OWN_FILE) => Words::Own,
        Some(track) if track >= JIMAKU => Words::Jimaku(i64::from(track - JIMAKU)),
        Some(track) => Words::Track(track),
    }
}

fn rate_of(word: &str) -> Rate {
    RATES.into_iter().find(|(known, _)| *known == word).map(|(_, rate)| rate).unwrap_or_default()
}

fn boost(word: &str) -> Boost {
    match word {
        "medium" => Boost::Medium,
        "high" => Boost::High,
        _ => Boost::Off,
    }
}

fn sound(tune: &Tune) -> Settings {
    Settings {
        dialogue: boost(&tune.voice),
        volume: boost(&tune.boost),
        night: tune.night,
        headphones: tune.headphones,
        mono: tune.mono,
        ..Settings::default()
    }
}

fn motion(tune: &Tune, screen: f64) -> smooth::Wish {
    let rate = rate_of(&tune.rate);
    smooth::Wish { on: tune.smooths(), rate, held: tune.held, screen, ..smooth::Wish::default() }
}

fn sharpened(tune: &Tune) -> sharper::Wish {
    let mode = match tune.mode.as_str() {
        "B" => Mode::B,
        "C" => Mode::C,
        "A+A" => Mode::AA,
        "B+B" => Mode::BB,
        "C+A" => Mode::CA,
        _ => Mode::A,
    };
    let level = match tune.sharper_here.as_str() {
        "light" => Some(Level::Light),
        "balanced" => Some(Level::Balanced),
        "full" => Some(Level::Full),
        _ => None,
    };
    sharper::Wish { on: tune.sharpens(), mode, level }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keeping {
    file: String,
    smooth: Motion,
    sharper: Sharp,
    level: Option<Level>,
}

impl Keeping {
    fn fell(&self, now: &Self) -> Option<String> {
        if self.file != now.file {
            return None;
        }
        if self.smooth == Motion::On && now.smooth == Motion::Slow {
            return Some(smooth::TOO_SLOW.into());
        }
        if self.sharper == Sharp::On && now.sharper == Sharp::Slow {
            return Some(concat!("The sharper picture turned itself off: ", here!(), " was falling behind.").into());
        }
        let level = now.level.filter(|level| self.level.is_some_and(|was| *level < was))?;
        let level = level_word(Some(level));
        Some(format!("The sharper picture went down to {level}: {} was falling behind.", here!()))
    }
}

fn level_word(level: Option<Level>) -> &'static str {
    match level {
        Some(Level::Light) => "light",
        Some(Level::Balanced) => "balanced",
        Some(Level::Full) | None => "full",
    }
}

fn sharper_words(status: &sharper::Status, mode: &str) -> SharedString {
    let level = level_word(status.level);
    let mode = if level == "light" { "A" } else { mode };
    match &status.stage {
        Sharp::Off => "".into(),
        Sharp::Starting => "Starting".into(),
        Sharp::Bright => "Not used while the picture is shown in HDR".into(),
        Sharp::On => format!("On · {level} · mode {mode}").into(),
        Sharp::Slow => concat!("Off, too slow on ", here!()).into(),
        Sharp::Failed(_) => "Stopped, it couldn't run here".into(),
    }
}

fn softened_words(status: &Softening) -> SharedString {
    match status {
        Softening { trouble: Some(_), .. } => "Flashing can't be softened here".into(),
        Softening { on: true, .. } => "Flashing softened".into(),
        _ => "".into(),
    }
}

fn brighter_words(status: Brightening) -> SharedString {
    match status {
        Brightening::Off => "".into(),
        Brightening::Starting => "Starting".into(),
        Brightening::On => "Converted with RTX Video HDR".into(),
        Brightening::Not(why) => why.into(),
    }
}

fn hertz(window: &Window, cx: &App) -> f64 {
    let each = window.display(cx).and_then(|display| display.refresh_interval());
    each.map(|each| each.as_secs_f64()).filter(|each| *each > 0.).map_or(0., |each| 1. / each)
}

fn some_of(status: &Status, kind: &str) -> Vec<Track> {
    let mine: Vec<_> = status.tracks.iter().filter(|track| format!("{:?}", track.kind) == kind).collect();
    let shared = |tag: &str| mine.iter().filter(|other| language(&other.language) == language(tag)).nth(1).is_some();
    let named = |at: usize, track: &AnyTrack| match kind {
        "Subtitles" => titles_name(track, &status.tracks, at + 1),
        _ => track_name(&track.language, &track.title, at + 1, shared(&track.language)),
    };
    let made = mine.iter().enumerate().map(|(at, track)| Track {
        id: track.index,
        name: named(at, track).into(),
        language: track.language.clone(),
        pictures: PICTURES.contains(&track.codec.as_str()),
    });
    made.collect()
}

fn lacks_dub(sounds: &[Track], sound: Option<i32>) -> bool {
    let english = |track: &Track| language(&track.language).as_deref() == Some("English");
    let heard = sounds.iter().find(|track| Some(track.id) == sound);
    !sounds.iter().any(english) && heard.is_some_and(|track| language(&track.language).is_some())
}

fn tracks(status: &Status, chosen: Audio, shown: Option<i32>, made: Option<&Stream>) -> Tracks {
    let heard = |made: &Stream| {
        let track = made.audio.get(usize::try_from(made.audio_track).ok()?)?;
        i32::try_from(track.index).ok()
    };
    let sounds = made.map_or_else(|| some_of(status, "Sound"), converted::sounds);
    let sound = made.map_or(status.picked.1, heard);
    let ready = status.stage == Stage::Ready;
    Tracks {
        ready,
        no_dub: ready && chosen == Audio::Dub && lacks_dub(&sounds, sound),
        sounds,
        sound,
        words: made.map_or_else(|| some_of(status, "Subtitles"), converted::words),
        shown: words_of(shown),
        unshown: made.map(converted::unshown).unwrap_or_default(),
        ..Tracks::default()
    }
}

async fn copied(file: &std::path::Path, cx: &mut AsyncApp) -> bool {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    if !cfg!(target_os = "linux") || !wayland {
        return false;
    }
    let file = file.to_path_buf();
    let Ok(bytes) = cx.background_spawn(async move { std::fs::read(file) }).await else { return false };
    let picture = Image::from_bytes(ImageFormat::Png, bytes);
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_image(&picture)));
    true
}

fn codec_name(codec: &str) -> String {
    if codec == "h264" { "H.264".into() } else { codec.to_uppercase() }
}

fn source_words(status: &Status) -> String {
    let picture = status.tracks.iter().find(|track| track.size.1 > 0);
    let sound = status.tracks.iter().find(|track| Some(track.index) == status.picked.1);
    let mut words = Vec::new();
    if let Some(track) = picture {
        words.extend([codec_name(&track.codec), format!("{}×{}", track.size.0, track.size.1)]);
    }
    if let Some(track) = sound {
        words.push(codec_name(&track.codec));
        words.extend((track.channels > 0).then(|| format!("{} ch", track.channels)));
    }
    words.retain(|word| !word.is_empty());
    words.join(" · ")
}

fn told_words(words: impl IntoIterator<Item = String>) -> String {
    words.into_iter().filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn heard_in(made: &Stream) -> Option<&Sent> {
    made.audio.get(usize::try_from(made.audio_track).ok()?)
}

fn made_from(made: &Stream) -> Option<String> {
    let video = made.video.as_ref()?;
    let when = |on: bool, words: String| if on { words } else { String::new() };
    let range = match video.transfer.as_str() {
        _ if video.dv_profile > 0 => format!("Dolby Vision {}", video.dv_profile),
        "smpte2084" => "HDR10".into(),
        "arib-std-b67" => "HLG".into(),
        _ => String::new(),
    };
    let woven = matches!(video.field_order.as_str(), "tt" | "bb" | "tb" | "bt");
    let sound = heard_in(made);
    Some(told_words([
        codec_name(&video.codec),
        video.profile.clone(),
        when(video.width > 0 && video.height > 0, format!("{}×{}", video.width, video.height)),
        when(video.bit_depth > 0, format!("{}-bit", video.bit_depth)),
        range,
        when(woven, "interlaced".into()),
        sound.map(|track| codec_name(&track.codec)).unwrap_or_default(),
        sound.filter(|track| track.channels > 0).map(|track| format!("{} ch", track.channels)).unwrap_or_default(),
    ]))
}

fn encoder_words(plan: &Plan) -> String {
    let codec = &plan.video_codec;
    if plan.video_copy || codec.is_empty() { String::new() } else { format!("{} ({codec})", encoder_name(codec)) }
}

fn sent_words(made: &Stream) -> String {
    let plan = &made.plan;
    let picture = match plan.video_codec.split_once('_') {
        _ if plan.video_copy => made.video.as_ref().map(|track| codec_name(&track.codec)).unwrap_or_default(),
        Some((codec @ ("hevc" | "av1"), _)) => codec_name(codec),
        _ => codec_name("h264"),
    };
    let layout = match plan.channels {
        0 => String::new(),
        2 => "stereo".into(),
        channels => format!("{channels} ch"),
    };
    let codec = if plan.audio_codec.is_empty() { "aac" } else { &plan.audio_codec };
    let sound = match plan.audio_copy {
        true => heard_in(made).map(|track| codec_name(&track.codec)).unwrap_or_default(),
        false => format!("{} {layout}", codec_name(codec)).trim().to_string(),
    };
    told_words([picture, sound])
}

fn facts(core: &Core, status: &Status, wish: smooth::Wish, mode: &str) -> Facts {
    let picture = status.tracks.iter().find(|track| track.size.1 > 0);
    let fps = picture.map_or(0., |track| track.rate);
    let motion = core.screen().map(|screen| screen.motion()).unwrap_or_default();
    let running = (motion.stage == Motion::On).then_some(motion.fps);
    let known = fps > 0. && wish.screen > 0.;
    let rates = if known { smooth::choices(wish.screen, fps) } else { Vec::new() };
    let word = |rate: Rate| RATES.into_iter().find(|(_, known)| *known == rate).map_or("auto", |(word, _)| word);
    let made = core.made().filter(|_| !core.plays_saved());
    let method = match (made, core.saved_quality()) {
        (Some(made), _) => converted::method(&made.plan, core.asked()),
        (None, Some(step)) => saved_copy(step),
        (None, None) => METHOD.into(),
    };
    Facts {
        height: picture.map_or(0, |track| i64::from(track.size.1)),
        fps,
        shown_fps: (motion.shown > 0).then_some(f64::from(motion.shown)),
        screen: wish.screen,
        best_screen: core.screen().map_or(0., |screen| screen.best_rate()),
        method: method.into(),
        source: made.and_then(made_from).unwrap_or_else(|| source_words(status)).into(),
        encoder: made.map(|made| encoder_words(&made.plan)).unwrap_or_default().into(),
        sent: made.map(sent_words).unwrap_or_default().into(),
        network: core.network(status.length),
        picture: core.screen().map(|screen| softened_words(&screen.softening())).unwrap_or_default(),
        hdr: core
            .screen()
            .map(|screen| screen.hdr().map_or_else(|| brighter_words(screen.brighter()), |hdr| hdr.words().into()))
            .unwrap_or_default(),
        smooth: if wish.on { motion.text() } else { String::new() }.into(),
        sharper: core.screen().map(|screen| sharper_words(&screen.sharper(), mode)).unwrap_or_default(),
        smooth_stopped: motion.stage == Motion::Slow,
        rates: rates.into_iter().map(|(rate, words)| (word(rate).into(), words.into())).collect(),
        rate: if known { word(smooth::chosen(wish.rate, wish.screen, fps)) } else { "" }.into(),
        rate_hint: if known { smooth::hint(wish.rate, wish.screen, fps, running) } else { String::new() }.into(),
        drawn: core.screen().map_or(0, |screen| screen.shown()),
        dropped: status.dropped,
        ..Facts::default()
    }
}

pub fn saved_copy(step: &str) -> String {
    format!("Saved copy, {step}p")
}

fn playing(core: &Core, away: bool) -> Playing {
    let facts = core.facts();
    let Some(place) = core.place() else {
        return Playing { title: facts.title.clone(), local: true, ..Playing::default() };
    };
    let session = core.session().cloned().unwrap_or_default();
    Playing {
        show: place.show,
        episode: place.episode,
        title: facts.title.clone(),
        stream: core.opened().map(|opened| opened.id.clone()).unwrap_or_default(),
        local: session.source == "local",
        saved: core.plays_saved(),
        step: core.saved_quality().unwrap_or_default().into(),
        source: session.stream_url,
        hash: session.info_hash,
        release: session.title.into(),
        picked: place.release.clone(),
        size: session.size,
        away,
        first_or_last: facts.first_or_last,
        film: facts.film,
        lone: facts.lone,
    }
}

fn moment(status: &Status, seeking: bool) -> Moment {
    Moment {
        position: status.seconds,
        length: status.length,
        ahead: (status.read_to - status.seconds).max(0.),
        playing: status.playing,
        waiting: status.waiting,
        ready: status.ready,
        seeking,
        ended: status.ended,
    }
}

impl Player {
    fn forget_room(&mut self, cx: &mut Context<Self>) {
        self.core.update(cx, |core, _| core.forget_room());
        if let Some(place) = &mut self.plays {
            place.room = None;
        }
        nav::yoru(cx).update(cx, |yoru, cx| {
            yoru.desk.forget_room();
            cx.notify();
        });
    }

    pub fn feed(&mut self, window: &Window, cx: &mut Context<Self>) {
        let session = room::session(cx);
        let session = session.read(cx);
        let room = Room { on: session.inside(), host: session.can_pick(), leads: session.hosting() };
        let present = |room: &crate::server::rooms::Room| room.members.iter().filter(|one| one.connected).count();
        let friends = session.room().filter(|_| room.on).map_or(0, present).saturating_sub(1);
        let desk = self.desk.read(cx);
        let (marking, tune) = (desk.mark.is_some(), desk.tune(cx));
        let wish = motion(&tune, hertz(window, cx));
        let had_link = std::mem::replace(&mut self.had_link, session.link().is_some());
        if session.link().is_none() && (had_link || self.core.read(cx).room().on && !room.on) {
            let player = cx.weak_entity();
            cx.defer(move |cx| {
                player.update(cx, |player, cx| player.forget_room(cx)).ok();
            });
        }
        self.core.update(cx, |core, cx| {
            core.friends = friends;
            if core.room() != room {
                core.set_room(room, cx);
            }
            core.set_marking(marking, cx);
            core.set_tune(sound(&tune), wish);
            core.set_sharper(sharpened(&tune));
            core.set_brighter(tune.brighter);
            core.set_picture(tune.fill, tune.soften);
        });
        if let Some(words) = self.core.update(cx, |core, cx| core.question(cx)) {
            let core = self.core.downgrade();
            window.defer(cx, move |window, cx| converted::ask(words, core, window, cx));
        }
        let away = !here(cx).read(cx).yoru().is_here();
        let core = self.core.read(cx);
        let status = core.status();
        let facts_now = core.facts().clone();
        let (playing, mut moment) = (playing(core, away), moment(&status, self.seek.read(cx).holding()));
        if moment.length <= 0. {
            moment.position = core.starts_at();
        }
        let (casts, on_tv) = (core.tv().is_some(), core.tracks_on_tv());
        let made = if casts { on_tv.as_ref() } else { core.made() };
        let told = tracks(&status, core.chosen_audio(cx), core.titles(), made);
        let ready = told.ready && (!casts || on_tv.is_some());
        let tracks = Tracks { one_voice: core.saved_quality().is_some(), ready, ..told };
        let facts = facts(core, &status, wish, &tune.mode);
        let keeping = core.screen().map(|screen| {
            let sharper = screen.sharper();
            Keeping {
                file: core.opened().map(|opened| opened.id.clone()).unwrap_or_default(),
                smooth: screen.motion().stage,
                level: sharper.level.or(self.keeping.level).filter(|_| sharpened(&tune).level.is_none()),
                sharper: sharper.stage,
            }
        });
        let (sleep, delay, live) = (core.sleep(cx), core.delay(), core.place().is_some());
        let host = room.guest().then(|| SharedString::from(HOST_CHANGES));
        let far = casts.then(|| SharedString::from(NOT_ON_A_TV));
        let cannot = Cannot {
            speed: far.clone(),
            sharper: far.clone(),
            smooth: far.clone(),
            sound: far.clone(),
            files: None,
            screenshot: far.clone(),
            fill: far.clone(),
            soften: far.clone(),
            own_window: far.clone(),
            release: (!live).then(|| SharedString::from(NO_LIST)).or(host.clone()).or(far),
            next: host.clone().or_else(|| facts_now.next.is_none().then(|| self.no_next(cx))),
            previous: host.or(facts_now.previous.is_none().then(|| FIRST.into())),
            ..Cannot::nothing_yet()
        };
        self.desk.update(cx, |desk, cx| {
            desk.plays(playing, cx);
            desk.tell(tracks, facts, cx);
            desk.moves(moment, cx);
            desk.together = room.on;
            if (desk.sleep, desk.delay) != (sleep, delay) || desk.cannot != cannot {
                (desk.sleep, desk.delay, desk.cannot) = (sleep, delay, cannot);
                cx.notify();
            }
        });
        let Some(keeping) = keeping.filter(|now| *now != self.keeping) else { return };
        let fell = self.keeping.fell(&keeping);
        self.keeping = keeping;
        if let Some(words) = fell {
            self.say_for(words, LONG_NOTICE, cx);
        }
    }

    pub fn obey(&mut self, order: &Do, window: &mut Window, cx: &mut Context<Self>) {
        match order {
            Do::Play => self.set_playing(true, cx),
            Do::Pause => self.set_playing(false, cx),
            Do::Seek(to) => {
                let to = *to;
                self.core.update(cx, |core, cx| core.seek(to, cx));
                self.wake(cx);
            }
            Do::Speed(speed) => {
                let speed = *speed;
                self.core.update(cx, |core, cx| core.set_speed(speed, cx));
            }
            Do::Pull(pull) => {
                let pull = *pull;
                self.core.update(cx, |core, _| core.set_pull(pull));
            }
            Do::Sound(track) => {
                let track = *track;
                self.core.update(cx, |core, cx| core.pick_sound(track, cx));
            }
            Do::Words(words) => {
                let track = number_of(*words);
                self.core.update(cx, |core, cx| core.pick_titles(track, cx));
            }
            Do::Script { shown, name, ass } => match files::read(name, ass.as_bytes()) {
                Ok(script) => {
                    let track = number_of(*shown).unwrap_or(OWN_FILE);
                    let own = Own { track, script: Arc::new(script) };
                    self.core.update(cx, |core, cx| {
                        core.add_script(own);
                        core.pick_titles(Some(track), cx);
                    });
                }
                Err(why) => {
                    self.desk.update(cx, |desk, _| desk.loaded.retain(|(words, _)| words != shown));
                    undo::warn(why.to_string(), None, cx);
                }
            },
            Do::Delay(delay) => {
                let delay = *delay;
                self.core.update(cx, |core, cx| core.set_delay(delay, cx));
            }
            Do::Tune(_) => self.core.read(cx).wish_changed(cx),
            Do::Sleep(sleep) => {
                let sleep = *sleep;
                self.core.update(cx, |core, cx| core.set_sleep(sleep, cx));
            }
            Do::Open { pick, release, from } => {
                let old = self.core.read(cx).place().and_then(|place| place.room.clone());
                let place = Place { release: release.clone(), room: old, ..Place::new(pick.anime_id, pick.episode) };
                let from = from.unwrap_or_default();
                self.core.update(cx, |core, cx| core.go_from(place, from, cx));
            }
            Do::Next => self.next(By::Button, cx),
            Do::Previous => self.previous(cx),
            Do::ChooseRelease => self.choose_release(window, cx),
            Do::AskAudio(word) | Do::PickAudio(word) => {
                let audio = match word.as_str() {
                    "dub" => Audio::Dub,
                    "either" => Audio::Either,
                    _ => Audio::Sub,
                };
                let by_hand = matches!(order, Do::PickAudio(_));
                self.core.update(cx, |core, cx| core.choose_audio(audio, by_hand, cx));
            }
            Do::Screenshot => self.screenshot(cx),
            Do::OwnWindow => self.own_window(window, cx),
            Do::HideDock => {
                if self.panels.read(cx).dock_open(cx) {
                    self.toggle_dock(window, cx);
                }
            }
            Do::Reopen => self.core.update(cx, |core, cx| core.open_here_again(cx)),
            Do::Outside => self.open_outside(cx),
            Do::ToShow => self.to_show(window, cx),
            Do::Say(words) => self.say_for(words.clone(), super::LONG_NOTICE, cx),
        }
    }

    pub fn did(&mut self, did: Did, cx: &mut Context<Self>) {
        self.desk.update(cx, |desk, cx| desk.did(did, cx));
    }

    pub fn screenshot(&mut self, cx: &mut Context<Self>) {
        if crate::hidden() {
            return self.say("No screenshots in a hidden run", cx);
        }
        if self.core.read(cx).tv().is_some() {
            return self.say(NOT_ON_A_TV, cx);
        }
        let (tell, told) = oneshot::channel();
        let core = self.core.read(cx);
        let (title, line) = (core.facts().title.to_string(), core.facts().line.to_string());
        core.with_screen(|screen| {
            screen.take_screenshot(title, line, move |saved| drop(tell.send(saved)));
        });
        cx.spawn(async move |player, cx| {
            let words = match told.await {
                Ok(Ok(saved)) if shell::save(&saved.path) => return,
                Ok(Ok(saved)) if saved.copied || copied(&saved.path, cx).await => "Screenshot saved and copied",
                Ok(Ok(_)) => "Screenshot saved",
                Ok(Err(why)) => {
                    eprintln!("screenshot: {why:#}");
                    NO_SCREENSHOT
                }
                Err(_) => NO_SCREENSHOT,
            };
            player.update(cx, |player, cx| player.say(words, cx)).ok();
        })
        .detach();
    }

    pub fn open_outside(&mut self, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.play_outside(cx));
    }

    pub fn cannot_cast(&self, cx: &Context<Self>) -> Option<&'static str> {
        let core = self.core.read(cx);
        match (core.room().on, core.plays_saved()) {
            (true, _) => Some(NOT_IN_A_ROOM),
            (_, true) => Some(SAVED_HERE),
            _ if core.away(cx) => Some(NOT_AWAY),
            _ => None,
        }
    }

    pub fn cast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cannot_cast(cx).is_none() && self.core.read(cx).place().is_some() {
            super::televisions::open(cx.weak_entity(), window, cx);
        }
    }

    pub fn can_choose_release(&self, cx: &Context<Self>) -> bool {
        self.core.read(cx).place().is_some() && self.desk.read(cx).cannot.release.is_none()
    }

    pub fn choose_release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_choose_release(cx) {
            return;
        }
        let core = self.core.read(cx);
        let facts = core.facts().clone();
        let current = core.session().map(|session| session.info_hash.clone()).unwrap_or_default();
        let by_hand = core.by_hand();
        let cover = Some(facts.cover.to_string()).filter(|cover| !cover.is_empty());
        let show = Show { id: facts.show, title: facts.title.to_string(), cover, ..Show::default() };
        let choose = Choose::play(&show, facts.episode, 0).current(current, by_hand);
        let player = cx.weak_entity();
        let automatic = move |_: &mut Window, cx: &mut App| {
            player.update(cx, |player, cx| player.back_to_automatic(cx)).ok();
        };
        choose_release(if by_hand { choose.on_automatic(automatic) } else { choose }, window, cx);
    }

    fn back_to_automatic(&mut self, cx: &mut Context<Self>) {
        let Some((show, episode)) = self.core.read(cx).place().map(|place| (place.show, place.episode)) else { return };
        let core = self.core.downgrade();
        Change::new(move |yoru: &Client| yoru.play_automatic(show, episode))
            .failing("Couldn't go back to automatic")
            .then(move |(), cx| {
                core.update(cx, |core, cx| {
                    if core.place().is_some_and(|place| (place.show, place.episode) == (show, episode)) {
                        core.back_to_automatic(cx);
                    }
                })
                .ok();
            })
            .send(cx);
    }

    pub fn watch_together(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panels.update(cx, |panels, cx| panels.watch_together(window, cx));
        self.wake(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_converted_file_tells_what_it_was_and_what_is_sent() {
        let video = Sent {
            codec: "hevc".into(),
            profile: "Main 10".into(),
            width: 1920,
            height: 1080,
            bit_depth: 10,
            transfer: "smpte2084".into(),
            field_order: "tt".into(),
            ..Sent::default()
        };
        let sound = Sent { codec: "flac".into(), channels: 6, ..Sent::default() };
        let plan = Plan { video_codec: "h264_nvenc".into(), audio_codec: "aac".into(), channels: 2, ..Plan::default() };
        let made = Stream { video: Some(video), audio: vec![sound], plan, ..Stream::default() };
        let source = "HEVC · Main 10 · 1920×1080 · 10-bit · HDR10 · interlaced · FLAC · 6 ch";
        assert_eq!(made_from(&made).as_deref(), Some(source));
        assert_eq!(encoder_words(&made.plan), "NVIDIA (h264_nvenc)");
        assert_eq!(sent_words(&made), "H.264 · AAC stereo");
        let copied = Plan { video_copy: true, audio_copy: true, ..Plan::default() };
        assert_eq!(encoder_words(&copied), "");
        assert_eq!(sent_words(&Stream { plan: copied, ..made }), "HEVC · FLAC");
        assert_eq!(made_from(&Stream::default()), None);
    }

    #[test]
    fn converting_to_hdr_says_what_runs_or_why_not() {
        assert_eq!(brighter_words(Brightening::Off), "");
        assert_eq!(brighter_words(Brightening::On), "Converted with RTX Video HDR");
        assert_eq!(brighter_words(Brightening::Not("This video is already HDR.".into())), "This video is already HDR.");
    }

    #[test]
    fn tracks_are_named_by_language_and_by_title_when_there_are_two() {
        assert_eq!(track_name("eng", "Dialogue", 1, false), "English");
        assert_eq!(track_name("eng", "Signs", 2, true), "English · Signs");
        assert_eq!(track_name("und", "Commentary", 2, true), "Commentary");
        assert_eq!(track_name("", " ", 3, false), "Track 3");
        assert_eq!(track_name("pol", "", 1, false), "Polish");
        assert_eq!(
            (track_name("qxx", "", 1, false), track_name("qxx", "Elvish", 1, false)),
            ("QXX".into(), "Elvish".into())
        );
        let tags: Vec<_> = LANGUAGES.iter().flat_map(|(_, tags)| *tags).collect();
        assert_eq!(tags.iter().collect::<std::collections::HashSet<_>>().len(), tags.len());
    }

    #[test]
    fn what_was_read_ahead_never_goes_below_nothing() {
        let status = Status { seconds: 20., read_to: 5., length: 100., ..Status::default() };
        assert_eq!(moment(&status, false).ahead, 0.);
        assert_eq!(moment(&Status { read_to: 50., ..status }, false).ahead, 30.);
    }

    #[test]
    fn every_kind_of_subtitles_finds_its_way_back() {
        for words in [Words::Off, Words::Own, Words::Track(4), Words::Jimaku(0), Words::Jimaku(12)] {
            assert_eq!(words_of(number_of(words)), words);
        }
    }

    #[test]
    fn this_pc_decides_before_the_shared_switch() {
        let tune = |smooth, here: &str| Tune { smooth, smooth_here: here.into(), ..Tune::default() };
        assert!(motion(&tune(true, "auto"), 120.).on && motion(&tune(false, "on"), 120.).on);
        assert!(!motion(&tune(true, "off"), 120.).on && !motion(&tune(false, "auto"), 120.).on);
        assert_eq!((rate_of("mid"), rate_of("nonsense")), (Rate::Middle, Rate::Auto));
    }

    #[test]
    fn stepping_down_is_said_once_and_only_when_yoru_did_it() {
        let at = |smooth: Motion, sharper: Sharp, level| Keeping { file: "a".into(), smooth, sharper, level };
        let full = at(Motion::On, Sharp::On, Some(Level::Full));
        let said = |now: &Keeping| full.fell(now).unwrap_or_default();
        assert_eq!(said(&at(Motion::Slow, Sharp::On, Some(Level::Full))), smooth::TOO_SLOW);
        assert!(said(&at(Motion::On, Sharp::Starting, Some(Level::Light))).contains("down to light"));
        assert!(said(&at(Motion::On, Sharp::Slow, Some(Level::Full))).contains("turned itself off"));
        assert_eq!(said(&full) + &said(&at(Motion::Off, Sharp::Off, None)), "");
        assert_eq!(said(&Keeping { file: "b".into(), ..at(Motion::Slow, Sharp::Slow, None) }), "");
        assert_eq!(at(Motion::On, Sharp::On, Some(Level::Light)).fell(&full), None);
    }

    #[test]
    fn the_sharper_picture_follows_this_pc() {
        let tune = |on, here: &str| Tune { sharper: on, sharper_here: here.into(), ..Tune::default() };
        assert!(!sharpened(&tune(true, "off")).on && !sharpened(&tune(false, "auto")).on);
        assert!(sharpened(&tune(true, "auto")).on && sharpened(&tune(false, "light")).on);
        assert_eq!(sharpened(&tune(true, "auto")).level, None);
        let status = sharper::Status { stage: Sharp::On, level: Some(Level::Balanced), cost: None };
        assert_eq!(sharper_words(&status, "B").as_ref(), "On · balanced · mode B");
    }

    #[test]
    fn a_missing_dub_is_told_only_when_the_languages_are_known() {
        let track = |id, language: &str| Track { id, language: language.into(), ..Track::default() };
        assert!(lacks_dub(&[track(1, "jpn")], Some(1)));
        assert!(!lacks_dub(&[track(1, "jpn"), track(2, "eng")], Some(1)));
        assert!(!lacks_dub(&[track(1, "")], Some(1)) && !lacks_dub(&[], None));
    }

    #[test]
    fn sound_settings_keep_their_words() {
        let told = sound(&Tune { voice: "high".into(), boost: "medium".into(), night: true, ..Tune::default() });
        assert_eq!((told.dialogue, told.volume, told.night, told.mono), (Boost::High, Boost::Medium, true, false));
    }
}
