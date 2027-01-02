use std::path::PathBuf;

use gpui::{App, PathPromptOptions, Window};

use crate::pages::settings::{chosen, saved};
use crate::parts::menu::Item;
use crate::server::Fault;
use crate::server::fault::Trouble;
use crate::server::library::Imported;
use crate::server::live::Stale;
use crate::state::store::Change;
use crate::state::undo;

const LARGEST: u64 = 64 << 20;

pub fn imported_words(got: &Imported) -> String {
    let more = |number: i64, words: &str| if number > 0 { format!(", {number} {words}") } else { String::new() };
    format!(
        "Imported {} {}{}{}. Connected trackers get them on the next sync.",
        got.entries,
        if got.entries == 1 { "entry" } else { "entries" },
        more(got.favourites, "favourited"),
        more(got.skipped, "skipped"),
    )
}

fn downloads() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    home.map(|home| home.join("Downloads")).filter(|folder| folder.is_dir()).unwrap_or_default()
}

fn export(plain: bool, window: &mut Window, cx: &mut App) {
    let name = if plain { "yoru-library.txt" } else { "yoru-library.json" };
    let asked = cx.prompt_for_new_path(&downloads(), Some(name));
    window
        .spawn(cx, async move |cx| {
            let path = asked.await;
            let _ = cx.update(|_, cx| {
                let Some(path) = chosen(path, cx) else { return };
                let kept = path.clone();
                Change::new(move |yoru| yoru.export_library(&path, plain))
                    .failing("Couldn't save your list")
                    .then(move |_, cx| {
                        undo::say(saved(&kept), cx);
                    })
                    .send(cx);
            });
        })
        .detach();
}

fn read(path: &PathBuf) -> Result<Vec<u8>, Fault> {
    let small = std::fs::metadata(path).is_ok_and(|about| about.len() <= LARGEST);
    let bytes = if small { std::fs::read(path).ok() } else { None };
    bytes.ok_or_else(|| Fault::words(Trouble::OwnFile, "That file couldn't be read."))
}

fn import(path: PathBuf, cx: &mut App) {
    let notice = undo::say("Importing…", cx);
    Change::new(move |yoru| yoru.import_library(&read(&path)?))
        .makes_old(Stale::after_list_change())
        .failing("Couldn't import that")
        .then(move |got, cx| {
            undo::dismiss(notice, cx);
            undo::say(imported_words(got), cx);
        })
        .send(cx);
}

fn pick(window: &mut Window, cx: &mut App) {
    let options = PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Choose a list to import".into()),
    };
    let asked = cx.prompt_for_paths(options);
    window
        .spawn(cx, async move |cx| {
            let paths = asked.await;
            let _ = cx.update(|_, cx| {
                if let Some(path) = chosen(paths, cx).and_then(|paths| paths.into_iter().next()) {
                    import(path, cx);
                }
            });
        })
        .detach();
}

pub fn items() -> Vec<Item> {
    vec![
        Item::run("Import a list", pick).icon("import").note("A file exported here, or a MyAnimeList export"),
        Item::line(),
        Item::run("Export as JSON", |window, cx| export(false, window, cx)).icon("upload").note("To import again"),
        Item::run("Export as text", |window, cx| export(true, window, cx)).icon("file").note("To read"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_import_names_only_what_there_was() {
        let got = |entries, favourites, skipped| imported_words(&Imported { entries, favourites, skipped });
        assert_eq!(got(1, 0, 0), "Imported 1 entry. Connected trackers get them on the next sync.");
        assert_eq!(
            got(5, 2, 1),
            "Imported 5 entries, 2 favourited, 1 skipped. Connected trackers get them on the next sync."
        );
    }
}
