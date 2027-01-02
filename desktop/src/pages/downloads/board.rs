use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use gpui::{Axis, Pixels, Size, point, px, size};
use gpui_kit::base::VirtualListScrollHandle;

use super::face::Face;
use super::log::Finished;
use crate::parts::glide::Glide;
use crate::parts::moves::{Moves, Places};
use crate::rules::activity::{capital, episode_count};
use crate::rules::downloads::{
    Block, Entry, Folds, Group, GroupKind, Item, Row, Run, Sections, Show, line_id, offer_key,
};
use crate::server::downloads::{Better, Later, QueueState, Queued};
use crate::server::schedule::Held;

pub const ROW: f32 = 88.;
pub const SMALL_ROW: f32 = 68.;
pub const HEAD_ROW: f32 = 72.;
pub const MORE_ROW: f32 = 56.;
pub const DONE_ROW: f32 = 60.;
pub const TOOLS: f32 = 64.;
pub const GROUP: f32 = 50.;
pub const NOTE: f32 = 22.;
pub const GAP: f32 = 8.;
const NEAR: f32 = 260.;
const AROUND: usize = 5;
const BEFORE_GROUP: f32 = 16.;
const END: f32 = 32.;
const END_PICKING: f32 = 112.;

const ADVICE: [&str; 9] = [
    "try again",
    "pick it",
    "pick one",
    "pick another",
    "pick a release",
    "free some space",
    "check that",
    "other releases",
    "subs usually",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub kind: Option<GroupKind>,
    pub title: String,
    pub meta: String,
    pub note: String,
    pub pace: bool,
    pub retry: bool,
    pub change: bool,
    pub clear: bool,
}

