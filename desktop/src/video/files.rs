use std::borrow::Cow;

use anyhow::{Result, ensure};
use encoding_rs::{EUC_JP, Encoding, SHIFT_JIS, UTF_16BE, UTF_16LE, WINDOWS_1252};

const LARGEST_FILE: usize = 32 << 20;
const MOST_LINES: usize = 400_000;
const MOST_FIELDS: usize = 100;
const LONGEST: i64 = 1 << 40;
const ARROW: &str = "-->";
const BLANK: [char; 2] = [' ', '\t'];

const PLAIN_HEADER: &str = "[Script Info]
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

const FIELDS: &str = "Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";
const OLD_FIELDS: &str = "Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";
const KEPT_FIELDS: [(&str, &str); 7] = [
    ("Layer", "0"),
    ("Style", "Default"),
    ("Name", ""),
    ("MarginL", "0"),
    ("MarginR", "0"),
    ("MarginV", "0"),
    ("Effect", ""),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub header: Vec<u8>,
    pub lines: Vec<(i64, i64, Vec<u8>)>,
    pub own_order: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Info,
    Events,
    Other,
}

struct Order {
    start: usize,
    end: usize,
    kept: [Option<usize>; 7],
    before: usize,
    after: usize,
}

pub fn read(name: &str, bytes: &[u8]) -> Result<Script> {
    ensure!(bytes.len() <= LARGEST_FILE, "{name} is too large; a subtitle file can have up to 32 MB");
    let text = decoded(bytes);
    let text = if text.contains('\0') { Cow::Owned(text.replace('\0', "")) } else { text };
    let titled = begins(text.trim_start_matches(is_space), "[Script Info]");
    let mut script = if titled { styled(&text) } else { plain(&text) };
    if script.lines.is_empty() && !titled {
        script = styled(&text);
    }
    ensure!(!script.lines.is_empty(), "No subtitle lines in {name}; Yoru reads .ass, .ssa, .srt and .vtt");
    Ok(script)
}

pub fn says_japanese(language: &str) -> bool {
    let tag =
        language.split(|letter: char| !letter.is_ascii_alphanumeric() && letter != '_').next().unwrap_or_default();
    ["ja", "jp", "jpn"].iter().any(|code| tag.eq_ignore_ascii_case(code))
}

pub fn is_japanese(script: &Script, language: &str) -> bool {
    if says_japanese(language) {
        return true;
    }
    let kana = |line: &[u8]| line.windows(3).any(|bytes| matches!(bytes, [0xe3, 0x81..=0x83, _]));
    script.lines.iter().filter(|line| kana(&line.2)).count() * 2 > script.lines.len()
}

fn decoded(bytes: &[u8]) -> Cow<'_, str> {
    match bytes {
        [0xff, 0xfe, rest @ ..] => return UTF_16LE.decode_without_bom_handling(rest).0,
        [0xfe, 0xff, rest @ ..] => return UTF_16BE.decode_without_bom_handling(rest).0,
        [0xef, 0xbb, 0xbf, rest @ ..] => return String::from_utf8_lossy(rest),
        _ => {}
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.into();
    }
    if let Some(text) = japanese(EUC_JP, bytes) {
        return text;
    }
    if mostly_utf8(bytes) {
        return String::from_utf8_lossy(bytes);
    }
    japanese(SHIFT_JIS, bytes).unwrap_or_else(|| WINDOWS_1252.decode_without_bom_handling(bytes).0)
}

fn japanese<'a>(encoding: &'static Encoding, bytes: &'a [u8]) -> Option<Cow<'a, str>> {
    let text = encoding.decode_without_bom_handling_and_without_replacement(bytes)?;
    text.contains(|letter| ('ぁ'..='ヺ').contains(&letter)).then_some(text)
}

fn mostly_utf8(bytes: &[u8]) -> bool {
    let (mut whole, mut broken) = (0, 0);
    for chunk in bytes.utf8_chunks() {
        whole += chunk.valid().chars().filter(|letter| !letter.is_ascii()).count();
        broken += chunk.invalid().len();
    }
    whole > broken
}

fn is_space(letter: char) -> bool {
    letter == '\u{feff}' || letter.is_whitespace() && letter != '\u{85}'
}

fn begins(text: &str, word: &str) -> bool {
    text.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word))
}

