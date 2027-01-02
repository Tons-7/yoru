use std::collections::BTreeSet;

use super::activity::size;
use super::downloads::{Growth, episode_rows};
use super::episodes::{Ask, Found, Listed, Stock, not_out_numbers, not_out_yet, passed_over, shown_number};
use super::library;
use crate::here::{alone, on_the_pc, the_pc};
use crate::server::downloads::{Cache, Download};
use crate::server::episodes::Episode;

pub const PICK_FIRST: &str = "Pick an episode to start from";

const RUNS: [usize; 3] = [5, 12, 24];
const MANY_PICKED: usize = 24;
const MANY_TO_GET: usize = 26;
const USUAL_BYTES: f64 = 1.5 * 1024. * 1024. * 1024.;

fn grouped(count: usize) -> String {
    library::grouped(count as i64)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    pub listed: Vec<i64>,
    order: Vec<(i64, i64)>,
    fillers: BTreeSet<i64>,
    start: Option<i64>,
}

impl Field {
    pub fn of(listed: &Listed, found: &Found, next: Option<i64>) -> Self {
        let rows = found.rows.iter().map(|episode| episode.number);
        let pickable = listed.out().filter(|episode| !found.lean || !passed_over(episode));
        let order: Vec<_> = pickable.map(|episode| (episode.number, shown_number(episode))).collect();
        let after = |next: i64| order.iter().map(|(number, _)| *number).find(|number| *number >= next);
        Self {
            listed: rows.filter(|number| listed.is_out(*number)).collect(),
            fillers: listed.out().filter(|episode| passed_over(episode)).map(|episode| episode.number).collect(),
            start: found.sought.or_else(|| next.and_then(after)),
            order,
        }
    }