impl Head {
    pub fn under(&self) -> impl Iterator<Item = &String> {
        [&self.meta, &self.note].into_iter().filter(|words| !words.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pack {
    pub hash: String,
    pub anime_id: i64,
    pub title: String,
    pub cover: Option<String>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Group(Head),
    Tools,
    Done(Finished),
    Entry(Entry),
    Pack(Pack),
    Run(Run, bool),
    More(Run, usize),
    Show(Show, bool),
    Hold(Held),
    Offer(Better),
    Later(Later),
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Alone,
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub key: String,
    pub body: Body,
    pub shape: Shape,
    pub all_kept: bool,
    pub told: bool,
    pub gone: String,
}

impl Line {
    fn new(key: impl Into<String>, body: Body) -> Self {
        Self { key: key.into(), body, shape: Shape::Alone, all_kept: false, told: false, gone: String::new() }
    }

    fn inside(key: impl Into<String>, body: Body, last: bool) -> Self {
        let shape = if last { Shape::Bottom } else { Shape::Middle };
        Self { shape, ..Self::new(key, body) }
    }

    fn top(key: impl Into<String>, body: Body, open: bool) -> Self {
        let shape = if open { Shape::Top } else { Shape::Alone };
        Self { shape, ..Self::new(key, body) }
    }

    #[cfg(test)]
    pub fn entry(key: &str, entry: Entry) -> Self {
        Self::new(key, Body::Entry(entry))
    }

    pub fn nested(&self) -> bool {
        matches!(self.shape, Shape::Middle | Shape::Bottom)
    }

    pub fn stops(&self) -> bool {
        !matches!(self.body, Body::Group(_) | Body::Tools | Body::End) && self.gone.is_empty()
    }

    pub fn item(&self) -> Option<&Item> {
        match &self.body {
            Body::Entry(entry) => Some(&entry.item),
            _ => None,
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        match &self.body {
            Body::Entry(entry) => entry.item.row().cloned().into_iter().collect(),
            Body::Pack(pack) => pack.rows.clone(),
            Body::Show(show, _) => show.rows.clone(),
            _ => Vec::new(),
        }
    }

    pub fn finished(&self) -> Vec<Row> {
        self.rows().into_iter().filter(Row::finished).collect()
    }

    pub fn height(&self, card: f32, picking: bool) -> f32 {
        let gap = if matches!(self.shape, Shape::Alone | Shape::Bottom) { GAP } else { 0. };
        let tall = match &self.body {
            Body::Group(head) => {
                return BEFORE_GROUP + GROUP + if head.note.is_empty() { 0. } else { NOTE + 4. };
            }
            Body::Tools => return TOOLS,
            Body::End => return if picking { END_PICKING } else { END },
            Body::Done(_) => DONE_ROW,
            Body::More(..) => MORE_ROW,
            _ => card,
        };
        tall + gap
    }
}

pub fn end() -> Line {
    Line::new("end", Body::End)
}

fn entry_key(entry: &Entry) -> String {
    match &entry.item {
        Item::Download(row, _) => row.key.clone(),
        Item::Wish(wish, _) => line_id(wish),
    }
}

fn one_line(meta: &str, note: &str) -> String {
    let parts = [meta, note.trim_end_matches('.')];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn head(group: &Group, why: &str) -> Head {
    let (meta, note) = match group.kind {
        GroupKind::Waiting => (group.meta.clone(), why.to_string()),
        GroupKind::Kept | GroupKind::NotKept => (one_line(&group.meta, group.note), String::new()),
        _ => (group.meta.clone(), group.note.to_string()),
    };
    Head {
        kind: Some(group.kind),
        title: group.kind.label().into(),
        meta,
        note,
        pace: group.pace,
        retry: group.retry,
        change: group.change,
        clear: false,
    }
}

fn pack_of(entries: &[&Entry]) -> Option<Pack> {
    let row = entries.first()?.item.row()?;
    let rows: Vec<Row> = entries.iter().filter_map(|entry| entry.item.row()).cloned().collect();
    let title = if row.title.is_empty() { row.name.clone() } else { row.title.clone() };
    let (hash, cover) = (row.info_hash.clone(), row.cover.clone());
    Some(Pack { hash, anime_id: row.anime_id, title, cover, rows })
}

fn moving(blocks: &[&Block], lines: &mut Vec<Line>) {
    let hash = |block: &&Block| match block {
        Block::Entry(Entry { item: Item::Download(row, _), .. }) if row.file.is_some() => row.info_hash.clone(),
        _ => String::new(),
    };
    let mut packs: BTreeMap<String, Vec<&Entry>> = BTreeMap::new();
    for block in blocks {
        if let Block::Entry(entry) = block {
            packs.entry(hash(block)).or_default().push(entry);
        }
    }
    let mut drawn = BTreeSet::new();
    for block in blocks {
        let own = hash(block);
        let entries = packs.get(&own).map(Vec::as_slice).unwrap_or_default();
        if own.is_empty() || entries.len() < 2 {
            plain(block, lines);
            continue;
        }
        if !drawn.insert(own.clone()) {
            continue;
        }
        lines.extend(pack_of(entries).map(|pack| Line::top(format!("pack-{own}"), Body::Pack(pack), true)));
        inside(entries.iter().copied(), entries.len(), false, true, lines);
    }
}

fn inside<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    count: usize,
    all_kept: bool,
    ends: bool,
    lines: &mut Vec<Line>,
) {
    for (at, entry) in entries.enumerate() {
        let last = ends && at + 1 == count;
        let line = Line::inside(entry_key(entry), Body::Entry(entry.clone()), last);
        lines.push(Line { all_kept, ..line });
    }
}

fn plain(block: &Block, lines: &mut Vec<Line>) {
    match block {
        Block::Entry(entry) => lines.push(Line::new(entry_key(entry), Body::Entry(entry.clone()))),
        Block::Hold(hold) => {
            lines.push(Line::new(format!("hold-{}-{}", hold.anime_id, hold.episode), Body::Hold(hold.clone())));
        }
        Block::Offer(offer) => lines.push(Line::new(offer_key(offer), Body::Offer(offer.clone()))),
        _ => {}
    }
}

fn run(run: &Run, folds: &Folds, lines: &mut Vec<Line>) {
    let folded = folds.folded(run);
    lines.push(Line::top(run.key.clone(), Body::Run(run.clone(), folded), !folded));
    if folded {
        return;
    }
    let shown = folds.shown(run);
    let left = run.entries.len() - shown.len();
    let from = lines.len();
    inside(shown.iter(), shown.len(), false, left == 0, lines);
    let told = run.reason().is_some();
    lines[from..].iter_mut().for_each(|line| line.told = told);
    if left > 0 {
        lines.push(Line::inside(format!("more-{}", run.key), Body::More(run.clone(), left), true));
    }
}

fn show(show: &Show, open: &BTreeSet<String>, lines: &mut Vec<Line>) {
    let is_open = open.contains(&show.key());
    lines.push(Line::top(format!("show-{}", show.key()), Body::Show(show.clone(), is_open), is_open));
    if is_open {
        let entries: Vec<Entry> =
            show.rows.iter().map(|row| Entry { item: Item::Download(row.clone(), None), position: None }).collect();
        inside(entries.iter(), entries.len(), show.all_kept(), true, lines);
    }
}

pub struct Plan<'a> {
    pub blocks: &'a [Block],
    pub folds: &'a Folds,
    pub open: &'a BTreeSet<String>,
    pub done: &'a [Finished],
    pub later: &'a [Later],
    pub why: &'a str,
}

impl Plan<'_> {
    pub fn lines(&self) -> (Vec<Line>, Vec<Line>) {
        let mut groups: Vec<(&Group, Vec<&Block>)> = Vec::new();
        for block in self.blocks {
            match block {
                Block::Group(group) => groups.push((group, Vec::new())),
                Block::Tools => {}
                other => {
                    if let Some((_, inside)) = groups.last_mut() {
                        inside.push(other);
                    }
                }
            }
        }
        groups.sort_by_key(|(group, _)| group.kind != GroupKind::Failed);
        let (mut busy, mut shelf) = (Vec::new(), Vec::new());
        let failed = groups.iter().filter(|(group, _)| group.kind == GroupKind::Failed).count();
        for (at, (group, blocks)) in groups.iter().enumerate() {
            if at == failed {
                self.finished(&mut busy);
            }
            let on_disk = matches!(group.kind, GroupKind::Kept | GroupKind::NotKept);
            if on_disk && shelf.is_empty() {
                shelf.push(Line::new("tools", Body::Tools));
            }
            let lines = if on_disk { &mut shelf } else { &mut busy };
            lines.push(Line::new(format!("group-{}", group.kind.label()), Body::Group(head(group, self.why))));
            if group.kind == GroupKind::Downloading {
                moving(blocks, lines);
                continue;
            }
            for block in blocks {
                match block {
                    Block::Run(it) => run(it, self.folds, lines),
                    Block::Show(it) => show(it, self.open, lines),
                    other => plain(other, lines),
                }
            }
        }
        if groups.len() == failed {
            self.finished(&mut busy);
        }
        self.planned(&mut busy);
        (busy, shelf)
    }

    fn planned(&self, lines: &mut Vec<Line>) {
        if self.later.is_empty() {
            return;
        }
        let count: usize = self.later.iter().map(|later| later.episodes.len()).sum();
        let head = Head {
            kind: None,
            title: "Scheduled".into(),
            meta: episode_count(count),
            note: "These start by themselves on their day.".into(),
            pace: false,
            retry: false,
            change: false,
            clear: false,
        };
        lines.push(Line::new("group-later", Body::Group(head)));
        lines.extend(self.later.iter().map(|later| Line::new(later_key(later), Body::Later(later.clone()))));
    }

    fn finished(&self, lines: &mut Vec<Line>) {
        if self.done.is_empty() {
            return;
        }
        let head = Head {
            kind: None,
            title: "Just finished".into(),
            meta: String::new(),
            note: String::new(),
            pace: false,
            retry: false,
            change: false,
            clear: true,
        };
        lines.push(Line::new("group-done", Body::Group(head)));
        lines.extend(self.done.iter().map(|one| Line::new(format!("done-{}", one.key), Body::Done(one.clone()))));
    }
}

fn later_key(later: &Later) -> String {
    format!("later-{}-{}", later.anime_id, later.episodes.first().copied().unwrap_or_default())
}

pub fn planned(all: &[Later], search: &str) -> Vec<Later> {
    let words = search.trim().to_lowercase();
    all.iter().filter(|later| later.title.to_lowercase().contains(&words)).cloned().collect()
}

pub fn why_waiting(sections: &Sections, at_once: usize, noticed: bool) -> String {
    if noticed || sections.line.is_empty() {
        return String::new();
    }
    let by_hand = |item: &Item| match item {
        Item::Download(row, wish) => {
            let state = wish.as_ref().or(row.wish.as_ref()).map(|wish| wish.state);
            state != Some(QueueState::Pending) && !row.waits_for_engine()
        }
        Item::Wish(wish, _) => wish.state == QueueState::Paused,
    };
    if sections.line.iter().all(by_hand) {
        return "You paused these. Press Resume on one to start it.".into();
    }
    match at_once {
        0 | 1 => "Yoru downloads one episode at a time. The next one starts by itself.".into(),
        many => format!("Yoru downloads up to {many} episodes at a time. The next one starts by itself."),
    }
}

fn spot(wish: &Queued) -> (i64, &str) {
    (wish.anime_id, &wish.ep_key)
}

pub fn went(line: &Line, sections: &Sections) -> Option<&'static str> {
    if matches!(line.body, Body::Later(_)) {
        return None;
    }
    let Some(item) = line.item() else { return Some("") };
    let mut own: Vec<(i64, &str)> = item.wish().map(spot).into_iter().collect();
    own.extend(item.row().into_iter().flat_map(|row| row.episodes.iter().map(|key| (row.anime_id, key.as_str()))));
    let row_here = |rows: &[Row]| {
        rows.iter().any(|row| {
            item.row().is_some_and(|own| own.key == row.key)
                || row.episodes.iter().any(|key| own.contains(&(row.anime_id, key.as_str())))
        })
    };
    let wish_here = |wishes: &[Queued]| wishes.iter().any(|wish| own.contains(&spot(wish)));
    let item_here = |items: &[Item]| items.iter().filter_map(Item::wish).any(|wish| own.contains(&spot(wish)));
    if row_here(&sections.finished) {
        Some("Finished")
    } else if row_here(&sections.active) || wish_here(&sections.searching) {
        Some("Downloading now")
    } else if item_here(&sections.failed) {
        Some("Failed")
    } else if row_here(&sections.held) || wish_here(&sections.waiting) {
        Some("Waiting in line")
    } else {
        None
    }
}

pub fn keep_still(old: &[Line], new: Vec<Line>, went: impl Fn(&Line) -> Option<&'static str>) -> Vec<Line> {
    if old.is_empty() {
        return new;
    }
    let mut fresh: HashMap<String, Line> = new.into_iter().map(|line| (line.key.clone(), line)).collect();
    let mut lines = Vec::with_capacity(old.len());
    for line in old {
        if let Some(own) = fresh.remove(&line.key) {
            lines.push(Line { shape: line.shape, ..own });
        } else if let Some(words) = went(line) {
            lines.push(Line { gone: words.into(), ..line.clone() });
        }
    }
    lines
}

pub fn tops(heights: &[f32]) -> Vec<f32> {
    let mut top = 0.;
    heights
        .iter()
        .map(|height| {
            let here = top;
            top += height;
            here
        })
        .collect()
}

fn moved(old: (&[Line], &[f32]), new: (&[Line], &[f32]), key: &str) -> Option<f32> {
    let place = |(lines, tops): (&[Line], &[f32])| {
        lines.iter().position(|line| line.key == key).and_then(|at| tops.get(at)).copied()
    };
    Some(place(new)? - place(old)?)
}

fn middle(moves: impl Iterator<Item = f32>) -> Option<f32> {
    let mut all: Vec<f32> = moves.take(AROUND).collect();
    all.sort_by(f32::total_cmp);
    all.get(all.len() / 2).copied()
}

pub fn shifted(old: (&[Line], &[f32]), new: (&[Line], &[f32]), scrolled: f32, under: Option<&str>) -> f32 {
    let of = |line: &Line| moved(old, new, &line.key);
    let around = |from: usize| middle(old.0.iter().skip(from).filter_map(of));
    if let Some(at) = under.and_then(|key| old.0.iter().position(|line| line.key == key)) {
        let (mine, usual) = (of(&old.0[at]), around(at));
        let above = middle(old.0[..at].iter().rev().filter_map(of));
        let near = |by: f32, other: f32| (by - other).abs() <= NEAR;
        let stayed =
            mine.filter(|by| usual.is_none_or(|usual| near(*by, usual)) || above.is_some_and(|above| near(*by, above)));
        return stayed.or(usual).unwrap_or(0.);
    }
    if scrolled < 1. {
        return 0.;
    }
    around(old.1.iter().position(|top| *top >= scrolled).unwrap_or(old.1.len())).unwrap_or(0.)
}

pub fn plain_reason(error: &str) -> String {
    let (tries, error) = match error.strip_prefix("gave up after ").and_then(|rest| rest.split_once(" tries: ")) {
        Some((count, rest)) if count.parse::<u32>().is_ok() => (Some(count), rest),
        _ => (None, error),
    };
    let mut text = error.trim().to_string();
    for start in ADVICE {
        for mark in [": ", "; "] {
            if let Some(at) = text.find(&format!("{mark}{start}")) {
                let advice = capital(&text[at + mark.len()..]);
                text = format!("{}. {advice}", &text[..at]);
            }
        }
    }
    let mut text = capital(&text);
    if !text.is_empty() && !text.ends_with(['.', '!', '?', '…']) {
        text.push('.');
    }
    match tries {
        Some(count) => format!("{text} Yoru tried {count} times."),
        None => text,
    }
}

pub struct Column {
    pub lines: Vec<Line>,
    pub faces: Vec<Face>,
    pub sizes: Rc<Vec<Size<Pixels>>>,
    pub scroll: VirtualListScrollHandle,
    pub glide: Glide,
    pub moves: Moves,
    tops: Vec<f32>,
    unit: f32,
}

impl Default for Column {
    fn default() -> Self {
        let scroll = VirtualListScrollHandle::new();
        Self {
            lines: Vec::new(),
            faces: Vec::new(),
            sizes: Rc::default(),
            glide: Glide::new(scroll.base_handle().clone(), Axis::Vertical),
            scroll,
            moves: Moves::default(),
            tops: Vec::new(),
            unit: 1.,
        }
    }
}

impl Column {
    pub fn scrolled(&self) -> f32 {
        -f32::from(self.scroll.base_handle().offset().y)
    }