fn number(text: &str) -> Option<(i64, &str)> {
    let text = text.trim_start_matches(|letter: char| letter.is_ascii_whitespace());
    let size = text.bytes().skip_while(|byte| matches!(byte, b'-' | b'+')).take_while(u8::is_ascii_digit).count();
    let signed = text.starts_with(['-', '+']) as usize + size;
    Some((text.get(..signed)?.parse::<i32>().ok()?.into(), &text[signed..]))
}

fn clock(text: &str) -> Option<i64> {
    let (hours, rest) = number(text)?;
    let (minutes, rest) = number(rest.strip_prefix(':')?)?;
    let (seconds, rest) = number(rest.strip_prefix(':')?)?;
    let (hundredths, _) = number(rest.strip_prefix(['.', ':', ';'])?)?;
    Some(((hours * 60 + minutes) * 60 + seconds) * 1000 + hundredths * 10)
}

fn order(format: &str) -> Option<Order> {
    let names: Vec<&str> = format.split(',').take(MOST_FIELDS).map(|name| name.trim_matches(BLANK)).collect();
    let place = |wanted: &str| names.iter().rposition(|name| name.eq_ignore_ascii_case(wanted));
    let before = names.iter().position(|name| name.eq_ignore_ascii_case("Text"))?;
    Some(Order {
        start: place("Start")?,
        end: place("End")?,
        kept: KEPT_FIELDS.map(|(name, _)| place(name).or_else(|| place("Actor").filter(|_| name == "Name"))),
        before,
        after: names.len() - before - 1,
    })
}

fn spoken(order: &Order, line: &str, turn: usize) -> Option<(i64, i64, Vec<u8>)> {
    let mut fields = Vec::with_capacity(order.before + order.after + 1);
    let mut text = line.trim_start_matches(BLANK);
    for _ in 0..order.before {
        let (field, rest) = text.split_once(',')?;
        fields.push(field.trim_start_matches(BLANK));
        text = rest;
    }
    let mut last = Vec::with_capacity(order.after);
    for _ in 0..order.after {
        let (rest, field) = text.rsplit_once(',')?;
        last.push(field.trim_start_matches(BLANK));
        text = rest;
    }
    fields.push(text);
    fields.extend(last.into_iter().rev());
    let (start, end) = (clock(fields[order.start])?, clock(fields[order.end])?);
    if end <= start {
        return None;
    }
    let mut chunk = turn.to_string();
    for (place, (_, otherwise)) in order.kept.iter().zip(KEPT_FIELDS) {
        chunk.push(',');
        chunk.push_str(place.map_or(otherwise, |place| fields[place]));
    }
    chunk.push(',');
    chunk.push_str(text);
    Some((start, end - start, chunk.into_bytes()))
}

fn styled(text: &str) -> Script {
    let (mut header, mut lines) = (String::new(), Vec::new());
    let (mut part, mut plus) = (Part::Other, None);
    let mut format = None;
    for line in text.split(['\r', '\n']) {
        let line = line.trim_start_matches(['\u{feff}', ' ', '\t']);
        let section = [
            ("[Script Info]", Part::Info, plus),
            ("[V4 Styles]", Part::Other, Some(false)),
            ("[V4+ Styles]", Part::Other, Some(true)),
            ("[Events]", Part::Events, plus),
            ("[Fonts]", Part::Other, plus),
        ];
        if let Some(found) = section.into_iter().find(|(name, ..)| begins(line, name)) {
            (part, plus) = (found.1, found.2);
        } else if part == Part::Events {
            if let Some(names) = line.strip_prefix("Format:") {
                format = Some(order(names));
            } else {
                let usual = || order(if plus == Some(false) { OLD_FIELDS } else { FIELDS });
                let said = line.strip_prefix("Dialogue:").filter(|_| lines.len() < MOST_LINES);
                let made = said.and_then(|said| spoken(format.get_or_insert_with(usual).as_ref()?, said, lines.len()));
                lines.extend(made);
                continue;
            }
        } else if let Some(kind) = line.strip_prefix("ScriptType:").filter(|_| part == Part::Info) {
            let kind = kind.trim_end_matches(BLANK);
            let number = kind.strip_suffix('+');
            if number.unwrap_or(kind).ends_with("4.00") {
                plus = Some(number.is_some());
            }
        }
        if !line.is_empty() {
            header.push_str(line);
            header.push('\n');
        }
    }
    let fields = if plus == Some(true) { FIELDS } else { OLD_FIELDS };
    header.push_str(&format!("[Events]\nFormat: {fields}\n"));
    Script { header: header.into_bytes(), lines, own_order: true }
}

