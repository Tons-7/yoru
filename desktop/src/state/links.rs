use crate::server::rooms::RoomLink;

use super::places::{Asked, LONGEST, Place, plain, typed};

const LONGEST_MAGNET: usize = 16 * 1024;
const MOST_DIGITS: usize = 4;
const ALWAYS_HOME: &str = "http://localhost:4321";
const OWN_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];
const SITES: [(&str, Site); 2] = [("anilist.co", Site::AniList), ("myanimelist.net", Site::MyAnimeList)];
const EPISODE_WORDS: [&str; 7] = ["episodes", "episode", "eps", "ep", "e", "#", "第"];
const NOT_EPISODES: [&str; 11] =
    ["season", "part", "cour", "stage", "movie", "film", "vol", "volume", "chapter", "act", "s"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    AniList,
    MyAnimeList,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Meaning {
    Nothing,
    Place(Place),
    Show(Site, i64),
    Room(RoomLink),
    Magnet(Magnet),
    BadMagnet,
    Torrent,
    Unknown,
    Search(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Magnet {
    pub link: String,
    pub hash: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Door {
    pub base: String,
    pub token: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Episodes {
    pub first: i64,
    pub last: i64,
}

impl Meaning {
    pub fn read(text: &str, homes: &[&str]) -> Self {
        let text = text.trim();
        if text.is_empty() {
            return Self::Nothing;
        }
        let whole = text.lines().next().filter(|line| starts(line, "magnet:"));
        if let Some(magnet) = whole.or_else(|| text.split_whitespace().find(|part| starts(part, "magnet:"))) {
            return Magnet::read(magnet).map_or(Self::BadMagnet, Self::Magnet);
        }
        if text.len() > LONGEST {
            return Self::Search(typed(text));
        }
        if let Some(room) = RoomLink::read(text) {
            return Self::Room(room);
        }
        if let Some((site, id)) = show(text) {
            return Self::Show(site, id);
        }
        let Some(link) = text.split_whitespace().find(|part| is_link(part)) else {
            return Self::Search(typed(text));
        };
        if let Some(meaning) = at_home(link, homes) {
            return meaning;
        }
        let words = text.split_whitespace().filter(|part| !is_link(part)).collect::<Vec<_>>().join(" ");
        match path(link).to_ascii_lowercase().ends_with(".torrent") {
            true => Self::Torrent,
            false if words.is_empty() => Self::Unknown,
            false => Self::Search(typed(&words)),
        }
    }

    pub fn offer(&self) -> &'static str {
        match self {
            Self::Place(_) => "Open this Yoru link",
            Self::Show(Site::AniList, _) => "Open this AniList link",
            Self::Show(Site::MyAnimeList, _) => "Open this MyAnimeList link",
            Self::Room(_) => "Join this watch-together room",
            Self::Magnet(_) => "Choose an episode for this magnet",
            _ => "",
        }
    }

    pub fn problem(&self) -> &'static str {
        match self {
            Self::BadMagnet => {
                "Yoru can't read that magnet link. Copy the whole link and paste it again, or choose another release."
            }
            Self::Torrent => "Yoru can't open torrent files. Copy the magnet link and paste that.",
            Self::Unknown => "Yoru can't open this link.",
            _ => "",
        }
    }
}

impl Magnet {
    pub fn read(link: &str) -> Option<Self> {
        let link = link.trim();
        if link.len() > LONGEST_MAGNET || !starts(link, "magnet:") || link.contains(char::is_control) {
            return None;
        }
        let (_, asked) = link.split_once('?')?;
        let pairs = || asked.split('&').filter_map(|pair| pair.split_once('=')).map(|(key, value)| (key, plain(value)));
        let hash =
            pairs().filter(|(key, _)| *key == "xt").find_map(|(_, value)| hash(value.strip_prefix("urn:btih:")?))?;
        let name = pairs().find(|(key, _)| *key == "dn").map_or(String::new(), |(_, value)| typed(&value));
        Some(Self { link: format!("magnet:?{}", asked.replace(' ', "%20")), hash, name })
    }
}

impl Door {
    pub fn read(text: &str) -> Option<Self> {
        let link = text.split_whitespace().find(|part| part.len() <= LONGEST && is_link(part))?;
        let (scheme, host) = origin(link)?;
        let (_, asked) = link.split_once('?').unwrap_or((link, ""));
        let asked = asked.split_once('#').map_or(asked, |(before, _)| before);
        Some(Self { base: format!("{scheme}://{host}"), token: Asked::read(asked).get("token").to_string() })
    }
}

impl Episodes {
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim().to_lowercase();
        let rest = EPISODE_WORDS.into_iter().find_map(|word| text.strip_prefix(word)).unwrap_or(&text);
        let rest = rest.trim_start_matches(['.', ' ', '#']).trim_end_matches(['話', ' ']);
        let (first, last) = [" to ", "-", "–", "…", ".."]
            .into_iter()
            .find_map(|between| rest.split_once(between))
            .map_or((rest, rest), |(first, last)| (first.trim(), last.trim()));
        let (first, last) = (number(first)?, number(last)?);
        (first <= last).then_some(Self { first, last })
    }

    pub fn after_name(text: &str) -> Option<(String, i64)> {
        let mut words: Vec<&str> = text.split_whitespace().collect();
        let last = words.pop()?.to_lowercase();
        let marked =
            ["ep", "e", "#"].into_iter().find_map(|mark| number(last.strip_prefix(mark)?.trim_start_matches('.')));
        let episode = marked.or_else(|| number(&last))?;
        let before = words.last()?.trim_end_matches('.').to_lowercase();
        if marked.is_none() {
            if NOT_EPISODES.contains(&before.as_str()) {
                return None;
            }
            if EPISODE_WORDS.contains(&before.as_str()) {
                words.pop();
            }
        }
        let name = words.join(" ").trim_end_matches([' ', '-', ':', ',', '·']).to_string();
        (!name.is_empty()).then(|| (typed(&name), episode))
    }
}

pub fn from_mal(found: Option<i64>, mal: i64) -> Place {
    Place::Show(found.filter(|id| *id != 0).unwrap_or(-mal))
}

fn at_home(link: &str, homes: &[&str]) -> Option<Meaning> {
    let own = if is_web(link) {
        let host = home_host(link)?;
        homes.iter().chain([&ALWAYS_HOME]).any(|home| home_host(home).as_ref() == Some(&host)).then_some(())?;
        link.splitn(4, '/').nth(3).map_or("/".into(), |rest| format!("/{rest}"))
    } else {
        format!("/{}", link.split_once(':')?.1.trim_start_matches('/'))
    };
    let (page, asked) = own.split_once('?').unwrap_or((&own, ""));
    if !asked.is_empty() && page.trim_end_matches('/').eq_ignore_ascii_case("/open") {
        return Some(shared(&Asked::read(asked)));
    }
    Some(Place::read(&own).map_or(Meaning::Unknown, |place| match place {
        Place::Watch(watch) if watch.room.is_some() => watch.room.map_or(Meaning::Unknown, Meaning::Room),
        place => Meaning::Place(place),
    }))
}

fn shared(asked: &Asked) -> Meaning {
    let text = ["url", "text", "title"].map(|key| asked.get(key)).join(" ");
    let opens = |part: &str| path(part).trim_end_matches('/').to_ascii_lowercase().ends_with("/open");
    let nested = text.split_whitespace().any(|part| is_link(part) && part.contains('?') && opens(part));
    if nested { Meaning::Unknown } else { Meaning::read(&text, &[]) }
}

fn show(text: &str) -> Option<(Site, i64)> {
    let low = text.to_ascii_lowercase();
    SITES.into_iter().find_map(|(host, site)| {
        let mark = format!("{host}/anime/");
        low.match_indices(&mark).find_map(|(at, _)| {
            let before = low[..at].strip_suffix("www.").unwrap_or(&low[..at]);
            let apart = before.is_empty() || before.ends_with(|c: char| c == '/' || c.is_whitespace());
            let rest = &low[at + mark.len()..];
            let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            let id = rest[..digits].parse::<i32>().ok().filter(|id| *id > 0)?;
            apart.then_some((site, i64::from(id)))
        })
    })
}

fn origin(link: &str) -> Option<(String, String)> {
    let (scheme, rest) = link.split_once("://")?;
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let host = rest[..end].to_ascii_lowercase();
    let clean = !host.is_empty() && !host.contains('@') && !host.contains(char::is_whitespace);
    (clean && is_web(link)).then(|| (scheme.to_ascii_lowercase(), host))
}

fn home_host(link: &str) -> Option<String> {
    let (_, host) = origin(link)?;
    let port = OWN_HOSTS.into_iter().find_map(|own| host.strip_prefix(own)).filter(|port| port.starts_with(':'));
    Some(port.map_or(host.clone(), |port| format!("localhost{port}")))
}

fn path(link: &str) -> &str {
    link.find(['?', '#']).map_or(link, |end| &link[..end])
}

fn is_web(part: &str) -> bool {
    starts(part, "https://") || starts(part, "http://")
}

fn is_link(part: &str) -> bool {
    is_web(part) || starts(part, "yoru:/")
}

fn starts(text: &str, with: &str) -> bool {
    text.as_bytes().get(..with.len()).is_some_and(|start| start.eq_ignore_ascii_case(with.as_bytes()))
}

fn number(text: &str) -> Option<i64> {
    let fits = !text.is_empty() && text.len() <= MOST_DIGITS && text.bytes().all(|b| b.is_ascii_digit());
    if fits { text.parse().ok().filter(|n| *n > 0) } else { None }
}

fn hash(text: &str) -> Option<String> {
    match text.len() {
        40 => text.bytes().all(|b| b.is_ascii_hexdigit()).then(|| text.to_ascii_lowercase()),
        32 => from_base32(text),
        _ => None,
    }
}

fn from_base32(text: &str) -> Option<String> {
    let mut out = String::with_capacity(40);
    for group in text.as_bytes().chunks(8) {
        let mut bits = 0u64;
        for byte in group {
            let five = match byte.to_ascii_uppercase() {
                byte @ b'A'..=b'Z' => byte - b'A',
                b'2'..=b'7' => byte - b'2' + 26,
                _ => return None,
            };
            bits = bits << 5 | u64::from(five);
        }
        out.push_str(&format!("{bits:010x}"));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::places::{Settings, Tab, Watch};

    const HOMES: [&str; 2] = ["http://127.0.0.1:4321", "https://home.duckdns.org"];
    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";
    const ROOM: &str = "https://a-b.trycloudflare.com/together/abc123?k=Zz_-9";

    fn read(text: &str) -> Meaning {
        Meaning::read(text, &HOMES)
    }

    fn room() -> Meaning {
        RoomLink::read(ROOM).map_or(Meaning::Nothing, Meaning::Room)
    }

    #[test]
    fn show_links_open_the_show() {
        for (text, site, id) in [
            ("https://anilist.co/anime/154587/Sousou-no-Frieren/", Site::AniList, 154587),
            ("anilist.co/anime/21", Site::AniList, 21),
            ("HTTPS://WWW.AniList.co/anime/21", Site::AniList, 21),
            ("look at this https://myanimelist.net/anime/21/One_Piece?q=x !", Site::MyAnimeList, 21),
            ("www.myanimelist.net/anime/5114", Site::MyAnimeList, 5114),
        ] {
            assert_eq!(read(text), Meaning::Show(site, id), "{text}");
        }
        for text in [
            "https://notanilist.co/anime/21",
            "https://anilist.co/manga/21",
            "https://anilist.co/anime/",
            "https://anilist.co/anime/0",
            "https://anilist.co/anime/99999999999",
        ] {
            assert_eq!(read(text), Meaning::Unknown, "{text}");
        }
        assert_eq!(from_mal(Some(21), 5), Place::Show(21));
        assert_eq!(from_mal(None, 5), Place::Show(-5));
    }

    #[test]
    fn room_links_join_from_anywhere() {
        assert_eq!(read(ROOM), room());
        assert_eq!(read(&format!("Join me: {ROOM} at 8")), room());
        let coded = crate::server::escaped(ROOM);
        assert_eq!(read(&format!("http://localhost:4321/open?url={coded}")), room());
        assert_eq!(read(&format!("yoru://open?url={coded}")), room());
        assert_eq!(read(&format!("yoru://watch/21/5?together={coded}")), room());
        assert_eq!(read("https://a.trycloudflare.com/together/abc123"), Meaning::Unknown);
    }

    #[test]
    fn yoru_addresses_open_their_page() {
        let watch = Meaning::Place(Place::Watch(Watch::new(21, 1050)));
        for text in [
            "http://127.0.0.1:4321/watch/21/1050",
            "http://[::1]:4321/watch/21/1050",
            "http://localhost:4321/watch/21/1050",
            "https://HOME.duckdns.org/watch/21/1050?token=secret",
            "yoru://watch/21/1050",
        ] {
            assert_eq!(read(text), watch, "{text}");
        }
        assert_eq!(read("http://127.0.0.1:4321"), Meaning::Place(Place::Home));
        let about = Meaning::Place(Place::Settings(Settings::on(Tab::About)));
        assert_eq!(read("yoru://settings?tab=About"), about);
        assert_eq!(read("yoru://open?url=https%3A%2F%2Fanilist.co%2Fanime%2F21"), Meaning::Show(Site::AniList, 21));
        for open in ["yoru://open/", "YORU://Open", "http://localhost:4321/open/"] {
            let shared = read(&format!("{open}?url=https%3A%2F%2Fanilist.co%2Fanime%2F21"));
            assert_eq!(shared, Meaning::Show(Site::AniList, 21), "{open}");
        }
        assert_eq!(read("yoru://open?title=one%20piece"), Meaning::Search("one piece".into()));
        assert_eq!(read("yoru://open?url=yoru://open?url=yoru://open"), Meaning::Unknown);
        assert_eq!(read("yoru://open?url=yoru://Open/?url=yoru://open"), Meaning::Unknown);
        for text in [
            "https://other.example/watch/21/1050",
            "https://home.duckdns.org.evil.example/anime/21",
            "https://home.duckdns.org@evil.example/anime/21",
            "https://localhost.evil.example/anime/21",
            "http://localhost:3000/anime/21",
            "http://127.0.0.1:4321/nothing",
            "yoru://exit",
        ] {
            assert_eq!(read(text), Meaning::Unknown, "{text}");
        }
    }

    #[test]
    fn magnets_are_checked_before_they_are_sent() {
        let link = format!("magnet:?xt=urn:btih:{HASH}&dn=%5BGroup%5D+Show+-+05&tr=udp%3A%2F%2Ft.example%3A80");
        let magnet = Magnet { link: link.clone(), hash: HASH.into(), name: "[Group] Show - 05".into() };
        assert_eq!(read(&link), Meaning::Magnet(magnet.clone()));
        assert_eq!(read(&format!("  here {link}\n")), Meaning::Magnet(magnet.clone()));
        assert_eq!(read(&link.replacen("magnet", "MAGNET", 1)), Meaning::Magnet(magnet));
        let short = Magnet::read("magnet:?xt=urn:btih:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH");
        assert_eq!(short.map(|magnet| magnet.hash).as_deref(), Some(HASH));
        let low = Magnet::read("magnet:?xt=urn:btih:aerukz4jvpg66ajdivtytk6n54asgrlh");
        assert_eq!(low.map(|magnet| magnet.hash).as_deref(), Some(HASH));
        let spaced = format!("magnet:?dn=[Group] Show - 05&xt=urn:btih:{HASH}&tr=udp://t.example:80");
        let magnet = Magnet { link: spaced.replace(' ', "%20"), hash: HASH.into(), name: "[Group] Show - 05".into() };
        assert_eq!(read(&format!("{spaced}\nmore words")), Meaning::Magnet(magnet));
        for text in [
            "magnet:",
            "magnet:?xt=urn:btih:12345",
            "magnet:?xt=urn:btmh:1220caf1e1c30e81cb361b9ee167c4aa64228a7fa4fa9f6105232b28ad099f3a302e",
            "magnet:?dn=nothing",
        ] {
            assert_eq!(read(text), Meaning::BadMagnet, "{text}");
        }
        let trackers = "&tr=udp%3A%2F%2Ftracker.example%3A80".repeat(200);
        assert!(matches!(read(&format!("magnet:?xt=urn:btih:{HASH}{trackers}")), Meaning::Magnet(_)));
        assert_eq!(read(&format!("magnet:?xt=urn:btih:{HASH}{}", trackers.repeat(20))), Meaning::BadMagnet);
        assert_eq!(read("https://nyaa.example/download/1.torrent"), Meaning::Torrent);
        assert_eq!(read("https://nyaa.example/view/1"), Meaning::Unknown);
    }

    #[test]
    fn everything_else_is_a_search() {
        assert_eq!(read("  \n "), Meaning::Nothing);
        for (text, words) in [
            (" frieren ", "frieren"),
            ("86", "86"),
            ("Re:Zero", "Re:Zero"),
            ("Fate/stay night", "Fate/stay night"),
            ("http", "http"),
            ("Frieren https://example.com/x", "Frieren"),
            ("two\nlines", "two lines"),
        ] {
            assert_eq!(read(text), Meaning::Search(words.into()), "{text}");
        }
        let Meaning::Search(words) = read(&"長い".repeat(9000)) else { panic!() };
        assert_eq!(words.chars().count(), 200);
    }

    #[test]
    fn every_meaning_has_words_or_needs_none() {
        for text in [ROOM, "anilist.co/anime/1", "myanimelist.net/anime/1", "yoru://", "magnet:", "http://x.y/"] {
            let meaning = read(text);
            assert_ne!(meaning.offer().is_empty(), meaning.problem().is_empty(), "{text}");
        }
        assert_eq!((read("a").offer(), read("a").problem()), ("", ""));
    }

    #[test]
    fn the_link_of_another_yoru_gives_its_door() {
        let door = |text| Door::read(text).map(|door| (door.base, door.token));
        let pair = |base: &str, token: &str| Some((base.to_string(), token.to_string()));
        assert_eq!(door("http://192.168.1.5:4321/?token=ab%2Bc"), pair("http://192.168.1.5:4321", "ab+c"));
        assert_eq!(door("on my pc: https://Home.duckdns.org"), pair("https://home.duckdns.org", ""));
        assert_eq!(door("http://[::1]:4321/library?q=a&token=t#x"), pair("http://[::1]:4321", "t"));
        assert_eq!(door("home.duckdns.org"), None);
        assert_eq!(door("ftp://x"), None);
        assert_eq!(door("https://"), None);
    }

    #[test]
    fn episode_numbers_and_ranges() {
        let span = |text| Episodes::read(text).map(|e| (e.first, e.last));
        for text in ["12", " 12 ", "ep 12", "Ep12", "ep. 12", "episode 12", "E12", "#12", "第12話"] {
            assert_eq!(span(text), Some((12, 12)), "{text}");
        }
        for text in ["12-24", "12 - 24", "12–24", "12 to 24", "ep 12-24", "episodes 12 to 24", "12..24"] {
            assert_eq!(span(text), Some((12, 24)), "{text}");
        }
        for text in ["", "0", "24-12", "12-", "-12", "1.5", "12345", "ep", "e", "86 eighty six", "one", "episode"] {
            assert_eq!(span(text), None, "{text}");
        }
    }

    #[test]
    fn a_name_and_a_number() {
        let split = |text| Episodes::after_name(text);
        let hit = |name: &str, n| Some((name.to_string(), n));
        assert_eq!(split("one piece 1050"), hit("one piece", 1050));
        assert_eq!(split("Frieren ep 12"), hit("Frieren", 12));
        assert_eq!(split("Frieren - e12"), hit("Frieren", 12));
        assert_eq!(split("Frieren episode 12"), hit("Frieren", 12));
        assert_eq!(split("Frieren season 2 ep12"), hit("Frieren season 2", 12));
        assert_eq!(split("mob psycho 100 3"), hit("mob psycho 100", 3));
        for text in ["12", "ep 12", "Frieren season 2", "Overlord part 2", "Frieren", "", "Steins;Gate 0", "e12"] {
            assert_eq!(split(text), None, "{text}");
        }
    }
}