    pub fn gone_down(&self, unit: f32) -> (f32, f32) {
        let room = f32::from(self.scroll.base_handle().bounds().size.height) / unit;
        let last = self.tops.last().copied().unwrap_or_default() - room;
        ((self.scrolled() / unit).max(0.), last.max(0.))
    }

    pub fn fill(&mut self, lines: Vec<Line>, heights: &[f32], unit: f32, pressed: Option<&str>, under: Option<&str>) {
        let tops = tops(heights);
        let (old, new) = ((&self.lines[..], &self.tops[..]), (&lines[..], &tops[..]));
        let by = pressed
            .and_then(|key| moved(old, new, key))
            .unwrap_or_else(|| shifted(old, new, self.scrolled() / self.unit, under));
        if by != 0. {
            let handle = self.scroll.base_handle();
            let now = handle.offset();
            handle.set_offset(point(now.x, (now.y - px(by * unit)).min(px(0.))));
        }
        let sizes: Vec<Size<Pixels>> = heights.iter().map(|height| size(px(0.), px(height * unit))).collect();
        if *self.sizes != sizes {
            self.sizes = Rc::new(sizes);
        }
        (self.lines, self.tops, self.unit) = (lines, tops, unit);
        let handle = self.scroll.base_handle();
        let room = f32::from(handle.bounds().size.height);
        let last = (self.tops.last().copied().unwrap_or_default() * unit - room).max(0.);
        if room > 0. && !self.lines.is_empty() && self.scrolled() > last {
            handle.set_offset(point(handle.offset().x, px(-last)));
        }
    }