fn digits(text: &[u8]) -> usize {
    text.iter().take_while(|byte| byte.is_ascii_digit()).count()
}

fn whole(text: &[u8]) -> Option<i64> {
    std::str::from_utf8(text).ok()?.parse().ok()
}

fn minutes(text: &[u8]) -> Option<i64> {
    let size = digits(text);
    let rest = &text[size..];
    if !(1..=2).contains(&size) || rest.len() < 5 || digits(&rest[1..]) != 2 {
        return None;
    }
    let part = &rest[4..];
    let size_of_part = digits(part).min(3);
    if rest[0] != b':' || !matches!(rest[3], b'.' | b',') || size_of_part == 0 {
        return None;
    }
    let thousandths = whole(&part[..size_of_part])? * [100, 10, 1][size_of_part - 1];
    Some((whole(&text[..size])? * 60 + whole(&rest[1..3])?) * 1000 + thousandths)
}

fn stamp(text: &str) -> Option<i64> {
    let text = text.as_bytes();
    let mut at = 0;
    while at < text.len() {
        let end = at + digits(&text[at..]);
        if end == at {
            at += 1;
            continue;
        }
        if text.get(end) == Some(&b':')
            && let Some(rest) = minutes(&text[end + 1..])
        {
            let hours = whole(&text[at..end])?.checked_mul(3_600_000)?;
            return hours.checked_add(rest).filter(|time| *time <= LONGEST);
        }
        if let Some(time) = minutes(&text[at.max(end.saturating_sub(2))..]) {
            return Some(time);
        }
        at = end;
    }
    None
}

fn plain(text: &str) -> Script {
    let text = text.replace('\r', if text.contains('\n') { "" } else { "\n" });
    let (mut lines, mut block) = (Vec::new(), Vec::new());
    let (mut empty, mut blank) = (false, false);
    let mut rest = text.split('\n').peekable();
    while let Some(line) = rest.next() {
        if line.trim_matches(BLANK).is_empty() {
            blank = true;
            empty |= line.is_empty();
            continue;
        }
        let timed = line.contains(ARROW) || rest.peek().is_some_and(|next| next.contains(ARROW));
        if empty || blank && timed {
            lines.extend(cue(&block, lines.len()));
            block.clear();
        }
        (empty, blank) = (false, false);
        block.push(line);
        if lines.len() == MOST_LINES {
            break;
        }
    }
    if lines.len() < MOST_LINES {
        lines.extend(cue(&block, lines.len()));
    }
    Script { header: PLAIN_HEADER.into(), lines, own_order: false }
}

fn cue(block: &[&str], turn: usize) -> Option<(i64, i64, Vec<u8>)> {
    let at = block.iter().position(|line| line.contains(ARROW))?;
    let mut sides = block[at].split(ARROW);
    let (start, end) = (stamp(sides.next()?)?, stamp(sides.next()?)?);
    let said: Vec<&str> = block[at + 1..].iter().copied().filter(|line| !line.chars().all(is_space)).collect();
    if said.is_empty() || end <= start {
        return None;
    }
    let text = marked(&said.join("\\N"));
    Some((start, end - start, format!("{turn},0,Default,,0,0,0,,{text}").into_bytes()))
}

fn marked(text: &str) -> String {
    let text = braces(text)
        .replace("<i>", "{\\i1}")
        .replace("</i>", "{\\i0}")
        .replace("<b>", "{\\b1}")
        .replace("</b>", "{\\b0}");
    named(&untagged(&text))
}

fn kept_tag(tag: &str) -> Option<&str> {
    let (size, last) = if tag.starts_with("an") { (3, '1'..='9') } else { (2, '0'..='1') };
    let known = size == 3 || tag.starts_with(['i', 'b', 'u']);
    let mut after = tag.chars().skip(size - 1);
    let fits = known && after.next().is_some_and(|value| last.contains(&value));
    (fits && !after.next().is_some_and(|next| next.is_ascii_digit())).then(|| &tag[..size])
}

