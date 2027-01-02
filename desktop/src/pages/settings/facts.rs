use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, Entity, SharedString, Subscription, Task};

use super::follow::Follow;
use super::own::{self, Own};
use super::pc;
use super::table::{self, GROUPS, Group, NEVER_ON_A_PHONE, NEXT, NOT_ON_A_PHONE, Named, OwnRow, own_row, said};
use crate::alerts::{self, Blocked};
use crate::here::alone;
use crate::parts::on_phone;
use crate::rules::keys::Keymap;
use crate::rules::options::{self, Amount, Choice, Facts, Item, Kept, Kind, Line, Note, Row};
use crate::rules::schedule::Clock;
use crate::rules::theme::Tone;
use crate::server::settings::Prefs;
use crate::state::fetching::*;
use crate::state::places::Tab;
use crate::state::store::{self, Look, Watch, watch};

const CARD_AGAIN: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct Entry {
    pub id: &'static str,
    pub tab: Tab,
    pub group: &'static str,
    pub kind: Kind,
    pub title: SharedString,
    pub about: SharedString,
    pub value: String,
    pub choices: Vec<Choice>,
    pub default: Option<String>,
    pub default_words: SharedString,
    pub changed: bool,
    pub amount: Option<Amount>,
    pub example: &'static str,
    pub this_pc: bool,
    pub under: bool,
    pub since: &'static str,
    pub off: Option<SharedString>,
    pub notes: Vec<Note>,
    pub lines: Vec<Line>,
    pub fault: Option<SharedString>,
    pub told: Option<SharedString>,
    pub busy: bool,
}

impl Entry {
    pub fn on(&self) -> bool {
        self.value == "true"
    }

    pub fn turns(&self) -> bool {
        self.kind == Kind::Switch && self.off.is_none()
    }

    pub fn value_words(&self) -> SharedString {
        words_for(self.kind, &self.value, &self.choices)
    }
}

pub struct Shown {
    pub group: &'static Group,
    pub about: SharedString,
    pub only_there: Option<SharedString>,
    pub rows: Vec<Entry>,
}

pub struct Ground {
    pub prefs: Watch<PrefsOf>,
    pub access: Watch<AccessNow>,
    pub setup: Watch<SetupNow>,
    pub accounts: Option<Watch<AccountList>>,
    pub profile: Option<Watch<MyProfile>>,
    pub finder: Option<Watch<SkipFinderNow>>,
    pub jimaku: Option<Watch<SubtitleKeySet>>,
    pub hidden: Option<Watch<HiddenShows>>,
    pub startup: Option<Watch<StartupNow>>,
    pub update: Option<Watch<UpdateNow>>,
    pub jobs: Option<Watch<JobList>>,
    pub corpus: Option<Watch<CatalogueSize>>,
    pub cache: Option<Watch<DriveSpace>>,
    pub adapters: Option<Watch<AdapterList>>,
    pub peers: Option<Watch<PeersFirewallNow>>,
    pub firewall: Option<Watch<FirewallNow>>,
    pub https: Option<Watch<HttpsNow>>,
    pub devices: Option<Watch<DeviceList>>,
    pub local: Option<Watch<LocalFolders>>,
    pub sites: Option<Watch<SiteList>>,
    pub since: Watch<UpdatedSince>,
    pub(in crate::pages) follow: Option<Follow>,
    own: Entity<Own>,
    tabs: Vec<Tab>,
    kept: RefCell<Option<Rc<Vec<Shown>>>>,
    card: Option<Task<()>>,
    _ears: [Subscription; 3],
}

pub fn clock() -> Clock {
    crate::actions::clock()
}