    pub fn places(&self) -> Places {
        self.lines.iter().zip(&self.tops).map(|(line, top)| (line.key.clone(), *top)).collect()
    }

    pub fn place(&self, key: &str) -> Option<usize> {
        self.lines.iter().position(|line| line.key == key)
    }

    pub fn edges(&self, at: usize) -> Option<(f32, f32)> {
        let top = self.tops.get(at)? * self.unit;
        let tall = f32::from(self.sizes.get(at)?.height);
        Some((top, top + tall))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::downloads::{Growth, Sort, Tidy, View, episode_rows};
    use crate::server::downloads::{Download, Part};

    fn file(hash: &str, key: &str, percent: f64, paused: bool) -> Download {
        Download {
            info_hash: hash.into(),
            name: format!("{hash}.mkv"),
            title: format!("Show {key}"),
            anime_id: key.parse().unwrap_or(1),
            episode: "1".into(),
            episodes: vec!["1".into()],
            total_bytes: 100,
            bytes_on_disk: percent as i64,
            percent,
            paused,
            ..Download::default()
        }
    }

    fn pack(hash: &str, count: i64) -> Download {
        let part = |at: i64| Part {
            anime_id: 7,
            title: "Pack".into(),
            ep_key: at.to_string(),
            file_index: at,
            size: 100,
            done: 40,
            ..Part::default()
        };
        Download {
            files: count,
            parts: (1..=count).map(part).collect(),
            episodes: (1..=count).map(|at| at.to_string()).collect(),
            ..file(hash, "7", 40., false)
        }
    }

    fn wish(id: i64, key: &str, state: QueueState) -> Queued {
        Queued {
            anime_id: id,
            ep_key: key.into(),
            episode: key.parse().unwrap_or(0),
            state,
            title: format!("Show {id}"),
            ..Queued::default()
        }
    }

    fn sorted(items: &[Download], queue: &[Queued]) -> Sections {
        Sections::sort(episode_rows(items, &mut Growth::default(), 0), queue, &BTreeSet::new())
    }

    fn lines(items: &[Download], queue: &[Queued], open: &[&str], done: &[Finished]) -> (Vec<Line>, Vec<Line>) {
        let sections = sorted(items, queue);
        let view = View {
            items,
            sections: &sections,
            holds: &[],
            offers: &[],
            order: None,
            search: "",
            sort: Sort::Recent,
            at_once: 1,
            tidy: Tidy::default(),
        };
        let open = open.iter().map(|key| key.to_string()).collect();
        Plan { blocks: &view.blocks(), folds: &Folds::default(), open: &open, done, later: &[], why: "why" }.lines()
    }

    #[test]
    fn planned_episodes_come_last_and_can_be_searched() {
        let one = |id: i64, title: &str, episodes: &[i64]| Later {
            anime_id: id,
            title: title.into(),
            episodes: episodes.to_vec(),
            ..Later::default()
        };
        let all = [one(1, "Frieren", &[1, 2, 3]), one(2, "Conan", &[9])];
        let plan = |later: &[Later]| {
            let (folds, open) = (Folds::default(), BTreeSet::new());
            Plan { blocks: &[], folds: &folds, open: &open, done: &[], later, why: "" }.lines().0
        };
        let lines = plan(&all);
        assert_eq!(keys(&lines), ["group-later", "later-1-1", "later-2-9"]);
        let Body::Group(head) = &lines[0].body else { panic!() };
        assert!(head.meta == "4 episodes" && !head.clear);
        assert_eq!(keys(&plan(&planned(&all, " conan"))), ["group-later", "later-2-9"]);
        assert!(plan(&planned(&all, "naruto")).is_empty());
    }

    fn keys(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|line| line.key.as_str()).collect()
    }

