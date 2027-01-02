use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, Role, SharedString, Task, Window, div, px};
use gpui_kit::TestSupportExt as _;

use super::GAP;
use super::chat::copy;
use super::desk::{Desk, Facts, Moment, Tracks, Tune, Words};
use super::work::ask;
use crate::look::{self, Words as _, u};
use crate::parts::button::{button, icon_button};
use crate::rules::activity::{SpeedUnit, speed};
use crate::server::stream::{Health, Plan};

const WIDTH: f32 = 360.;
const EVERY: Duration = Duration::from_secs(1);
const HEALTH_TURNS: u32 = 3;
const COPIED_FOR: Duration = Duration::from_secs(2);

type Fact = (&'static str, String);

pub struct Closed;

pub struct Info {
    desk: Entity<Desk>,
    stream: String,
    health: Option<Health>,
    copied: bool,
    turns: u32,
    asking: Task<()>,
    copying: Task<()>,
    _clock: Task<()>,
}

impl EventEmitter<Closed> for Info {}

fn number(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn joined(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn method(plan: &Plan) -> String {
    let (does, why) = match (plan.video_copy, plan.audio_copy) {
        (true, true) => ("Copied as it is", if plan.for_device { "this device decodes it" } else { "" }),
        (true, false) => ("Sound converted only", plan.reason.trim_start_matches("re-encoding ")),
        _ => ("Converting", plan.reason.trim_start_matches("re-encoding ")),
    };
    joined([does.into(), why.into()])
}

fn changes(plan: &Plan) -> String {
    let capped = (plan.max_rate > 0)
        .then(|| format!("capped at {}p, {:.1} Mb/s", plan.height, plan.max_rate as f64 / 1e6))
        .unwrap_or_default();
    let said = |on: bool, words: &str| if on { words.to_string() } else { String::new() };
    joined([
        said(plan.tone_map, "HDR tone-mapped"),
        said(plan.deinterlace, "deinterlaced"),
        said(plan.soften, "flashing softened"),
        capped,
    ])
}

fn download(health: &Health, unit: SpeedUnit) -> String {
    if health.complete {
        return "Whole file on disk".into();
    }
    let people = if health.peers == 1 { "" } else { "s" };
    let fast = speed(health.mbps, unit);
    format!("{:.0}% on disk · {fast} from {} peer{people}", health.percent, health.peers)
}

fn converter(health: &Health) -> String {
    if health.speed > 0. { format!("{:.1}× real time", health.speed) } else { String::new() }
}

fn subtitles(tracks: &Tracks) -> String {
    match tracks.shown {
        Words::Off if tracks.words.is_empty() => "None".into(),
        Words::Off => "Off".into(),
        Words::Track(id) => {
            tracks.words.iter().find(|track| track.id == id).map_or("On".into(), |track| track.name.to_string())
        }
        Words::Jimaku(_) => "Japanese from Jimaku".into(),
        Words::Own => "Your file".into(),
    }
}

fn working(on: bool, running: &SharedString) -> String {
    match (on, running.is_empty()) {
        (false, _) => "Off".into(),
        (true, true) => "On".into(),
        (true, false) => running.to_string(),
    }
}

struct Told<'a> {
    facts: &'a Facts,
    moment: &'a Moment,
    tracks: &'a Tracks,
    tune: &'a Tune,
    health: Option<&'a Health>,
    unit: SpeedUnit,
}

fn lines(told: &Told) -> Vec<Fact> {
    let Told { facts, moment, tracks, tune, health, unit } = told;
    let plan = health.map(|health| &health.plan).filter(|plan| !plan.video_codec.is_empty() || plan.video_copy);
    let own = |words: &SharedString, other: String| if words.is_empty() { other } else { words.to_string() };
    let height = if facts.height > 0 { format!("{}p", facts.height) } else { String::new() };
    let frames = match facts.drawn {
        0 => String::new(),
        drawn => format!("{} of {}", facts.dropped, drawn + facts.dropped),
    };
    let shown = facts.shown_fps.map(|fps| format!("{} new pictures a second, fewer in still scenes", number(fps)));
    let smooth = joined([working(tune.smooths(), &facts.smooth), shown.unwrap_or_default()]);
    let screen = if facts.screen > 0. { format!("{:.0} Hz", facts.screen) } else { String::new() };
    let all = [
        ("Method", own(&facts.method, plan.map(method).unwrap_or_default())),
        ("Encoder", facts.encoder.to_string()),
        ("Source", own(&facts.source, height)),
        ("Sent", facts.sent.to_string()),
        ("Picture", own(&facts.picture, plan.map(changes).unwrap_or_default())),
        ("Converter", health.map(converter).unwrap_or_default()),
        ("Decoder", facts.decoder.to_string()),
        ("Buffered", format!("{:.0} s ahead", moment.ahead.max(0.))),
        ("Dropped frames", frames),
        ("Network", facts.network.map(|mbps| format!("{} arriving now", speed(mbps, *unit))).unwrap_or_default()),
        ("Download", health.map(|health| download(health, *unit)).unwrap_or_default()),
        ("Frame rate", if facts.fps > 0. { format!("{} fps", number(facts.fps)) } else { String::new() }),
        ("Screen", screen),
        ("HDR", facts.hdr.to_string()),
        ("Anime4K", working(tune.sharpens(), &facts.sharper)),
        ("Smooth motion", smooth),
        ("Picture and sound", facts.lag.map(|lag| format!("{lag:+.0} ms apart")).unwrap_or_default()),
        ("Subtitles", subtitles(tracks)),
    ];
    all.into_iter().filter(|(_, words)| !words.is_empty()).collect()
}

impl Info {
    pub fn new(desk: Entity<Desk>, cx: &mut Context<Self>) -> Self {
        let clock = cx.spawn(async move |info, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                if info.update(cx, |info, cx| info.tick(cx)).is_err() {
                    return;
                }
            }
        });
        let mut info = Self {
            desk,
            stream: String::new(),
            health: None,
            copied: false,
            turns: 0,
            asking: Task::ready(()),
            copying: Task::ready(()),
            _clock: clock,
        };
        info.tick(cx);
        info
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let stream = self.desk.read(cx).playing.stream.clone();
        if self.stream != stream {
            (self.stream, self.health, self.turns) = (stream, None, 0);
        }
        if self.turns.is_multiple_of(HEALTH_TURNS) && !self.stream.is_empty() {
            let stream = self.stream.clone();
            self.asking = ask(
                cx,
                move |yoru| yoru.stream_health(&stream),
                |info, got, cx| {
                    if let Ok(health) = got {
                        info.health = Some(health);
                        cx.notify();
                    }
                },
            );
        }
        self.turns = self.turns.wrapping_add(1);
        cx.notify();
    }

    fn lines(&self, cx: &gpui::App) -> Vec<Fact> {
        let desk = self.desk.read(cx);
        lines(&Told {
            facts: &desk.facts,
            moment: &desk.moment,
            tracks: &desk.tracks,
            tune: &desk.tune(cx),
            health: self.health.as_ref(),
            unit: SpeedUnit::from_setting(desk.prefs(cx).word("display.speed")),
        })
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let lines = self.lines(cx).into_iter().map(|(name, words)| format!("{name}: {words}"));
        copy(lines.collect::<Vec<_>>().join("\n"), cx);
        self.copied = true;
        self.copying = cx.spawn(async move |info, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            info.update(cx, |info, cx| {
                info.copied = false;
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }
}

impl Render for Info {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let rows = self.lines(cx).into_iter().map(|(name, words)| {
            div()
                .flex()
                .gap(u(8.))
                .py(u(2.))
                .small_words()
                .child(div().flex_none().w(u(120.)).text_color(look.muted).child(name))
                .child(div().flex_1().min_w_0().text_color(look.body).child(words))
        });
        let rows: Vec<_> = rows.collect();
        let most = window.viewport_size().height - u(96.).to_pixels(window.rem_size());
        div()
            .id("playback-info")
            .role(Role::Region)
            .aria_label("Playback info")
            .occlude()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .w(u(WIDTH))
            .max_w(window.viewport_size().width - u(2. * GAP).to_pixels(window.rem_size()))
            .max_h(most)
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .p(u(12.))
            .rounded(u(12.))
            .bg(look.float)
            .border(px(1.))
            .border_color(look.line)
            .shadow(look.floating())
            .text_color(look.text)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(4.))
                    .pb(u(4.))
                    .child(div().flex_1().strong_words().child("Playback info"))
                    .child(
                        button("info-copy", if self.copied { "Copied" } else { "Copy details" })
                            .plain()
                            .on_click(cx.listener(|info, _, _, cx| info.copy(cx))),
                    )
                    .child(
                        icon_button("info-close", "x", "Close playback info")
                            .plain()
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                    ),
            )
            .children(rows)
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_known_is_told() {
        let told = Told {
            facts: &Facts::default(),
            moment: &Moment { ahead: 12.4, ..Moment::default() },
            tracks: &Tracks::default(),
            tune: &Tune::default(),
            health: None,
            unit: SpeedUnit::default(),
        };
        let names: Vec<_> = lines(&told).into_iter().collect();
        assert_eq!(
            names,
            [
                ("Buffered", "12 s ahead".to_string()),
                ("Anime4K", "Off".into()),
                ("Smooth motion", "Off".into()),
                ("Subtitles", "None".into())
            ]
        );
    }

    #[test]
    fn what_this_device_always_does_is_told_as_on() {
        let facts = Facts { smooth: "On · 120 fps".into(), sharper: "On · full".into(), ..Facts::default() };
        let always = Tune { smooth_here: "on".into(), sharper_here: "full".into(), ..Tune::default() };
        let never = Tune {
            smooth: true,
            sharper: true,
            smooth_here: "off".into(),
            sharper_here: "off".into(),
            ..Tune::default()
        };
        let told = |tune: &Tune| {
            let told = Told {
                facts: &facts,
                moment: &Moment::default(),
                tracks: &Tracks::default(),
                tune,
                health: None,
                unit: SpeedUnit::default(),
            };
            let wanted = ["Anime4K", "Smooth motion"];
            lines(&told)
                .into_iter()
                .filter(|(name, _)| wanted.contains(name))
                .map(|(_, words)| words)
                .collect::<Vec<_>>()
        };
        assert_eq!(told(&always), ["On · full", "On · 120 fps"]);
        assert_eq!(told(&never), ["Off", "Off"]);
    }

    #[test]
    fn a_converted_video_says_who_makes_it_and_what_arrives() {
        let facts = Facts {
            encoder: "NVIDIA (h264_nvenc)".into(),
            sent: "H.264 · AAC stereo".into(),
            network: Some(12.),
            ..Facts::default()
        };
        let told = lines(&Told {
            facts: &facts,
            moment: &Moment::default(),
            tracks: &Tracks::default(),
            tune: &Tune::default(),
            health: None,
            unit: SpeedUnit::Bits,
        });
        let words = |name: &str| told.iter().find(|(known, _)| *known == name).map(|(_, words)| words.as_str());
        assert_eq!(words("Encoder"), Some("NVIDIA (h264_nvenc)"));
        assert_eq!(words("Sent"), Some("H.264 · AAC stereo"));
        assert_eq!(words("Network"), Some("12.0 Mbps arriving now"));
    }

    #[test]
    fn the_plan_is_told_as_today() {
        let copied = Plan { video_copy: true, audio_copy: true, for_device: true, ..Plan::default() };
        assert_eq!(method(&copied), "Copied as it is · this device decodes it");
        let made = Plan { reason: "re-encoding 10-bit H.264".into(), ..Plan::default() };
        assert_eq!(method(&made), "Converting · 10-bit H.264");
        let capped = Plan { tone_map: true, max_rate: 4_000_000, height: 720, ..Plan::default() };
        assert_eq!(changes(&capped), "HDR tone-mapped · capped at 720p, 4.0 Mb/s");
        let health = Health { percent: 41.6, mbps: 8., peers: 1, ..Health::default() };
        assert_eq!(download(&health, SpeedUnit::Bits), "42% on disk · 8.0 Mbps from 1 peer");
        assert_eq!(
            (converter(&health).as_str(), converter(&Health { speed: 4.26, ..health }).as_str()),
            ("", "4.3× real time")
        );
    }
}