impl Ground {
    pub fn new(tabs: &[Tab], cx: &mut App) -> Entity<Self> {
        let own = own::install(cx);
        cx.new(|cx| {
            let heard = cx.observe(&own, |_, _, cx| cx.notify());
            let turned = cx.observe_self(|ground: &mut Self, cx| {
                ground.kept.borrow_mut().take();
                ground.settle(cx);
            });
            let mut ground = Self {
                prefs: watch(PrefsOf(0), cx),
                access: watch(AccessNow, cx),
                setup: watch(SetupNow, cx),
                accounts: None,
                profile: None,
                finder: None,
                jimaku: None,
                hidden: None,
                startup: None,
                update: None,
                jobs: None,
                corpus: None,
                cache: None,
                adapters: None,
                peers: None,
                firewall: None,
                https: None,
                devices: None,
                local: None,
                sites: None,
                since: watch(UpdatedSince, cx),
                follow: None,
                own,
                tabs: Vec::new(),
                kept: RefCell::default(),
                card: None,
                _ears: [heard, turned, cx.observe_global::<Blocked>(|_, cx| cx.notify())],
            };
            alerts::look_again(cx);
            ground.want(tabs, cx);
            ground
        })
    }

    pub fn want(&mut self, tabs: &[Tab], cx: &mut Context<Self>) {
        if self.tabs == tabs {
            return;
        }
        self.tabs = tabs.to_vec();
        self.settle(cx);
        cx.notify();
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let access = self.access.data(cx);
        let host = access.as_ref().is_some_and(|access| access.host);
        let open = host && access.is_some_and(|access| access.reachable);
        let tabs = self.tabs.clone();
        macro_rules! keep {
            ($($field:ident: $ask:expr, $on:expr, $($tab:ident)|+;)*) => {$(
                let on = $on && tabs.iter().any(|tab| matches!(tab, $(Tab::$tab)|+));
                if !on {
                    self.$field = None;
                } else if self.$field.is_none() {
                    self.$field = Some(watch($ask, cx));
                }
            )*};
        }
        keep! {
            accounts: AccountList, true, Accounts;
            profile: MyProfile, true, Accounts;
            finder: SkipFinderNow, true, Playback;
            jimaku: SubtitleKeySet, true, Language;
            hidden: HiddenShows, true, Appearance;
            startup: StartupNow, true, Computer;
            jobs: JobList, true, About;
            corpus: CatalogueSize, true, About;
            cache: DriveSpace, true, Storage;
            adapters: AdapterList, host, Downloads;
            peers: PeersFirewallNow, host, Downloads;
            sites: SiteList, true, Quality;
            firewall: FirewallNow, open, Devices;
            https: HttpsNow, open, Devices;
            devices: DeviceList, host, Devices;
            local: LocalFolders, true, Library;
        }
        let updated = self.since.data(cx).is_some_and(|since| !since.updated_from.is_empty());
        if !updated && !tabs.contains(&Tab::About) {
            self.update = None;
        } else if self.update.is_none() {
            self.update = Some(watch(UpdateNow, cx));
        }
        let card = self.setup.data(cx).is_some_and(|setup| options::waits_for_the_card(&setup.gpu_video));
        if !card || !tabs.contains(&Tab::Sound) {
            self.card = None;
        } else if self.card.is_none() {
            self.card = Some(cx.spawn(async move |ground, cx| {
                loop {
                    cx.background_executor().timer(CARD_AGAIN).await;
                    if ground.update(cx, |ground, cx| ground.setup.again(cx)).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    pub fn with<R>(&self, cx: &App, read: impl FnOnce(&Facts) -> R) -> R {
        fn data<A: Ask>(watch: &Option<Watch<A>>, cx: &App) -> Option<Arc<A::Got>> {
            watch.as_ref()?.data(cx)
        }
        let (prefs, access, setup) = (self.prefs.data(cx), self.access.data(cx), self.setup.data(cx));
        let accounts = data(&self.accounts, cx).or_else(|| store::known(&AccountList, cx));
        let (profile, finder, startup) = (data(&self.profile, cx), data(&self.finder, cx), data(&self.startup, cx));
        let (update, jobs, corpus) = (data(&self.update, cx), data(&self.jobs, cx), data(&self.corpus, cx));
        let (cache, adapters, peers) = (data(&self.cache, cx), data(&self.adapters, cx), data(&self.peers, cx));
        let (firewall, https, devices) = (data(&self.firewall, cx), data(&self.https, cx), data(&self.devices, cx));
        let own = self.own.read(cx).kept();
        let keys = Keymap::read(own.get(own::KEYS).map_or("", String::as_str));
        let clock = clock();
        let (ago, since) = (|at: i64| clock.relative(at), |at: i64| clock.since(at));
        let day = |at: i64| clock.date(at).strftime("%b %-d, %Y").to_string();
        let store = store::here(cx).read(cx);
        let card = setup.as_ref().map(|setup| &setup.gpu_video);
        let facts = Facts {
            prefs: prefs.as_deref(),
            device: Some(own),
            keys: Some(&keys),
            access: access.as_deref(),
            accounts: accounts.as_deref().map(Vec::as_slice),
            profile: profile.as_deref(),
            setup: setup.as_deref(),
            card: card.filter(|card| cfg!(windows) || **card != Default::default()),
            startup: startup.as_deref(),
            update: update.as_deref(),
            jobs: jobs.as_deref().map(Vec::as_slice),
            new_data: corpus.as_deref().map(|corpus| &corpus.new_data),
            finder: finder.as_deref(),
            jimaku: data(&self.jimaku, cx).as_deref().copied(),
            hidden_shows: data(&self.hidden, cx).map_or(0, |hidden| hidden.len()),
            cache: cache.as_deref(),
            adapters: adapters.as_deref(),
            adapters_failed: failed(&self.adapters, cx),
            peers: peers.as_deref(),
            peers_failed: failed(&self.peers, cx),
            firewall: firewall.as_deref(),
            firewall_failed: failed(&self.firewall, cx),
            https: https.as_deref(),
            devices: devices.as_deref(),
            server: store.yoru().base(),
            mac: cfg!(target_os = "macos"),
            ago: Some(&ago),
            since: Some(&since),
            day: Some(&day),
        };
        read(&facts)
    }

    pub fn missing(&self, id: &str, cx: &App) -> Option<Missing> {
        match id {
            "profile-name" => missing(&self.accounts, cx).or_else(|| missing(&self.profile, cx)),
            "profile-picture" => missing(&self.profile, cx),
            "anilist" | "mal" | "anilist-import" => missing(&self.accounts, cx),
            "local-folders" => missing(&self.local, cx),
            "release-sites" => missing(&self.sites, cx),
            "jimaku" => missing(&self.jimaku, cx),
            "not-interested" => missing(&self.hidden, cx),
            "known-devices" => missing(&self.devices, cx),
            "https" => missing(&self.https, cx),
            "firewall" if !failed(&self.firewall, cx) => missing(&self.firewall, cx),
            "in-use" => missing(&self.cache, cx).filter(|missing| *missing != Missing::Yet),
            "incoming-peers" => missing(&self.peers, cx),
            "downloads.adapter" => missing(&self.adapters, cx),
            "start-at-sign-in" if failed(&self.startup, cx) => missing(&self.startup, cx),
            "jobs" => missing(&self.jobs, cx),
            "approval" => missing(&self.devices, cx),
            "window.on_close" => missing(&self.startup, cx),
            "update" => missing(&self.update, cx),
            "folders" | "programs" => gap(&self.setup, cx),
            "playback.gpu_upscale" if cfg!(windows) => gap(&self.setup, cx),
            "discord.enabled" | "allow-devices" | "window.mode" | "power.awake_watching" => gap(&self.access, cx),
            _ => None,
        }
    }

    pub fn host(&self, cx: &App) -> bool {
        self.access.data(cx).is_some_and(|access| access.host)
    }

    pub fn groups(&self, cx: &App) -> Rc<Vec<Shown>> {
        if let Some(kept) = self.kept.borrow().as_ref() {
            return kept.clone();
        }
        let own = self.own.read(cx);
        let waits = |id: &str| self.missing(id, cx);
        let made = self.with(cx, |facts| shown(facts, own, &Which::All, &waits));
        let made = Rc::new(say_blocked(made, alerts::blocked(cx)));
        *self.kept.borrow_mut() = Some(made.clone());
        made
    }

    pub fn find(&self, typed: &str, cx: &App) -> Vec<Shown> {
        let words: Vec<String> = typed.to_lowercase().split_whitespace().map(String::from).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let own = self.own.read(cx);
        let found = self.with(cx, |facts| shown(facts, own, &Which::Saying(typed, &words), &|_| None));
        say_blocked(found, alerts::blocked(cx))
    }

    pub fn entry(&self, id: &str, cx: &App) -> Option<Entry> {
        self.groups(cx).iter().flat_map(|shown| &shown.rows).find(|row| row.id == id).cloned()
    }

    pub fn news_from(&self, cx: &App) -> Option<String> {
        let since = self.since.data(cx)?;
        let seen = self.prefs.data(cx)?.word("settings.new_seen").to_string();
        options::news_since(&since.updated_from, &seen).map(String::from)
    }

    pub fn look_at_firewall(&self, cx: &mut App) {
        if let Some(peers) = &self.peers {
            peers.again(cx);
        }
        if let Some(firewall) = &self.firewall {
            firewall.again(cx);
        }
    }

    pub fn after_pref(&self, key: &str, cx: &mut App) {
        match key {
            "downloads.adapter" => self.look_at_firewall(cx),
            "update.auto" => {
                if let Some(update) = &self.update {
                    update.again(cx);
                }
            }
            _ => {}
        }
    }

    pub fn again(&self, cx: &mut App) {
        self.prefs.again(cx);
        self.access.again(cx);
        self.setup.again(cx);
        self.since.again(cx);
        macro_rules! ask {
            ($($field:ident)*) => {$(
                if let Some(watch) = &self.$field {
                    watch.again(cx);
                }
            )*};
        }
        ask!(accounts profile finder jimaku hidden startup update jobs corpus cache adapters peers firewall https
            devices local sites);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Missing {
    Yet,
    Away,
    Failed(SharedString),
}

fn failed<A: Ask>(watch: &Option<Watch<A>>, cx: &App) -> bool {
    watch.as_ref().is_some_and(|watch| matches!(watch.look(cx), Look::Failed(_)))
}

fn missing<A: Ask>(watch: &Option<Watch<A>>, cx: &App) -> Option<Missing> {
    gap(watch.as_ref()?, cx)
}

fn gap<A: Ask>(watch: &Watch<A>, cx: &App) -> Option<Missing> {
    match watch.look(cx) {
        Look::Loading => Some(Missing::Yet),
        Look::Away => Some(Missing::Away),
        Look::Failed(fault) => Some(Missing::Failed(fault.words.clone().into())),
        _ => None,
    }
}

enum Which<'a> {
    All,
    Saying(&'a str, &'a [String]),
}

fn unread(id: &'static str, named: &Named, group: &'static Group) -> Option<Entry> {
    let row = options::GROUPS.iter().flat_map(|old| old.rows).find(|row| row.id == id)?;
    let title = [named.name, row.name(), group.title].into_iter().find(|name| !name.is_empty()).unwrap_or_default();
    Some(Entry {
        id,
        tab: group.tab,
        group: group.title,
        kind: Kind::Panel,
        title: title.into(),
        about: SharedString::default(),
        value: String::new(),
        choices: Vec::new(),
        default: None,
        default_words: SharedString::default(),
        changed: false,
        amount: None,
        example: "",
        this_pc: false,
        under: false,
        since: "",
        off: None,
        notes: Vec::new(),
        lines: Vec::new(),
        fault: None,
        told: None,
        busy: false,
    })
}

fn say_blocked(mut shown: Vec<Shown>, blocked: bool) -> Vec<Shown> {
    let rows = shown.iter_mut().flat_map(|shown| &mut shown.rows);
    for row in rows.filter(|row| blocked && row.id == "alerts-here" && row.on()) {
        row.notes.push(Note { tone: Tone::Bad, text: alerts::BLOCKED.into() });
        (row.fault, row.told) = (None, None);
    }
    shown
}

fn shown(facts: &Facts, own: &Own, which: &Which, waits: &dyn Fn(&str) -> Option<Missing>) -> Vec<Shown> {
    let prefs = facts.prefs.map(as_new);
    let plain = Facts { prefs: prefs.as_ref(), device: None, keys: None, ..*facts };
    let sections: Vec<_> = options::Tab::all().flat_map(|tab| options::page(tab, facts)).collect();
    let away: HashMap<&str, &str> = sections
        .iter()
        .filter_map(|section| Some((section.group, section.only_there?)))
        .flat_map(|(group, told)| group.rows.iter().map(move |row| (row.id, told)))
        .collect();
    let mut items: HashMap<&str, Item> =
        sections.into_iter().flat_map(|section| section.items).map(|item| (item.row.id, item)).collect();
    let said = match which {
        Which::All => Vec::new(),
        Which::Saying(typed, _) => options::search(typed, facts),
    };
    let elsewhere: Vec<&str> = said
        .iter()
        .filter(|section| section.only_there.is_some())
        .flat_map(|section| section.group.rows.iter().map(|row| row.id))
        .collect();
    let mut found: HashMap<&str, Item> =
        said.into_iter().flat_map(|section| section.items).map(|item| (item.row.id, item)).collect();
    let mut all = Vec::new();
    let alone = alone();
    for group in &GROUPS {
        if on_phone() && group.tab == Tab::Computer {
            continue;
        }
        let whole = match which {
            Which::All => true,
            Which::Saying(_, words) => says(words, &[group.title, group.words, group.tab.title()]),
        };
        let mut rows = Vec::new();
        for named in group.rows {
            let misplaced = if on_phone() { NEVER_ON_A_PHONE.contains(&named.id) } else { named.id == pc::ROW };
            let open = named.id == "allow-devices" && facts.access.is_some_and(|access| access.reachable);
            if misplaced || alone && !open && NOT_ON_A_PHONE.contains(&named.id) {
                continue;
            }
            let mut entry = match own_row(named.id) {
                Some(row) => own_entry(row, named, group, own),
                None => match items.remove(named.id) {
                    Some(item) => entry(item, named, group, facts, &plain, own),
                    None => match (waits(named.id), unread(named.id, named, group)) {
                        (Some(Missing::Yet), _) if !rows.is_empty() => continue,
                        (Some(_), Some(unread)) => unread,
                        _ => continue,
                    },
                },
            };
            if let Which::Saying(_, words) = which {
                let more = own_row(named.id).map_or("", |row| row.words);
                let mine = whole || says(words, &[&entry.title, &entry.about, named.name, named.words, more]);
                match found.remove(named.id) {
                    _ if mine => {}
                    Some(narrow) => entry.lines = narrow.lines,
                    None => continue,
                }
            }
            rows.push(entry);
        }
        let only_there = group.rows.iter().find_map(|named| away.get(named.id));
        let meant = whole || group.rows.iter().any(|named| elsewhere.contains(&named.id));
        let only_there = only_there.filter(|_| meant).map(|told| SharedString::from(*told));
        let phones = group.rows.iter().any(|named| named.id == "streaming-quality") && rows.is_empty() && whole;
        let only_there = only_there.or(phones.then(|| table::PHONES_PLAY.into()));
        if !rows.is_empty() || only_there.is_some() {
            all.push(Shown { group, about: about_of(group, facts), only_there, rows });
        }
    }
    all
}

fn about_of(group: &Group, facts: &Facts) -> SharedString {
    let first = group.rows.first().map_or("", |named| named.id);
    let old = options::GROUPS.iter().find(|old| old.rows.iter().any(|row| row.id == first));
    match first {
        "update" | "programs" => said(&old.map(|old| old.about(facts)).unwrap_or_default()).into(),
        "allow-devices" if !facts.access.is_some_and(|access| access.reachable) => SharedString::default(),
        _ => group.about.into(),
    }
}

fn says(words: &[String], texts: &[&str]) -> bool {
    let all = texts.join(" ").to_lowercase();
    let single = |word: &str| word.strip_suffix('s').filter(|one| one.len() > 3).is_some_and(|one| all.contains(one));
    words.iter().all(|word| all.contains(word.as_str()) || single(word))
}

fn as_new(prefs: &Prefs) -> Prefs {
    Prefs { effective: prefs.defaults.clone(), overrides: BTreeMap::new(), ..prefs.clone() }
}

pub fn keys_of(row: &Row) -> Vec<&'static str> {
    match (row.id, row.kept) {
        ("cache.prefetch_next", Kept::Server(key)) => vec![key, "cache.prefetch_count"],
        (_, Kept::Server(key)) => vec![key],
        _ => Vec::new(),
    }
}

fn words_for(kind: Kind, value: &str, choices: &[Choice]) -> SharedString {
    let label = |value: &str| choices.iter().find(|choice| choice.value == value).map(|choice| choice.label.clone());
    let some = |words: String| if words.is_empty() { "None".into() } else { words };
    match kind {
        Kind::Switch => if value == "true" { "On" } else { "Off" }.into(),
        Kind::List => some(options::list_text(value)).into(),
        Kind::Order => {
            let names = options::chosen_languages(value).iter().filter_map(|code| label(code)).collect::<Vec<_>>();
            some(names.join(", ")).into()
        }
        Kind::Several => match options::hidden_home_rows(value).len() {
            0 => "all on".into(),
            count => format!("{count} off").into(),
        },
        _ => label(value).unwrap_or_else(|| value.to_string()).into(),
    }
}

fn entry(item: Item, named: &Named, group: &'static Group, facts: &Facts, plain: &Facts, own: &Own) -> Entry {
    let row = item.row;
    let device = matches!(row.kept, Kept::Device(_));
    let kept = device || matches!(row.kept, Kept::Server(_));
    let default = (kept && row.kind != Kind::Action).then(|| row.value(plain));
    let raw = |prefs: &Prefs, key: &str| prefs.effective.get(key).filter(|kept| !kept.is_empty()).cloned();
    let differs = |key: &&str| {
        facts.prefs.is_some_and(|prefs| raw(prefs, key).is_some_and(|kept| Some(&kept) != prefs.defaults.get(*key)))
    };
    let apart = device || keys_of(row).iter().any(differs);
    let keys = row.id == "keyboard-shortcuts" && facts.keys.is_some_and(|keys| *keys != Keymap::default());
    let wallpaper = row.id == "display.theme" && own.kept().get(super::own::WALLPAPER).is_some_and(|on| on == "1");
    let changed = keys || wallpaper || apart && default.as_ref().is_some_and(|default| *default != item.value);
    let mut choices = item.choices;
    if row.id == "playback.player"
        && let Some(first) = choices.first_mut()
    {
        first.label = "In Yoru".into();
    }
    let known = if row.kind == Kind::Number { row.choices(plain) } else { choices.clone() };
    let title = if named.name.is_empty() { item.title } else { named.name.into() };
    let about = if named.about.is_empty() { said(&item.about) } else { named.about.into() };
    Entry {
        id: row.id,
        tab: group.tab,
        group: group.title,
        kind: row.kind,
        title: title.into(),
        about: about.into(),
        default_words: default.as_ref().map(|value| words_for(row.kind, value, &known)).unwrap_or_default(),
        value: item.value,
        choices,
        default,
        changed,
        amount: row.amount(facts),
        example: row.example,
        this_pc: device,
        under: row.under,
        since: row.since,
        off: item.off.map(|why| said(why).into()),
        notes: item.notes.into_iter().map(|note| Note { text: said(&note.text), ..note }).collect(),
        lines: item.lines,
        fault: own.fault(row.id),
        told: own.told(row.id),
        busy: own.busy(row.id),
    }
}

fn own_entry(row: &'static OwnRow, named: &Named, group: &'static Group, own: &Own) -> Entry {
    let choices: Vec<Choice> =
        row.choices.iter().map(|(value, label)| Choice { value: (*value).into(), label: (*label).into() }).collect();
    let kept = own.kept().get(row.key).filter(|kept| row.takes(kept));
    let usual = row.usual();
    let value = kept.cloned().unwrap_or_else(|| usual.into());
    let title = if named.name.is_empty() { row.title } else { named.name };
    Entry {
        id: row.id,
        tab: group.tab,
        group: group.title,
        kind: row.kind,
        title: title.into(),
        about: if row.id == pc::ROW { pc::about() } else { row.about.into() },
        default_words: words_for(row.kind, usual, &choices),
        changed: value != usual,
        value,
        choices,
        default: Some(usual.into()),
        amount: None,
        example: "",
        this_pc: row.id != pc::ROW,
        under: false,
        since: NEXT,
        off: None,
        notes: Vec::new(),
        lines: Vec::new(),
        fault: own.fault(row.id),
        told: own.told(row.id),
        busy: own.busy(row.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::devices::Access;

    fn prefs(set: &[(&str, &str)]) -> Prefs {
        let pairs = [
            ("playback.autoplay", "true"),
            ("playback.night", "false"),
            ("display.theme", "moon"),
            ("display.black", "false"),
            ("cache.prefetch_next", "false"),
            ("cache.prefetch_count", "1"),
            ("cache.budget_bytes", "5368709120"),
            ("subtitle.languages", "[\"en\"]"),
        ];
        let text = |(key, value): &(&str, &str)| (key.to_string(), value.to_string());
        let defaults: BTreeMap<String, String> = pairs.iter().map(text).collect();
        let mut effective = defaults.clone();
        effective.extend(set.iter().map(text));
        Prefs { effective, defaults, ..Prefs::default() }
    }

    fn all(set: &[(&str, &str)], own: &Own, which: &Which) -> Vec<Shown> {
        let prefs = prefs(set);
        let access = Access { host: true, ..Access::default() };
        let keys = Keymap::default();
        let facts = Facts {
            prefs: Some(&prefs),
            device: Some(own.kept()),
            keys: Some(&keys),
            access: Some(&access),
            ..Facts::default()
        };
        shown(&facts, own, which, &|_| None)
    }

    #[test]
    fn blocked_alerts_say_so_only_while_they_are_on() {
        let prefs = prefs(&[]);
        let facts = Facts { prefs: Some(&prefs), ..Facts::default() };
        let notes = |blocked, on: bool| {
            let mut all = shown(&facts, &Own::default(), &Which::All, &|_| None);
            let row = all.iter_mut().flat_map(|part| &mut part.rows).find(|row| row.id == "alerts-here");
            if let Some(row) = row {
                row.value = on.to_string();
            }
            let all = say_blocked(all, blocked);
            let row = all.into_iter().flat_map(|part| part.rows).find(|row| row.id == "alerts-here");
            row.map(|row| row.notes.iter().any(|note| note.text == alerts::BLOCKED))
        };
        assert_eq!(notes(true, true), Some(true));
        assert_eq!(notes(false, true), Some(false));
        assert_eq!(notes(true, false), Some(false));
    }

    #[test]
    fn what_only_the_pc_can_set_is_found_with_the_words_that_say_so() {
        let (prefs, access) = (prefs(&[]), Access::default());
        let facts = Facts { prefs: Some(&prefs), access: Some(&access), ..Facts::default() };
        let told = |typed: &str| {
            let all = shown(&facts, &Own::default(), &Which::Saying(typed, &[typed.to_string()]), &|_| None);
            all.iter().any(|part| part.only_there.is_some() && part.rows.is_empty())
        };
        assert!(told("firewall"));
        assert!(!told("zzzz"));
    }

    #[test]
    fn a_part_that_failed_to_load_says_so_in_its_place() {
        let prefs = prefs(&[]);
        let facts = Facts { prefs: Some(&prefs), ..Facts::default() };
        let failed = |id: &str| (id == "folders").then(|| Missing::Failed("No answer".into()));
        let titled = |waits: &dyn Fn(&str) -> Option<Missing>| {
            let all = shown(&facts, &Own::default(), &Which::All, waits);
            all.iter().flat_map(|part| &part.rows).find(|row| row.id == "folders").map(|row| row.title.to_string())
        };
        assert_eq!(titled(&|_| None), None);
        assert_eq!(titled(&failed).as_deref(), Some("Where things go"));
    }

    #[test]
    fn a_part_that_is_still_to_come_always_has_a_name() {
        let prefs = prefs(&[]);
        let facts = Facts { prefs: Some(&prefs), ..Facts::default() };
        let all = shown(&facts, &Own::default(), &Which::All, &|_| Some(Missing::Away));
        for row in all.iter().flat_map(|part| &part.rows).filter(|row| row.kind == Kind::Panel) {
            assert!(!row.title.is_empty(), "{}", row.id);
        }
    }

    fn changed(set: &[(&str, &str)]) -> Vec<(&'static str, String)> {
        let groups = all(set, &Own::default(), &Which::All);
        let rows = groups.into_iter().flat_map(|shown| shown.rows).filter(|row| row.changed);
        rows.map(|row| (row.id, row.default_words.to_string())).collect()
    }

    fn found(typed: &str) -> Vec<&'static str> {
        let words: Vec<String> = typed.split_whitespace().map(String::from).collect();
        let groups = all(&[], &Own::default(), &Which::Saying(typed, &words));
        groups.into_iter().flat_map(|shown| shown.rows).map(|row| row.id).collect()
    }

    #[test]
    fn nothing_is_changed_in_a_new_yoru() {
        assert!(changed(&[]).is_empty());
    }

    #[test]
    fn a_change_is_measured_against_what_the_server_starts_with() {
        assert_eq!(changed(&[("playback.autoplay", "false")]), [("playback.autoplay", "On".to_string())]);
        assert_eq!(changed(&[("playback.night", "true")]), [("playback.night", "Off".to_string())]);
        assert_eq!(changed(&[("cache.prefetch_count", "2")]), []);
        let ahead = changed(&[("cache.prefetch_count", "2"), ("cache.prefetch_next", "true")]);
        assert_eq!(ahead, [("cache.prefetch_next", "Off".to_string())]);
        assert_eq!(changed(&[("subtitle.languages", "[]")]), [("subtitle.languages", "English".to_string())]);
    }

    #[test]
    fn black_that_comes_with_the_theme_is_not_a_change_of_its_own() {
        let ids: Vec<_> = changed(&[("display.theme", "mono")]).into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, ["display.theme"]);
    }

    #[test]
    fn a_row_is_found_by_its_new_its_old_name_and_its_words() {
        assert!(found("night").contains(&"playback.night"));
        assert!(found("anime4k").contains(&"playback.anime4k"));
        assert!(found("sharper").contains(&"playback.anime4k"));
        assert!(found("auto next").contains(&"playback.autonext"));
        assert!(found("play next").contains(&"playback.autonext"));
        assert!(found("cover size").contains(&"own.covers"));
        assert!(found("zoom").contains(&"own.size"));
        assert!(found("zzzz").is_empty());
    }

    #[test]
    fn broken_values_of_this_pc_fall_back() {
        let own = Own::default();
        let groups = all(&[], &own, &Which::All);
        let rows: Vec<_> = groups.iter().flat_map(|shown| &shown.rows).collect();
        let size = rows.iter().find(|row| row.id == "own.size").unwrap();
        assert_eq!((size.value.as_str(), size.this_pc, size.changed), ("1", true, false));
        assert_eq!(size.default_words, "100%");
    }
}