    #[test]
    fn failed_comes_first_then_what_just_finished() {
        let items = [file("a", "1", 30., false), file("b", "2", 100., false)];
        let queue = [wish(3, "1", QueueState::Failed), wish(4, "1", QueueState::Pending)];
        let done = [Finished { key: "b".into(), ..Finished::default() }];
        let (busy, shelf) = lines(&items, &queue, &[], &done);
        assert_eq!(
            keys(&busy),
            ["group-Failed", "q-3-1", "group-done", "done-b", "group-Downloading", "a", "group-Waiting", "q-4-1"]
        );
        assert_eq!(keys(&shelf), ["tools", "group-Not kept", "b"]);
        let Body::Group(on_disk) = &shelf[1].body else { panic!() };
        assert!(on_disk.note.is_empty() && on_disk.meta.ends_with(" · Cleared when the room is full"));
        assert_eq!(
            one_line("1 episode", "They stay until you remove them."),
            "1 episode · They stay until you remove them"
        );
        let Body::Group(head) = &busy[6].body else { panic!() };
        assert_eq!(head.note, "why");
    }

    #[test]
    fn a_pack_is_one_card_with_a_line_for_each_episode() {
        let (busy, _) = lines(&[pack("p", 3)], &[], &[], &[]);
        assert_eq!(busy.len(), 5, "{:?}", keys(&busy));
        assert_eq!(busy[1].key, "pack-p");
        let shapes: Vec<Shape> = busy[1..].iter().map(|line| line.shape).collect();
        assert_eq!(shapes, [Shape::Top, Shape::Middle, Shape::Middle, Shape::Bottom]);
    }

