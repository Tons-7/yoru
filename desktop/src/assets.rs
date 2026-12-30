use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

const FONTS: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/inter-latin.ttf"),
    include_bytes!("../assets/fonts/inter-latin-ext.ttf"),
    include_bytes!("../assets/fonts/inter-cyrillic.ttf"),
    include_bytes!("../assets/fonts/outfit-latin.ttf"),
    include_bytes!("../assets/fonts/outfit-latin-ext.ttf"),
];

pub struct Assets;

fn found(path: &str) -> Option<&'static [u8]> {
    ICONS.iter().find(|(name, _)| *name == path).map(|(_, bytes)| *bytes)
}

pub fn has_icon(name: &str) -> bool {
    found(&format!("icons/{name}.svg")).is_some()
}

pub fn add_fonts(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(FONTS.map(Cow::Borrowed).to_vec())
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(found(path).map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS.iter().filter(|(name, _)| name.starts_with(path)).map(|(name, _)| SharedString::from(*name)).collect())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn read(folder: &Path, into: &mut String) {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                read(&path, into);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                into.push_str(&std::fs::read_to_string(path).unwrap());
            }
        }
    }

    fn family(font: &[u8]) -> String {
        let two = |at: usize| usize::from(u16::from_be_bytes([font[at], font[at + 1]]));
        let four = |at: usize| (two(at) << 16) | two(at + 2);
        let table = (0..two(4)).map(|nth| 12 + 16 * nth).find(|at| &font[*at..at + 4] == b"name").unwrap();
        let names = four(table + 8);
        let texts = names + two(names + 4);
        let row = (0..two(names + 2)).map(|nth| names + 6 + 12 * nth).find(|at| (two(*at), two(at + 6)) == (3, 1));
        let row = row.unwrap();
        let from = texts + two(row + 10);
        let letters: Vec<u16> = (from..from + two(row + 8)).step_by(2).map(|at| two(at) as u16).collect();
        String::from_utf16(&letters).unwrap()
    }

    #[test]
    fn every_font_file_has_its_own_name_so_letters_come_from_the_right_one() {
        use crate::look::{TEXT, TEXT_MORE, TITLE, TITLE_MORE};
        let mut found: Vec<String> = FONTS.iter().map(|font| family(font)).collect();
        let mut wanted: Vec<&str> = [TEXT, TITLE].into_iter().chain(TEXT_MORE).chain(TITLE_MORE).collect();
        found.sort();
        wanted.sort();
        wanted.dedup();
        assert_eq!(found, wanted);
    }

    #[test]
    fn every_icon_named_in_the_code_is_in_the_app() {
        let mut code = String::new();
        read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut code);
        let named = code.split("icon(\"").skip(1).filter_map(|rest| rest.split('"').next());
        let written = code.split("\"icons/").skip(1).filter_map(|rest| rest.split(".svg\"").next());
        for name in named.chain(written) {
            let whole = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            assert!(!whole || has_icon(name), "{name}");
        }
    }
}
