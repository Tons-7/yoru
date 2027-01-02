use std::collections::HashSet;

use crate::rules::activity::size;
use crate::rules::library::{count_of, grouped};
use crate::rules::storage::file_row;
use crate::server::library::{Local, LocalFile, LocalKind};

pub const ROW: f32 = 64.;
pub const TWO_LINES: f32 = 84.;
pub const LAST: f32 = 32.;
pub const MORE: f32 = 64.;

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    File(usize),
    More,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Matched,
    NoNumber,
    Unmatched,
    Waiting,
    Missing,
}

impl State {
    pub fn of(file: &LocalFile, titles_pending: bool) -> Self {
        match (file.missing, file.anime_id != 0, file.episode != 0) {
            (true, ..) => Self::Missing,
            (_, false, _) if titles_pending => Self::Waiting,
            (_, false, _) => Self::Unmatched,
            (_, true, false) => Self::NoNumber,
            _ => Self::Matched,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Matched => "Matched",
            Self::NoNumber => "No episode number",
            Self::Unmatched => "Needs a match",
            Self::Waiting => "Waiting to be matched",
            Self::Missing => "Missing",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Matched => "check",
            Self::NoNumber => "hash",
            Self::Unmatched => "circle-question-mark",
            Self::Waiting => "hourglass",
            Self::Missing => "triangle-alert",
        }
    }
}

pub fn episode_words(file: &LocalFile) -> String {
    if file.anime_id == 0 || file.episode == 0 { String::new() } else { format!("Episode {}", file.episode) }
}

