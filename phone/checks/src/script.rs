use super::piece::Piece;
use super::titles::Titles;

const FRAME: (u32, u32) = (1280, 720);

fn drawn(font: &str, words: &str, japanese: bool, attached: Option<&str>) -> Vec<Piece> {
    let header = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, \
         Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, \
         ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Main,{font},60,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,0,0,2,20,20,40,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );
    let mut titles = Titles::new().unwrap();
    titles.room(FRAME, FRAME);
    if let Some(name) = attached {
        titles.add_font(name, &std::fs::read(format!("C:/Windows/Fonts/{name}")).unwrap());
    }
    titles.set_japanese(japanese);
    titles.start(header.as_bytes(), true).unwrap();
    titles.line(0, 1000, format!("0,0,Main,,0,0,0,,{words}").as_bytes());
    titles.draw(500).unwrap_or_default()
}

fn ink(pieces: &[Piece]) -> usize {
    pieces.iter().flat_map(|piece| &piece.cover).filter(|cover| **cover > 0).count()
}

#[test]
fn a_missing_font_still_draws() {
    let plain = drawn("Arial", "Wavy quick fox", false, None);
    assert!(ink(&plain) > 2000);
    assert_eq!(drawn("A font nobody has", "Wavy quick fox", false, None), plain);
    assert_eq!(drawn("Verdana", "Wavy quick fox", false, None), plain);
}

#[test]
fn an_attached_font_wins() {
    let plain = drawn("Comic Sans MS", "Wavy quick fox", false, None);
    let own = drawn("Comic Sans MS", "Wavy quick fox", false, Some("comic.ttf"));
    assert!(ink(&own) > 2000);
    assert_ne!(plain, own);
}

#[test]
fn japanese_words_are_found_in_another_font() {
    let words = drawn("Arial", "直角の骨", false, None);
    let nothing = drawn("Arial", "\u{10fffd}\u{10fffd}\u{10fffd}\u{10fffd}", false, None);
    assert!(ink(&words) > 2000);
    assert_ne!(words, nothing);
    assert_eq!(drawn("Yu Gothic", "直角の骨", true, None), words);
}