fn braces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let after_last = text.rfind('}').map_or(usize::MAX, |at| text.len() - at);
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let tags = rest.strip_prefix("{\\").filter(|_| rest.len() >= after_last);
        let Some((tags, after)) = tags.and_then(|tags| tags.split_once('}')) else {
            rest = &rest[1..];
            continue;
        };
        rest = after;
        let kept: Vec<&str> = tags.split('\\').filter_map(kept_tag).collect();
        if !kept.is_empty() {
            out.push_str("{\\");
            out.push_str(&kept.join("\\"));
            out.push('}');
        }
    }
    out.push_str(rest);
    out
}

fn untagged(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let Some(end) = rest[at..].find('>') else { break };
        out.push_str(&rest[..at]);
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out
}

fn letter(name: &str) -> Option<u32> {
    let name = name.to_ascii_lowercase();
    let known = [("amp", '&'), ("lt", '<'), ("gt", '>'), ("quot", '"'), ("apos", '\''), ("nbsp", '\u{a0}')];
    if let Some((_, letter)) = known.iter().find(|(known, _)| *known == name) {
        return Some(*letter as u32);
    }
    let value = name.strip_prefix('#')?;
    let (value, base) = value.strip_prefix('x').map_or((value, 10), |value| (value, 16));
    if value.is_empty() || !value.chars().all(|digit| digit.is_digit(base)) {
        return None;
    }
    let code = u32::from_str_radix(value, base).ok().filter(|code| *code <= char::MAX as u32);
    Some(match code.unwrap_or(char::REPLACEMENT_CHARACTER as u32) {
        0 | 10 | 13 => ' ' as u32,
        code => code,
    })
}

