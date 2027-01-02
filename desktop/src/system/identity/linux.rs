use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::super::link::SCHEME;
use super::{APP, NAME, PICTURE, SIDE, largest};

const NOTIFIES: &str = "StartupNotify=true";

pub fn settle(app: &Path, icon: Option<&Path>) -> io::Result<()> {
    let home = dirs::data_dir().ok_or(io::ErrorKind::NotFound)?;
    if settle_under(&home, app, icon)? {
        let menu = home.join("applications");
        ask(Command::new("update-desktop-database").arg(&menu));
        ask(Command::new("xdg-mime").args(["default", &file_name(), &format!("x-scheme-handler/{SCHEME}")]));
    }
    Ok(())
}

fn file_name() -> String {
    format!("{APP}.desktop")
}

fn ask(command: &mut Command) {
    let told = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    if let Err(error) = told {
        eprintln!("{}: {error}", command.get_program().display());
    }
}

fn settle_under(home: &Path, app: &Path, icon: Option<&Path>) -> io::Result<bool> {
    let app = app.to_str().filter(|app| !app.contains(['\n', '\r'])).ok_or(io::ErrorKind::InvalidInput)?;
    let runs = format!("Exec={} %u", quoted(app));
    let menu = home.join("applications").join(file_name());
    let has = |entry: &str, own: &str| entry.lines().any(|line| line == own);
    if std::fs::read_to_string(&menu).is_ok_and(|entry| has(&entry, &runs) && has(&entry, NOTIFIES)) {
        return Ok(false);
    }
    if icon.is_none() {
        write(&own_icon(home), &largest(PICTURE).ok_or(io::ErrorKind::InvalidData)?)?;
    }
    let icon = icon.map_or(Some(APP), Path::to_str).ok_or(io::ErrorKind::InvalidInput)?;
    write(&menu, entry(&runs, icon).as_bytes())?;
    Ok(true)
}

fn own_icon(home: &Path) -> PathBuf {
    home.join("icons").join("hicolor").join(format!("{SIDE}x{SIDE}")).join("apps").join(format!("{APP}.png"))
}

fn entry(runs: &str, icon: &str) -> String {
    [
        "[Desktop Entry]",
        "Type=Application",
        &format!("Name={NAME}"),
        "Comment=Watch anime",
        runs,
        &format!("Icon={}", plain(icon)),
        "Terminal=false",
        "Categories=AudioVideo;Video;Player;",
        &format!("MimeType=x-scheme-handler/{SCHEME};"),
        NOTIFIES,
        &format!("StartupWMClass={APP}"),
        "",
    ]
    .join("\n")
}

fn plain(text: &str) -> String {
    text.replace('\\', r"\\")
}

fn quoted(path: &str) -> String {
    if path.chars().all(|letter| letter.is_alphanumeric() || "/._-+".contains(letter)) {
        return path.into();
    }
    let mut quoted = String::from("\"");
    for letter in path.chars() {
        match letter {
            '"' | '`' | '$' | '\\' => quoted.extend(['\\', letter]),
            '%' => quoted.push_str("%%"),
            letter => quoted.push(letter),
        }
    }
    quoted.push('"');
    plain(&quoted)
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let half = path.with_extension("new");
    std::fs::write(&half, bytes)?;
    std::fs::rename(&half, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_is_written_down_once_and_follows_a_move() {
        let home = std::env::temp_dir().join(format!("yoru-identity-{}", std::process::id()));
        let menu = home.join("applications").join("app.yoru.Yoru.desktop");
        for (app, line) in [
            ("/opt/yoru/yoru-desktop", "Exec=/opt/yoru/yoru-desktop %u"),
            ("/home/a/é 100% $x/yoru-desktop", r#"Exec="/home/a/é 100%% \\$x/yoru-desktop" %u"#),
        ] {
            assert!(settle_under(&home, Path::new(app), None).unwrap());
            assert!(!settle_under(&home, Path::new(app), None).unwrap());
            let entry = std::fs::read_to_string(&menu).unwrap();
            assert!(entry.lines().any(|told| told == line), "{entry}");
            assert!(entry.contains("\nMimeType=x-scheme-handler/yoru;\n"));
        }
        assert!(settle_under(&home, Path::new("/a\nExec=b"), None).is_err());
        assert!(std::fs::read(own_icon(&home)).unwrap().starts_with(b"\x89PNG"));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