    #[test]
    fn a_show_opens_and_closes() {
        let done = |hash: &str, key: &str| Download { episodes: vec![key.into()], ..file(hash, "5", 100., false) };
        let items = [done("a", "1"), done("b", "2")];
        assert_eq!(keys(&lines(&items, &[], &[], &[]).1), ["tools", "group-Not kept", "show-passing-5"]);
        let (_, open) = lines(&items, &[], &["passing-5"], &[]);
        assert_eq!(keys(&open)[2..], ["show-passing-5", "a", "b"]);
        assert_eq!(open[4].shape, Shape::Bottom);
    }

    #[test]
    fn nothing_jumps_while_the_pointer_is_there() {
        let items = [file("a", "1", 30., false), file("b", "2", 40., false)];
        let (old, _) = lines(&items, &[], &[], &[]);
        let later = [file("a", "1", 100., false), file("b", "2", 60., false), file("c", "3", 10., false)];
        let sections = sorted(&later, &[]);
        let still = keep_still(&old, lines(&later, &[], &[], &[]).0, |line| went(line, &sections));
        assert_eq!(keys(&still), ["group-Downloading", "a", "b"]);
        assert_eq!(still[1].gone, "Finished");
        assert_eq!(still[2].rows()[0].percent, 60.);
        assert!(!still[1].stops() && still[2].stops());
        let removed = [file("b", "2", 60., false)];
        let sections = sorted(&removed, &[]);
        let still = keep_still(&old, lines(&removed, &[], &[], &[]).0, |line| went(line, &sections));
        assert_eq!(keys(&still), ["group-Downloading", "b"]);
    }