fn named(text: &str) -> String {
    if !text.contains('&') {
        return text.into();
    }
    let mut out: Vec<u16> = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.extend(rest[..at].encode_utf16());
        rest = &rest[at + 1..];
        let end = rest.find(|part: char| !part.is_ascii_alphanumeric() && part != '#').unwrap_or(rest.len());
        let Some(code) = letter(&rest[..end]).filter(|_| rest[end..].starts_with(';')) else {
            out.push('&' as u16);
            continue;
        };
        rest = &rest[end + 1..];
        match u16::try_from(code) {
            Ok(unit) => out.push(unit),
            Err(_) => out.extend(char::from_u32(code).unwrap_or_default().encode_utf16(&mut [0; 2]).iter()),
        }
    }
    out.extend(rest.encode_utf16());
    String::from_utf16_lossy(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "[Script Info]\nScriptType: v4.00+\n[V4+ Styles]\nStyle: Main,Arial,60\n[Events]\n";

    fn said(name: &str, text: &str) -> Vec<(i64, i64, String)> {
        let lines = read(name, text.as_bytes()).unwrap().lines;
        lines.into_iter().map(|(at, lasts, text)| (at, lasts, String::from_utf8(text).unwrap())).collect()
    }

    fn cued(text: &str) -> String {
        let line = said("a.srt", &format!("1\n00:00:01,000 --> 00:00:02,000\n{text}\n")).remove(0).2;
        line.strip_prefix("0,0,Default,,0,0,0,,").unwrap().into()
    }

    #[test]
    fn plain_files_become_scripts() {
        let srt = "\u{feff}1\r\n00:00:01,200 --> 00:00:03,5\r\n\
                   Hello\r\nthere\r\n\r\n2\r\n1:00:00.000 --> 1:00:01.050\r\nBye\r\n";
        let script = read("a.srt", srt.as_bytes()).unwrap();
        assert_eq!(script.header, PLAIN_HEADER.as_bytes());
        assert!(!script.own_order);
        let wanted = [
            (1200, 2300, "0,0,Default,,0,0,0,,Hello\\Nthere".to_string()),
            (3_600_000, 1050, "1,0,Default,,0,0,0,,Bye".to_string()),
        ];
        assert_eq!(said("a.srt", srt), wanted);
        let vtt = "WEBVTT\n\nNOTE x\n\nid\n00:01.200 --> 00:03.500 line:0\n\
                   <v Bob>Hello\nthere\n\n01:00:00.000 --> 01:00:01.050\nBye";
        assert_eq!(said("a.vtt", vtt), wanted);
        assert_eq!(said("a.srt", &vtt.replace('\n', "\r")), wanted);
    }

    #[test]
    fn a_blank_line_inside_words_does_not_cut_them() {
        let text = "1\n0:00:01,0 --> 0:00:02,0\nOne\n \nTwo\n \n2\n0:00:03,0 --> 0:00:04,0\nThree\n";
        let lines = said("a.srt", text);
        assert_eq!(lines[0].2, "0,0,Default,,0,0,0,,One\\NTwo");
        assert_eq!(lines[1].2, "1,0,Default,,0,0,0,,Three");
    }

    #[test]
    fn only_simple_tags_stay() {
        assert_eq!(cued("<i>a</i> <b>b</b> <u>c</u> <font color=\"#fff\">d</font>"), "{\\i1}a{\\i0} {\\b1}b{\\b0} c d");
        assert_eq!(cued("{\\an8\\pos(1,2)\\i1}up{\\b700}{y:i}"), "{\\an8\\i1}upy:i");
        assert_eq!(cued("{\\an88}{\\bord1}a } b { c"), "a  b  c");
        assert_eq!(
            cued("1 &lt; 2 &AMP; &#65;&#x1F600;&#xD83D;&#xDE00; &nope; &#99999999;"),
            "1 < 2 & A😀😀 &nope; \u{fffd}"
        );
        assert_eq!(cued("a&nbsp;b&#10;c&amp;lt; < d"), "a\u{a0}b c&lt; < d");
    }

    #[test]
    fn fields_come_in_any_order() {
        let text = format!(
            "{HEAD}Format: Start, End, actor, Style, Layer, Text\r\n\
             Dialogue: 0:00:01.50,0:00:02.00, Bob,Main,3, Hi, you\r\n\
             Format: Text, Start, End\r\nDialogue: Hi, you,0:00:03.00,0:00:04.00\r\n"
        );
        let lines = said("a.ass", &text);
        assert_eq!(lines[0], (1500, 500, "0,3,Main,Bob,0,0,0,, Hi, you".into()));
        assert_eq!(lines[1], (3000, 1000, "1,0,Default,,0,0,0,,Hi, you".into()));
    }

    #[test]
    fn broken_lines_are_left_out() {
        let good = "Dialogue: 0,0:00:01.00,0:00:02.00,Main,,0,0,0,,Good";
        let text = format!(
            "{HEAD}Dialogue: 0,0:00\nDialogue:\nDialogue: 0,x,0:00:02.00,Main,,0,0,0,,Bad\n{good}\nnoise\n\
             Comment: 0,0:00:01.00,0:00:02.00,Main,,0,0,0,,No\nDialogue: 0,0:00:03.00,0:00:02.00,Main,,0,0,0,,Back\n"
        );
        assert_eq!(said("a.ass", &text), [(1000, 1000, "0,0,Main,,0,0,0,,Good".into())]);
        let header = String::from_utf8(read("a.ass", text.as_bytes()).unwrap().header).unwrap();
        assert_eq!(header, format!("{HEAD}[Events]\nFormat: {FIELDS}\n"));
    }

    #[test]
    fn old_scripts_keep_their_kind() {
        let text = "[Script Info]\nScriptType: v4.00\n[V4 Styles]\nStyle: Main,Arial,60\n[Events]\n\
                    Dialogue: Marked=0,0:00:01.00,0:00:02.00,Main,,0,0,0,,Old\n[Fonts]\nfontname: a.ttf\n!!!!\n";
        let script = read("a.ssa", text.as_bytes()).unwrap();
        assert_eq!(script.lines, [(1000, 1000, b"0,0,Main,,0,0,0,,Old".to_vec())]);
        let header = String::from_utf8(script.header).unwrap();
        assert!(
            header.contains("[Fonts]\nfontname: a.ttf\n!!!!\n") && header.ends_with(&format!("Format: {OLD_FIELDS}\n"))
        );
    }

    #[test]
    fn the_content_counts_and_not_the_ending() {
        let script = format!("{HEAD}Dialogue: 0,0:00:01.00,0:00:02.00,Main,,0,0,0,,Hi\n");
        assert!(read("a.srt", script.as_bytes()).unwrap().own_order);
        assert!(read("a.srt", format!("; made by me\n{script}").as_bytes()).unwrap().own_order);
        assert!(!read("a.ass", b"0:01.0 --> 0:02.0\nHi").unwrap().own_order);
        assert!(read("a.srt", HEAD.as_bytes()).is_err());
        assert!(read("a.srt", b"").is_err());
        assert!(read("a.srt", &vec![b' '; LARGEST_FILE + 1]).unwrap_err().to_string().contains("too large"));
    }

    #[test]
    fn every_encoding_is_read() {
        let of = |words: &str| format!("0:01.0 --> 0:02.0\n{words}\n");
        let shown = |bytes: &[u8]| {
            let line = read("a.srt", bytes).unwrap().lines.remove(0).2;
            String::from_utf8(line).unwrap().strip_prefix("0,0,Default,,0,0,0,,").unwrap().to_string()
        };
        let japan = "今日はいい天気ですね";
        let western = "It’s the café’s “best”";
        assert_eq!(shown(&SHIFT_JIS.encode(&of(japan)).0), japan);
        assert_eq!(shown(&EUC_JP.encode(&of(japan)).0), japan);
        let short = "予告イルゼの手帳福山";
        assert_eq!(shown(&EUC_JP.encode(&of(short)).0), short);
        assert_eq!(shown(&WINDOWS_1252.encode(&of(western)).0), western);
        assert_eq!(shown(of(japan).as_bytes()), japan);
        let little: Vec<u8> = of(japan).encode_utf16().flat_map(u16::to_le_bytes).collect();
        let big: Vec<u8> = of(japan).encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert_eq!(shown(&[&[0xff, 0xfe][..], &little].concat()), japan);
        assert_eq!(shown(&[&[0xfe, 0xff][..], &big].concat()), japan);
        assert_eq!(shown(&[of(japan).as_bytes(), &[0xe3, 0x81]].concat()), format!("{japan}\\N\u{fffd}"));
    }

    #[test]
    fn japanese_is_known_by_its_tag_or_its_kana() {
        let script = |words: &[&str]| Script {
            header: Vec::new(),
            lines: words.iter().map(|words| (0, 1, words.as_bytes().to_vec())).collect(),
            own_order: true,
        };
        for tag in ["ja", "JPN", "jp", "ja-JP", "jpn (CC)"] {
            assert!(is_japanese(&script(&[]), tag), "{tag}");
        }
        for tag in ["", "jav", "ja_x", "en", "-ja"] {
            assert!(!is_japanese(&script(&["Hello"]), tag), "{tag}");
        }
        assert!(is_japanese(&script(&["あ", "ー", "a"]), "en"));
        assert!(!is_japanese(&script(&["あ", "a"]), ""));
        assert!(!is_japanese(&script(&["漢字", "〿"]), ""));
        assert!(!is_japanese(&script(&[]), ""));
    }

    #[test]
    fn anything_at_all_is_survived() {
        let mut seed = 7_u64;
        let mut next = |most: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % most
        };
        let parts: [&[u8]; 34] = [
            b"[Script Info]",
            b"[Events]",
            b"[V4 Styles]",
            b"[Fonts]",
            b"Format:",
            b"Dialogue:",
            b"Text",
            b"Start",
            b"End",
            b",",
            b", ",
            b"\n",
            b"\r\n",
            b"\n \n",
            b"-->",
            b"0:00:01.00",
            b"0:00:02,5",
            b"99999999999:59:59.9",
            b":",
            b"-",
            b"{\\",
            b"}",
            b"<",
            b">",
            b"<i>",
            b"&#",
            b"&#x110000;",
            b"&amp;",
            b";",
            b"\0",
            b"\xe3\x81\x82",
            b"\xff\xfe",
            b"\xef\xbb\xbf",
            b"\x82\xa0",
        ];
        for round in 0..20_000 {
            let mut bytes = Vec::new();
            for _ in 0..next(60) {
                match next(if round % 2 == 0 { 2 } else { 12 }) {
                    0 => bytes.push(next(256) as u8),
                    _ => bytes.extend_from_slice(parts[next(parts.len())]),
                }
            }
            if let Ok(script) = read("any", &bytes) {
                assert!(script.lines.iter().all(|line| line.1 > 0 && std::str::from_utf8(&line.2).is_ok()));
                is_japanese(&script, "en");
            }
        }
    }
}
