use std::borrow::Cow;
use std::path::Path;
use std::sync::LazyLock;

use encoding_rs::{EUC_JP, SHIFT_JIS, UTF_16BE, UTF_16LE, WINDOWS_1252};
use regex::{Captures, Regex};

const LARGEST: u64 = 32 << 20;
const MOST_LINES: usize = 200_000;
const TYPES: [&str; 4] = ["ass", "ssa", "srt", "vtt"];

const HEAD: &str = "[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
WrapStyle: 0

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, \
Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
MarginV, Encoding
Style: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,3,1,2,80,80,54,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
";

fn rule(text: &str) -> Option<Regex> {
    Regex::new(text).ok()
}

static STAMP: LazyLock<Option<Regex>> = LazyLock::new(|| rule(r"(?:(\d{1,3}):)?(\d{1,2}):(\d{2})[.,](\d{1,3})"));
static BRACES: LazyLock<Option<Regex>> = LazyLock::new(|| rule(r"\{(\\[^}]*)\}|[{}]"));
static KEPT: LazyLock<Option<Regex>> = LazyLock::new(|| rule(r"\\an[1-9]|\\[ibu][01]"));
static TAGS: LazyLock<Option<Regex>> = LazyLock::new(|| rule(r"<[^<>]*>"));
static ENTITY: LazyLock<Option<Regex>> =
    LazyLock::new(|| rule(r"(?i)&(amp|lt|gt|quot|apos|nbsp|#\d{1,7}|#x[0-9a-f]{1,6});"));

pub fn read(path: &Path) -> Result<(String, String), String> {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let ending = path.extension().map(|ending| ending.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !TYPES.contains(&ending.as_str()) {
        return Err(nothing_in(&name));
    }
    let unread = |error: std::io::Error| format!("Couldn't read {name}: {error}");
    if std::fs::metadata(path).map_err(unread)?.len() > LARGEST {
        return Err(format!("{name} is too large; a subtitle file can have up to 32 MB"));
    }
    let bytes = std::fs::read(path).map_err(unread)?;
    let ass = script(&decoded(&bytes)).ok_or_else(|| nothing_in(&name))?;
    Ok((name, ass))
}

fn nothing_in(name: &str) -> String {
    format!("No subtitle lines in {name}; Yoru reads .ass, .ssa, .srt and .vtt")
}

fn decoded(bytes: &[u8]) -> Cow<'_, str> {
    match bytes {
        [0xff, 0xfe, rest @ ..] => return UTF_16LE.decode_without_bom_handling(rest).0,
        [0xfe, 0xff, rest @ ..] => return UTF_16BE.decode_without_bom_handling(rest).0,
        _ => {}
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.trim_start_matches('\u{feff}').into();
    }
    let kana = |text: &Cow<str>| text.contains(|letter| ('ぁ'..='ヺ').contains(&letter));
    let japanese = [SHIFT_JIS, EUC_JP]
        .into_iter()
        .filter_map(|encoding| encoding.decode_without_bom_handling_and_without_replacement(bytes))
        .find(kana);
    japanese.unwrap_or_else(|| WINDOWS_1252.decode_without_bom_handling(bytes).0)
}

fn script(text: &str) -> Option<String> {
    let start = text.trim_start();
    if start.get(..13).is_some_and(|head| head.eq_ignore_ascii_case("[Script Info]")) {
        return Some(text.to_string());
    }
    let text = text.replace('\r', "");
    let mut ass = HEAD.to_string();
    let mut found = 0;
    let lines: Vec<&str> = text.split('\n').collect();
    let times: Vec<usize> = (0..lines.len()).filter(|at| lines[*at].contains("-->")).take(MOST_LINES).collect();
    for (turn, at) in times.iter().enumerate() {
        let last = times.get(turn + 1).copied().unwrap_or(lines.len());
        let number = |line: &str| !line.trim().is_empty() && line.trim().bytes().all(|byte| byte.is_ascii_digit());
        let numbered = last < lines.len() && last > at + 1 && number(lines[last - 1]);
        let body = &lines[at + 1..if numbered { last - 1 } else { last }];
        let body: Vec<&str> = body.iter().copied().take_while(|line| !line.trim().is_empty()).collect();
        let (from, to) = lines[*at].split_once("-->")?;
        let (Some(from), Some(to)) = (seconds(from), seconds(to)) else { continue };
        if !body.is_empty() {
            found += 1;
            ass += &format!("Dialogue: 0,{},{},Default,,0,0,0,,{}\n", stamp(from), stamp(to), styled(&body));
        }
    }
    (found > 0).then_some(ass)
}