    #[test]
    fn the_line_under_the_pointer_keeps_its_place() {
        let line = |key: &str| Line::new(key, Body::Tools);
        let old = [line("a"), line("b"), line("c")];
        let new = [line("x"), line("a"), line("c"), line("b")];
        let (was, is) = (tops(&[10., 10., 10.]), tops(&[30., 10., 10., 10.]));
        assert_eq!(is, [0., 30., 40., 50.]);
        assert_eq!(shifted((&old, &was), (&new, &is), 0., Some("b")), 40.);
        assert_eq!(shifted((&old, &was), (&new, &is), 0., None), 0.);
        assert_eq!(shifted((&old, &was), (&new, &is), 15., None), 20.);
        assert_eq!(shifted((&old, &was), (&new, &is), 500., Some("gone")), 0.);
        let far = tops(&[900., 10., 10., 10.]);
        assert_eq!(shifted((&old, &was), (&new, &far), 0., Some("b")), 910.);
        let paused = [line("b"), line("c"), line("x"), line("a")];
        let sank = tops(&[10., 10., 800., 10.]);
        assert_eq!(shifted((&old, &was), (&paused, &sank), 0., Some("a")), -10.);
    }

    #[test]
    fn opening_a_long_show_stays_at_its_top() {
        let line = |key: &str| Line::new(key, Body::Tools);
        let around = ["tools", "group", "first", "conan", "next", "last"].map(line);
        let mut open = around[..4].to_vec();
        open.extend((1..=40).map(|at| line(&format!("ep-{at}"))));
        open.extend_from_slice(&around[4..]);
        let (shut, long) = (tops(&[96.; 6]), tops(&[96.; 46]));
        assert_eq!(shifted((&around, &shut), (&open, &long), 0., Some("conan")), 0.);
        assert_eq!(shifted((&open, &long), (&around, &shut), 0., Some("conan")), 0.);
        assert_eq!(shifted((&around, &shut), (&open, &long), 0., Some("next")), 40. * 96.);
        let mut column = Column::default();
        column.fill(around.to_vec(), &[96.; 6], 1., None, None);
        column.fill(open.clone(), &[96.; 46], 1., Some("conan"), Some("next"));
        assert_eq!(column.scrolled(), 0.);
    }