pub fn quality(file: &LocalFile) -> String {
    let both = [file.resolution.as_str(), file.release_group.as_str()];
    both.into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn size_and_quality(file: &LocalFile) -> String {
    let quality = quality(file);
    if quality.is_empty() { size(file.size) } else { format!("{} · {quality}", size(file.size)) }
}

fn folder_of(path: &str) -> &str {
    path.rfind(['\\', '/']).map_or("", |at| &path[..at])
}

fn folder_inside(path: &str, roots: &[String]) -> String {
    let folder = folder_of(path);
    let inside = |root: &String| {
        let root = root.trim_end_matches(['\\', '/']);
        let rest = folder.strip_prefix(root).filter(|rest| rest.is_empty() || rest.starts_with(['\\', '/']))?;
        let name = root.rsplit(['\\', '/']).next().unwrap_or_default();
        Some(format!("{name}{rest}"))
    };
    roots.iter().filter_map(inside).min_by_key(String::len).unwrap_or_else(|| folder.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Under<'a> {
    Folder(&'a [String]),
    Quality,
    Everything,
}

pub fn under_name(file: &LocalFile, under: Under) -> String {
    let note = file_row(file).note.trim_end_matches('.');
    let parts = match under {
        Under::Folder(roots) => [note.to_string(), folder_inside(&file.path, roots)],
        Under::Quality => [note.to_string(), size_and_quality(file)],
        Under::Everything if note.is_empty() => [file_row(file).line, String::new()],
        Under::Everything => [format!("{} · {}", file.show_title, episode_words(file)), note.to_string()],
    };
    parts.into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub fn heading(local: Option<&Local>) -> String {
    let Some(local) = local.filter(|local| local.stats.files + local.stats.missing > 0) else {
        return String::new();
    };
    let stats = &local.stats;
    let files = stats.files;
    let mut words = format!("{} {}", grouped(files), if files == 1 { "file" } else { "files" });
    if local.titles_pending {
        return format!("{words} · matched once the title list is here");
    }
    if files > 0 {
        words = format!("{words} · {} matched", grouped(stats.matched));
    }
    if stats.bytes > 0 { format!("{words} · {}", size(stats.bytes)) } else { words }
}

pub fn without_doubles(pages: &[&[LocalFile]]) -> Vec<LocalFile> {
    let mut seen = HashSet::new();
    pages.iter().flat_map(|page| page.iter()).filter(|file| seen.insert(file.id)).cloned().collect()
}

pub fn forget_words(missing: i64) -> String {
    format!("Forget {} missing", grouped(missing))
}

pub fn picked_words(count: usize, hidden: usize) -> String {
    let missing = if hidden > 0 { format!(" · {} not shown", grouped(hidden as i64)) } else { String::new() };
    format!("{} selected{missing}", grouped(count as i64))
}

pub fn no_numbers(files: &[LocalFile]) -> Option<String> {
    let without = files.iter().filter(|file| file.episode == 0).count() as i64;
    (without > 0).then(|| {
        let verb = if without == 1 { "has" } else { "have" };
        format!("{} {verb} no episode number. Set it afterwards.", count_of(without, "file"))
    })
}

pub fn kind_of(kind: LocalKind, missing: i64) -> Vec<(LocalKind, &'static str)> {
    let mut parts = vec![(LocalKind::All, "All"), (LocalKind::Unmatched, "Need a match")];
    if missing > 0 || kind == LocalKind::Missing {
        parts.push((LocalKind::Missing, "Missing"));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::library::LocalCount;

    fn file(id: i64, anime: i64, episode: i64, missing: bool) -> LocalFile {
        LocalFile { id, anime_id: anime, episode, missing, ..LocalFile::default() }
    }

    #[test]
    fn a_file_says_its_state() {
        assert_eq!(State::of(&file(1, 5, 2, false), true), State::Matched);
        assert_eq!(State::of(&file(1, 5, 0, false), false), State::NoNumber);
        assert_eq!(State::of(&file(1, 0, 2, false), false), State::Unmatched);
        assert_eq!(State::of(&file(1, 0, 2, false), true), State::Waiting);
        assert_eq!(State::of(&file(1, 5, 2, true), false), State::Missing);
    }

    #[test]
    fn the_heading_counts_what_is_there() {
        let local = |files, matched, missing, bytes| Local {
            stats: LocalCount { files, matched, missing, bytes, ..LocalCount::default() },
            ..Local::default()
        };
        assert_eq!(heading(None), "");
        assert_eq!(heading(Some(&local(0, 0, 0, 0))), "");
        assert_eq!(heading(Some(&local(1204, 1190, 0, 0))), "1,204 files · 1,190 matched");
        assert_eq!(heading(Some(&local(1, 1, 3, 1024))), "1 file · 1 matched · 1.0 KB");
        assert_eq!(heading(Some(&local(0, 0, 3, 0))), "0 files");
        let early = Local { titles_pending: true, ..local(4, 0, 0, 1024) };
        assert_eq!(heading(Some(&early)), "4 files · matched once the title list is here");
    }

    #[test]
    fn a_file_that_came_twice_is_shown_once() {
        let page = |ids: [i64; 2]| ids.map(|id| file(id, 0, 0, false));
        let (one, two) = (page([1, 2]), page([2, 3]));
        let ids: Vec<i64> = without_doubles(&[&one, &two]).iter().map(|file| file.id).collect();
        assert_eq!(ids, [1, 2, 3]);
    }

    #[test]
    fn many_without_a_number_are_told() {
        assert_eq!(no_numbers(&[file(1, 0, 2, false)]), None);
        assert_eq!(no_numbers(&[file(1, 0, 0, false)]).unwrap(), "1 file has no episode number. Set it afterwards.");
        let two = [file(1, 0, 0, false), file(2, 0, 0, false)];
        assert_eq!(no_numbers(&two).unwrap(), "2 files have no episode number. Set it afterwards.");
    }

    #[test]
    fn missing_is_offered_only_when_there_is_some() {
        assert_eq!(kind_of(LocalKind::All, 0).len(), 2);
        assert_eq!(kind_of(LocalKind::All, 3).len(), 3);
        assert_eq!(kind_of(LocalKind::Missing, 0).len(), 3);
    }

    #[test]
    fn the_folder_and_quality_of_a_file() {
        assert_eq!(folder_of("D:\\Anime\\Show\\ep 1.mkv"), "D:\\Anime\\Show");
        assert_eq!(folder_of("ep 1.mkv"), "");
        let told = LocalFile { resolution: "1080p".into(), release_group: "Group".into(), ..LocalFile::default() };
        assert_eq!(quality(&told), "1080p · Group");
        assert_eq!(quality(&LocalFile::default()), "");
    }

    #[test]
    fn a_folder_is_named_from_the_added_one_on() {
        let roots = ["D:\\Video\\Anime\\".to_string(), "E:\\".to_string(), "/srv/anime".to_string()];
        let of = |path: &str| folder_inside(path, &roots);
        assert_eq!(of("D:\\Video\\Anime\\Show\\ep 1.mkv"), "Anime\\Show");
        assert_eq!(of("D:\\Video\\Anime\\ep 1.mkv"), "Anime");
        assert_eq!(of("D:\\Video\\Anime 2\\ep 1.mkv"), "D:\\Video\\Anime 2");
        assert_eq!(of("E:\\Show\\ep 1.mkv"), "E:\\Show");
        assert_eq!(of("/srv/anime/Show/ep 1.mkv"), "anime/Show");
    }

    #[test]
    fn another_copy_is_told_without_losing_the_show() {
        let told = LocalFile {
            path: "D:\\Anime\\ep 2.mkv".into(),
            show_title: "Titan".into(),
            size: 1024,
            ..file(1, 5, 2, false)
        };
        let twice = LocalFile { outranked: true, ..told.clone() };
        let note = "Play opens your other copy of this episode";
        assert_eq!(under_name(&told, Under::Everything), "Titan · Episode 2 · 1.0 KB");
        assert_eq!(under_name(&twice, Under::Everything), format!("Titan · Episode 2 · {note}"));
        assert_eq!(under_name(&twice, Under::Quality), format!("{note} · 1.0 KB"));
        assert_eq!(under_name(&twice, Under::Folder(&[])), format!("{note} · D:\\Anime"));
        assert_eq!(under_name(&told, Under::Folder(&[])), "D:\\Anime");
    }
}