    fn place(&self, number: Option<i64>) -> Option<usize> {
        self.order.iter().position(|(own, _)| Some(*own) == number)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choosing {
    pub on: bool,
    pub picked: BTreeSet<i64>,
    last: Option<i64>,
    before: Option<i64>,
    run: Vec<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bar {
    pub text: String,
    pub from: Option<i64>,
    pub runs: Vec<usize>,
    pub run: usize,
    pub between: Option<(i64, i64)>,
    pub all_chosen: bool,
    pub none_listed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sweep {
    was: Choosing,
    base: BTreeSet<i64>,
}

impl Sweep {
    pub fn over(&self, touched: &[i64], field: &Field) -> Choosing {
        let new = touched.iter().copied().filter(|number| field.listed.contains(number));
        let picked: BTreeSet<i64> = self.base.iter().copied().chain(new).collect();
        if picked.is_empty() && !self.was.on {
            return self.was.clone();
        }
        Choosing { on: true, picked, ..Choosing::default() }
    }

    pub fn cancel(self) -> Choosing {
        self.was
    }
}

impl Choosing {
    pub fn start(&mut self, first: Option<i64>) {
        self.on = true;
        if let Some(first) = first {
            *self = Self { on: true, picked: BTreeSet::from([first]), last: Some(first), ..Self::default() };
        }
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn click(&mut self, number: i64, ctrl: bool, shift: bool, field: &Field) -> bool {
        if !self.on && !ctrl {
            return false;
        }
        if !self.on {
            self.start(Some(number));
        } else if field.listed.contains(&number) {
            self.tap(number, shift, field);
        }
        true
    }

    pub fn tap(&mut self, number: i64, through: bool, field: &Field) {
        self.run.clear();
        let place = |wanted: i64| field.listed.iter().position(|own| *own == wanted);
        if let (true, Some(from), Some(to)) = (through, self.last.and_then(place), place(number)) {
            self.picked.extend(&field.listed[from.min(to)..=from.max(to)]);
            (self.last, self.before) = (Some(number), None);
        } else if self.picked.remove(&number) {
            (self.last, self.before) = (None, None);
        } else {
            self.picked.insert(number);
            (self.last, self.before) = (Some(number), self.last);
        }
    }

    pub fn sweep(&self, add: bool) -> Sweep {
        let base = if add { self.picked.clone() } else { BTreeSet::new() };
        Sweep { was: self.clone(), base }
    }

    pub fn pick(&mut self, numbers: &[i64], on: bool) {
        self.run.clear();
        if on {
            self.picked.extend(numbers);
        } else {
            self.picked.retain(|number| !numbers.contains(number));
        }
    }

    pub fn pick_all(&mut self, field: &Field) {
        self.on = true;
        self.pick(&field.listed, true);
    }

    pub fn clear(&mut self) {
        *self = Self { on: self.on, ..Self::default() };
    }

    pub fn has_all(&self, numbers: &[i64]) -> bool {
        !numbers.is_empty() && numbers.iter().all(|number| self.picked.contains(number))
    }

    fn start_at(&self, field: &Field) -> Option<usize> {
        field.place(self.last.or(field.start))
    }

    pub fn pick_run(&mut self, size: usize, field: &Field) {
        let Some(from) = self.start_at(field) else { return };
        let numbers: Vec<i64> = field.order.iter().skip(from).take(size).map(|(number, _)| *number).collect();
        self.picked.retain(|number| !self.run.contains(number));
        self.picked.extend(&numbers);
        self.run = numbers;
    }

    fn between<'a>(&self, field: &'a Field) -> Option<&'a [(i64, i64)]> {
        let (a, b) = (field.place(self.before)?, field.place(self.last)?);
        field.order.get(a.min(b)..=a.max(b))
    }

    pub fn pick_between(&mut self, field: &Field) {
        let numbers: Vec<i64> = self.between(field).unwrap_or_default().iter().map(|(number, _)| *number).collect();
        self.pick(&numbers, true);
    }

    pub fn filler_switched(&mut self, no_filler: bool, field: &Field) {
        self.run.clear();
        if !no_filler {
            return;
        }
        self.picked.retain(|number| !field.fillers.contains(number));
        if self.last.is_some_and(|last| field.fillers.contains(&last)) {
            (self.last, self.before) = (None, None);
        }
    }

    pub fn queued(&mut self, sent: &[i64]) {
        self.picked.retain(|number| !sent.contains(number));
        if self.picked.is_empty() {
            self.stop();
        }
    }

    pub fn bar(&self, field: &Field) -> Bar {
        let start = self.start_at(field);
        let left = start.map_or(0, |at| field.order.len() - at);
        let between = self.between(field).filter(|run| run.iter().any(|(number, _)| !self.picked.contains(number)));
        let listed: BTreeSet<i64> = field.listed.iter().copied().collect();
        let mut text = format!("{} of {} selected", grouped(self.picked.len()), grouped(field.order.len()));
        let absent = self.picked.difference(&listed).count();
        if absent > 0 {
            text += &format!(" · {} not shown", grouped(absent));
        }
        Bar {
            text,
            from: start.map(|at| field.order[at].1),
            runs: RUNS.into_iter().filter(|size| left >= *size).collect(),
            run: self.run.len(),
            between: between.and_then(|run| Some((run.first()?.1, run.last()?.1))),
            all_chosen: self.has_all(&field.listed),
            none_listed: field.listed.is_empty(),
        }
    }

    pub fn offers(&self, found: &Found, field: &Field) -> Vec<(String, Vec<i64>)> {
        let left = |number: &i64| !self.picked.contains(number);
        let all: Vec<i64> = field.listed.iter().copied().filter(left).collect();
        let passed = |number: &i64| found.rows.iter().any(|e| e.number == *number && passed_over(e));
        let plain: Vec<i64> = all.iter().copied().filter(|number| !passed(number)).collect();
        let mut offers = Vec::new();
        if !all.is_empty() {
            offers.push((format!("Select {}", grouped(all.len())), all.clone()));
        }
        if !plain.is_empty() && plain.len() < all.len() {
            offers.push((format!("Select {} non-filler", grouped(plain.len())), plain));
        }
        offers
    }

    pub fn ask(&self, count: usize) -> Option<Ask> {
        (count > MANY_PICKED).then(|| Ask {
            question: format!("Download {} episodes?", grouped(count)),
            yes: format!("Download {}", grouped(count)),
            note: String::new(),
        })
    }

    pub fn download_label(&self, count: usize, guest: bool) -> String {
        if count == 0 && !self.picked.is_empty() {
            return "Nothing to download".into();
        }
        let count = if count == 0 { String::new() } else { format!(" {}", grouped(count)) };
        format!("Download{count}{}", if guest { " to the PC" } else { "" })
    }
}

pub fn queued_words(queued: i64, asked: usize, paused: bool) -> String {
    if queued == 0 {
        return "Already queued or downloaded".into();
    }
    let plural = if asked == 1 { "" } else { "s" };
    let paused = if paused { ". Downloads are paused." } else { "" };
    let of = if queued == asked as i64 { String::new() } else { format!(" of {asked}") };
    format!("Queued {queued}{of} episode{plural}{paused}")
}

pub fn lined_up_words(added: i64) -> String {
    match added {
        0 => "Already in Up next".into(),
        1 => "Added 1 episode to Up next".into(),
        _ => format!("Added {added} episodes to Up next"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    Queued,
    ToGet,
    Unfinished,
    OnlyFiller,
    Nothing,
    Failed,
    NotOut,
    NoList,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Send,
    AskFirst,
    Open,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Get {
    pub numbers: Vec<i64>,
    pub left: Left,
    pub waiting: i64,
    pub paused: bool,
    pub fillers: usize,
    pub can_skip: bool,
    pub no_filler: bool,
    pub asks: bool,
    pub too_big: bool,
    pub bytes: i64,
    what: String,
    unfinished: usize,
    room: Option<(i64, String)>,
    listed: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Supply<'a> {
    pub episodes: &'a [Episode],
    pub unreleased: bool,
    pub failed: bool,
    pub stock: &'a Stock,
    pub episode_bytes: f64,
    pub drive: Option<&'a Cache>,
}

pub fn episode_bytes(downloads: &[Download], anime_id: i64) -> f64 {
    let rows = episode_rows(downloads, &mut Growth::default(), 0);
    let sized = rows.iter().filter(|row| row.anime_id == anime_id && !row.episodes.is_empty() && row.total_bytes > 0);
    let sizes: Vec<f64> = sized.map(|row| row.total_bytes as f64 / row.episodes.len() as f64).collect();
    if sizes.is_empty() { USUAL_BYTES } else { sizes.iter().sum::<f64>() / sizes.len() as f64 }
}

fn needs_words(count: usize, bytes: i64, room: Option<(i64, &str)>) -> String {
    let these = if count == 1 { "It needs".into() } else { format!("These {count} need") };
    let room = room.map(|(free, drive)| {
        let drive = if drive.is_empty() { "the drive" } else { drive };
        format!(", and {drive} has {} free", size(free))
    });
    format!("{these} about {}{}.", size(bytes), room.unwrap_or_default())
}

pub fn wont_fit(count: usize, episode_bytes: f64, drive: &Cache) -> Option<String> {
    let bytes = (count as f64 * episode_bytes).round() as i64;
    let free = drive.free_bytes.filter(|free| bytes > *free)?;
    Some(needs_words(count, bytes, Some((free, crate::here::drive(&drive.drive)))))
}

impl Get {
    pub fn of(supply: Supply, no_filler: bool, now: i64) -> Self {
        let Supply { episodes, unreleased, failed, stock, episode_bytes, drive } = supply;
        let later = not_out_numbers(episodes, now);
        let is_out = |e: &&Episode| !later.contains(&e.number) && !not_out_yet(e, now, unreleased);
        let out: Vec<&Episode> = episodes.iter().filter(is_out).collect();
        let free = |e: &&&Episode| !e.local && !stock.lined.contains(&e.number);
        let going = |e: &&Episode| stock.going.contains(&e.number);
        let lacks = |e: &&Episode| !e.on_disk || stock.begun.contains(&e.number);

        let missing: Vec<&Episode> = out.iter().filter(free).copied().filter(|e| !going(e) && lacks(e)).collect();
        let unfinished = out.iter().filter(free).copied().filter(going).count();
        let unwatched: Vec<&Episode> = missing.iter().copied().filter(|e| !e.watched).collect();
        let wanted = if unwatched.is_empty() { &missing } else { &unwatched };
        let fillers = wanted.iter().filter(|e| passed_over(e)).count();
        let kept = wanted.iter().filter(|e| !no_filler || !passed_over(e));
        let numbers: Vec<i64> = kept.map(|e| e.number).collect();

        let count = numbers.len();
        let what = match count {
            1 => "1 episode".into(),
            _ if no_filler && fillers > 0 => format!("{count} non-filler"),
            _ if count < missing.len() => format!("{count} unwatched"),
            _ => format!("all {count}"),
        };
        let left = match count {
            _ if stock.waiting > 0 => Left::Queued,
            1.. => Left::ToGet,
            _ if unfinished > 0 => Left::Unfinished,
            _ if fillers > 0 => Left::OnlyFiller,
            _ if !out.is_empty() => Left::Nothing,
            _ if failed => Left::Failed,
            _ if !episodes.is_empty() => Left::NotOut,
            _ => Left::NoList,
        };
        let bytes = (count as f64 * episode_bytes).round() as i64;
        let room = drive.and_then(|drive| Some((drive.free_bytes?, crate::here::drive(&drive.drive).into())));
        let too_big = room.as_ref().is_some_and(|(free, _)| bytes > *free);
        let can_skip = fillers > 0 && (no_filler || fillers < wanted.len());
        Self {
            numbers,
            left,
            waiting: stock.waiting,
            paused: stock.paused,
            fillers,
            can_skip,
            no_filler,
            asks: too_big || count > MANY_TO_GET || (can_skip && !no_filler),
            too_big,
            bytes,
            what,
            unfinished,
            room,
            listed: !episodes.is_empty(),
        }
    }

    pub fn press(&self, guest: bool) -> Press {
        match self.numbers.len() {
            0 => Press::Open,
            _ if guest || self.waiting > 0 => Press::Open,
            _ if self.asks => Press::AskFirst,
            _ => Press::Send,
        }
    }

    pub fn label(&self) -> String {
        match self.left {
            Left::Queued => format!("{} queued", self.waiting),
            Left::ToGet => format!("Download {}", self.what),
            Left::Unfinished => format!("{} unfinished", self.unfinished),
            Left::OnlyFiller => "Only filler left".into(),
            Left::Nothing => format!("All on {}", the_pc()),
            Left::Failed => "Couldn't load".into(),
            Left::NotOut => "Nothing out yet".into(),
            Left::NoList => "No episodes yet".into(),
        }
    }

    pub fn short_label(&self) -> String {
        match self.left {
            Left::ToGet => self.what.replacen("all", "All", 1),
            Left::OnlyFiller => "Only filler".into(),
            Left::Nothing => if alone() { "All saved" } else { "All on PC" }.into(),
            Left::NotOut => "Not out yet".into(),
            Left::NoList => "No episodes".into(),
            _ => self.label(),
        }
    }

    pub fn nothing_out(&self) -> bool {
        matches!(self.left, Left::NotOut | Left::NoList)
    }

    pub fn film_label(&self) -> &'static str {
        match self.left {
            Left::Queued => "Queued",
            Left::ToGet | Left::OnlyFiller => "Download",
            Left::Unfinished => "Not finished",
            Left::Nothing => on_the_pc(),
            Left::Failed => "Couldn't load",
            Left::NotOut | Left::NoList => "Not out yet",
        }
    }

    pub fn film_line(&self) -> Option<&'static str> {
        Some(match self.left {
            Left::Queued | Left::ToGet | Left::OnlyFiller => return None,
            Left::Unfinished => "The download isn't finished yet",
            Left::Nothing if alone() => "The film is on this device",
            Left::Nothing => "The film is on the PC",
            Left::Failed => "Couldn't load the film.",
            Left::NotOut | Left::NoList => "The film isn't out yet.",
        })
    }

    pub fn queued_line(&self) -> Option<String> {
        (self.waiting > 0).then(|| format!("{} queued on {}", self.waiting, the_pc()))
    }

    pub fn line(&self) -> Option<String> {
        if !self.numbers.is_empty() {
            return Some(format!("Download {} to {}", self.what, the_pc()));
        }
        Some(match self.left {
            Left::Queued | Left::ToGet => return None,
            Left::Unfinished if self.unfinished == 1 => "1 episode is not finished yet".into(),
            Left::Unfinished => format!("{} episodes are not finished yet", self.unfinished),
            Left::OnlyFiller => format!("Only filler isn't on {}.", the_pc()),
            Left::Nothing => format!("Every episode out is on {}", the_pc()),
            Left::Failed => "Couldn't load the episodes.".into(),
            _ if self.listed => {
                "Nothing is out yet. Auto-download in This show gets each episode as it comes out.".into()
            }
            _ => "Yoru has no episode list for this show yet.".into(),
        })
    }

    pub fn size_line(&self) -> String {
        format!("About {}", size(self.bytes))
    }

    pub fn filler_line(&self) -> String {
        let verb = if self.no_filler { "Leaves out" } else { "Would leave out" };
        let plural = if self.fillers == 1 { "" } else { "s" };
        format!("{verb} {} episode{plural}", grouped(self.fillers))
    }

    pub fn ask(&self) -> Ask {
        let count = self.numbers.len();
        let yes = if self.too_big { "Download anyway".into() } else { format!("Download {count}") };
        let room = self.room.as_ref().map(|(free, drive)| (*free, drive.as_str()));
        Ask { question: String::new(), yes, note: needs_words(count, self.bytes, room) }
    }

    pub fn stop(&self) -> Ask {
        let yes =
            if self.waiting == 1 { "Stop the download".into() } else { format!("Stop {} downloads", self.waiting) };
        Ask { question: String::new(), yes, note: "The one in progress too".into() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::episodes::Pull;

    fn episodes(count: i64, fillers: &[i64]) -> Vec<Episode> {
        let kind = |number| if fillers.contains(&number) { "filler".into() } else { String::new() };
        let one = |number| Episode { number, display: number, found: true, filler: kind(number), ..Episode::default() };
        (1..=count).map(one).collect()
    }

    fn field(episodes: &[Episode], next: Option<i64>) -> Field {
        let listed = Listed::of(episodes, 0, false);
        let mut found = Found::default();
        found.rows.clone_from(&listed.shown);
        Field::of(&listed, &found, next)
    }

    fn picked(choosing: &Choosing) -> Vec<i64> {
        choosing.picked.iter().copied().collect()
    }

    fn get(episodes: &[Episode], stock: &Stock, drive: Option<&Cache>, no_filler: bool) -> Get {
        let supply = Supply { episodes, unreleased: false, failed: false, stock, episode_bytes: 1e9, drive };
        Get::of(supply, no_filler, 0)
    }

    #[test]
    fn clicks_choose() {
        let field = field(&episodes(9, &[]), None);
        let mut choosing = Choosing::default();
        assert!(!choosing.click(2, false, false, &field));
        assert!(choosing.click(2, true, false, &field));
        assert!(choosing.click(5, false, true, &field));
        assert_eq!(picked(&choosing), [2, 3, 4, 5]);
        choosing.click(3, false, false, &field);
        assert_eq!(picked(&choosing), [2, 4, 5]);
        choosing.click(7, false, true, &field);
        assert_eq!(picked(&choosing), [2, 4, 5, 7]);
        choosing.click(40, false, false, &field);
        assert_eq!(picked(&choosing), [2, 4, 5, 7]);
    }

    #[test]
    fn a_drag_replaces_or_adds_and_can_be_undone() {
        let field = field(&episodes(9, &[]), None);
        let mut choosing = Choosing::default();
        assert_eq!(choosing.sweep(false).over(&[], &field), Choosing::default());
        choosing.click(1, true, false, &field);
        assert_eq!(picked(&choosing.sweep(false).over(&[4, 5, 50], &field)), [4, 5]);
        let sweep = choosing.sweep(true);
        assert_eq!(picked(&sweep.over(&[4, 5, 6], &field)), [1, 4, 5, 6]);
        assert_eq!(picked(&sweep.over(&[4], &field)), [1, 4]);
        assert_eq!(sweep.cancel(), choosing);
    }

    #[test]
    fn next_runs_replace_each_other() {
        let field = field(&episodes(30, &[]), Some(3));
        let mut choosing = Choosing::default();
        choosing.start(None);
        let bar = choosing.bar(&field);
        assert_eq!((bar.from, bar.runs), (Some(3), vec![5, 12, 24]));
        choosing.pick_run(12, &field);
        choosing.pick_run(5, &field);
        assert_eq!(picked(&choosing), [3, 4, 5, 6, 7]);
        assert_eq!(choosing.bar(&field).run, 5);
    }

    #[test]
    fn fills_the_gap_between_two() {
        let field = field(&episodes(9, &[]), None);
        let mut choosing = Choosing::default();
        choosing.click(7, true, false, &field);
        choosing.click(4, false, false, &field);
        assert_eq!(choosing.bar(&field).between, Some((4, 7)));
        choosing.pick_between(&field);
        assert_eq!((picked(&choosing), choosing.bar(&field).between), (vec![4, 5, 6, 7], None));
    }

    #[test]
    fn no_filler_drops_filler() {
        let field = field(&episodes(6, &[2, 3]), None);
        let mut choosing = Choosing::default();
        choosing.pick_all(&field);
        choosing.filler_switched(false, &field);
        assert_eq!(choosing.picked.len(), 6);
        choosing.filler_switched(true, &field);
        assert_eq!(picked(&choosing), [1, 4, 5, 6]);
        choosing.queued(&[1, 4]);
        assert!(choosing.on);
        choosing.queued(&[5, 6]);
        assert!(!choosing.on);
    }

    #[test]
    fn asks_above_twenty_four() {
        let field = field(&episodes(30, &[]), None);
        let mut choosing = Choosing::default();
        choosing.start(None);
        choosing.pick_run(24, &field);
        assert_eq!(choosing.ask(24), None);
        choosing.pick_all(&field);
        assert_eq!(choosing.ask(30).unwrap().question, "Download 30 episodes?");
        assert_eq!(choosing.download_label(30, true), "Download 30 to the PC");
        assert_eq!(choosing.download_label(0, true), "Nothing to download");
    }

    #[test]
    fn says_what_was_sent() {
        assert_eq!(queued_words(2, 3, true), "Queued 2 of 3 episodes. Downloads are paused.");
        assert_eq!(queued_words(1, 1, false), "Queued 1 episode");
        assert_eq!(queued_words(0, 3, true), "Already queued or downloaded");
        assert_eq!([lined_up_words(0), lined_up_words(1)], ["Already in Up next", "Added 1 episode to Up next"]);
    }

    #[test]
    fn the_button_gets_what_is_missing() {
        let mut list = episodes(4, &[2]);
        list[0].on_disk = true;
        let stock = Stock::default();
        let all = get(&list, &stock, None, false);
        assert_eq!((all.label(), all.press(false)), ("Download all 3".into(), Press::AskFirst));
        assert_eq!(all.filler_line(), "Would leave out 1 episode");
        let lean = get(&list, &stock, None, true);
        assert_eq!((lean.numbers.clone(), lean.press(false)), (vec![3, 4], Press::Send));
        assert_eq!((lean.label(), lean.press(true)), ("Download 2 non-filler".into(), Press::Open));
    }

    #[test]
    fn a_full_drive_asks_first() {
        let drive = Cache { free_bytes: Some(1_000_000_000), drive: "D:".into(), ..Cache::default() };
        let get = get(&episodes(2, &[]), &Stock::default(), Some(&drive), false);
        assert!(get.too_big && get.press(false) == Press::AskFirst);
        assert_eq!(get.ask().yes, "Download anyway");
        assert!(get.ask().note.contains("and D: has"));
        assert_eq!(wont_fit(2, 1e9, &drive), Some(get.ask().note));
        assert_eq!((wont_fit(1, 1000., &drive), wont_fit(9, USUAL_BYTES, &Cache::default())), (None, None));
    }

    #[test]
    fn the_button_says_why_there_is_nothing() {
        let mut stock = Stock::default();
        assert_eq!(get(&[], &stock, None, false).label(), "No episodes yet");
        stock.pulls.insert(1, (Pull::Paused, 3));
        stock.going.insert(1);
        assert_eq!(get(&episodes(1, &[]), &stock, None, false).label(), "1 unfinished");
        stock.waiting = 2;
        let queued = get(&episodes(1, &[]), &stock, None, false);
        assert_eq!((queued.label(), queued.stop().yes), ("2 queued".into(), "Stop 2 downloads".into()));
    }
}