fn seconds(text: &str) -> Option<f64> {
    let found = STAMP.as_ref()?.captures(text)?;
    let part = |at: usize| found.get(at).map_or("0", |part| part.as_str());
    let whole = |at: usize| part(at).parse::<f64>().unwrap_or_default();
    let rest = format!("0.{}", part(4)).parse::<f64>().unwrap_or_default();
    Some(whole(1) * 3600. + whole(2) * 60. + whole(3) + rest)
}

fn stamp(seconds: f64) -> String {
    let all = (seconds * 100.).round() as u64;
    format!("{}:{:02}:{:02}.{:02}", all / 360_000, all / 6000 % 60, all / 100 % 60, all % 100)
}

fn swap(rule: &Option<Regex>, text: &str, with: impl Fn(&Captures) -> String) -> String {
    match rule {
        Some(rule) => rule.replace_all(text, |found: &Captures| with(found)).into_owned(),
        None => text.to_string(),
    }
}

fn styled(lines: &[&str]) -> String {
    let text = swap(&BRACES, &lines.join("\\N"), |found| {
        let tags = found.get(1).map_or("", |tags| tags.as_str());
        let kept: String =
            KEPT.as_ref().into_iter().flat_map(|rule| rule.find_iter(tags)).map(|tag| tag.as_str()).collect();
        if kept.is_empty() { kept } else { format!("{{{kept}}}") }
    });
    let mut text = text;
    for (tag, code) in [("<i>", "{\\i1}"), ("</i>", "{\\i0}"), ("<b>", "{\\b1}"), ("</b>", "{\\b0}")] {
        text = text.replace(tag, code);
    }
    let text = swap(&TAGS, &text, |_| String::new());
    swap(&ENTITY, &text, |found| {
        let name = found[1].to_lowercase();
        let letter = |code: Result<u32, _>| code.ok().and_then(char::from_u32).map(String::from).unwrap_or_default();
        match name.as_str() {
            "amp" => "&".into(),
            "lt" => "<".into(),
            "gt" => ">".into(),
            "quot" => "\"".into(),
            "apos" => "'".into(),
            "nbsp" => " ".into(),
            code => match code.strip_prefix("#x") {
                Some(code) => letter(u32::from_str_radix(code, 16)),
                None => letter(code.trim_start_matches('#').parse()),
            },
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialogue(text: &str) -> Vec<String> {
        let ass = script(text).unwrap_or_default();
        ass.lines().filter_map(|line| line.strip_prefix("Dialogue: ")).map(String::from).collect()
    }

    #[test]
    fn srt_lines_become_styled_lines() {
        let text = "1\r\n00:00:01,500 --> 00:00:03,000\r\n<i>Where</i> to\r\nnext?\r\n\r\n\
                    2\r\n01:02:03,4 --> 01:02:05,040\r\nTom &amp; Mia {x}\r\n";
        assert_eq!(
            dialogue(text),
            [
                "0,0:00:01.50,0:00:03.00,Default,,0,0,0,,{\\i1}Where{\\i0} to\\Nnext?",
                "0,1:02:03.40,1:02:05.04,Default,,0,0,0,,Tom & Mia x",
            ]
        );
    }

    #[test]
    fn vtt_works_without_hours_and_without_empty_lines() {
        let text = "WEBVTT\n\n00:01.000 --> 00:02.000 align:start\n<v Fern>Frieren\n00:03.000 --> 00:04.000\nYes";
        assert_eq!(dialogue(text).len(), 2);
        assert!(dialogue(text)[1].ends_with(",,Yes"));
    }

    #[test]
    fn styled_files_stay_as_they_are() {
        let text = "\n[script info]\nTitle: x\n[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hi";
        assert_eq!(script(text).as_deref(), Some(text));
        assert_eq!(script("just a note"), None);
        assert_eq!(script(""), None);
    }

    #[test]
    fn old_japanese_files_are_read() {
        let words = "1\n00:00:01,000 --> 00:00:02,000\nどこへ行くの\n";
        let (bytes, ..) = SHIFT_JIS.encode(words);
        assert_eq!(decoded(&bytes), words);
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(words.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(decoded(&wide), words);
    }

    #[test]
    fn other_files_are_refused_in_words() {
        let error = read(Path::new("C:/no/film.mkv")).unwrap_err();
        assert_eq!(error, "No subtitle lines in film.mkv; Yoru reads .ass, .ssa, .srt and .vtt");
        assert!(read(Path::new("C:/no/film.srt")).unwrap_err().starts_with("Couldn't read film.srt"));
    }
}