    #[test]
    fn says_why_things_wait_only_when_no_notice_does() {
        let waiting = sorted(&[], &[wish(1, "1", QueueState::Pending)]);
        assert!(why_waiting(&waiting, 1, false).contains("one episode at a time"));
        assert!(why_waiting(&waiting, 3, false).contains("up to 3"));
        assert_eq!(why_waiting(&waiting, 1, true), "");
        assert_eq!(why_waiting(&Sections::default(), 1, false), "");
        let paused = sorted(&[], &[wish(1, "1", QueueState::Paused)]);
        assert!(why_waiting(&paused, 1, false).starts_with("You paused these"));
    }

    #[test]
    fn reasons_read_like_sentences() {
        for (error, words) in [
            (
                "gave up after 3 tries: nobody is sharing episode 5 right now: \
                 try again later, or pick a release by hand",
                "Nobody is sharing episode 5 right now. \
                 Try again later, or pick a release by hand. Yoru tried 3 times.",
            ),
            ("no release found for episode 2", "No release found for episode 2."),
            (
                "that release does not hold episode 3: pick another one",
                "That release does not hold episode 3. Pick another one.",
            ),
            ("gave up after x tries: no", "Gave up after x tries: no."),
            ("", ""),
        ] {
            assert_eq!(plain_reason(error), words);
        }
    }

    #[test]
    fn a_thousand_lines_are_quick_to_lay_out() {
        let queue: Vec<Queued> = (1..=1000).map(|at| wish(at, "1", QueueState::Pending)).collect();
        let (busy, _) = lines(&[], &queue, &[], &[]);
        assert_eq!(busy.len(), 1001);
        let heights: Vec<f32> = busy.iter().map(|line| line.height(ROW, false)).collect();
        assert_eq!(tops(&heights).len(), 1001);
    }
}
