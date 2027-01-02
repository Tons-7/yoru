use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::server::Place;

const USUAL_PORT: u16 = 4321;
const LONGEST: usize = 300;

static NOW: OnceLock<Option<Pc>> = OnceLock::new();
static REFUSED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pc {
    pub base: String,
    pub token: String,
    pub device: String,
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    Empty,
    Secure,
    Unclear,
}

impl Wrong {
    pub fn words(self) -> &'static str {
        match self {
            Self::Empty => "Type the address first.",
            Self::Secure => "Use the PC's address on your Wi-Fi, like 192.168.1.20.",
            Self::Unclear => "That isn't an address. It looks like 192.168.1.20.",
        }
    }
}

impl Pc {
    pub fn place(&self) -> Place {
        Place::paired(&self.base, &self.token, &self.device)
    }

    pub fn name(&self) -> &str {
        self.base.trim_start_matches("http://")
    }

    fn whole(&self) -> bool {
        address(&self.base).as_ref() == Ok(&self.base) && !self.token.is_empty() && !self.device.is_empty()
    }
}

pub fn address(typed: &str) -> Result<String, Wrong> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(Wrong::Empty);
    }
    let small = typed.to_ascii_lowercase();
    if small.starts_with("https://") {
        return Err(Wrong::Secure);
    }
    let rest = small.strip_prefix("http://").unwrap_or(&small);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) if !port.ends_with(']') => (name, port.parse::<u16>().map_err(|_| Wrong::Unclear)?),
        _ => (host, USUAL_PORT),
    };
    let inside = name.strip_prefix('[').and_then(|name| name.strip_suffix(']'));
    let fine = match inside {
        Some(number) => number.parse::<std::net::Ipv6Addr>().is_ok(),
        None => {
            let known = |letter: char| letter.is_ascii_alphanumeric() || letter == '-' || letter == '.';
            !name.is_empty() && name.chars().all(known) && !name.starts_with(['.', '-']) && !name.contains("..")
        }
    };
    if fine && port > 0 && typed.len() <= LONGEST { Ok(format!("http://{name}:{port}")) } else { Err(Wrong::Unclear) }
}

#[derive(Clone, PartialEq)]
pub struct Invite {
    pub base: String,
    pub key: String,
}

impl Invite {
    pub fn name(&self) -> &str {
        self.base.trim_start_matches("http://")
    }
}

pub fn scanned(link: &str) -> Option<&str> {
    let (scheme, rest) = link.trim().split_once("://")?;
    let (place, query) = rest.split_once('?').unwrap_or((rest, ""));
    let ours = scheme.eq_ignore_ascii_case("yoru") && place.trim_end_matches('/').eq_ignore_ascii_case("connect");
    ours.then_some(query)
}

pub fn invite(query: &str) -> Option<Invite> {
    let part = |name: &str| {
        let found = query.split('&').find_map(|part| part.split_once('=').filter(|(key, _)| *key == name));
        found.map(|(_, text)| super::places::plain(text)).unwrap_or_default()
    };
    let base = address(&part("pc")).ok().filter(|base| at_home(base))?;
    let key = part("key");
    let fits = key.len() <= LONGEST && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    Some(Invite { base, key: if fits { key } else { String::new() } })
}

fn at_home(base: &str) -> bool {
    let host = base.trim_start_matches("http://").rsplit_once(':').map_or("", |(host, _)| host);
    if let Ok(number) = host.parse::<std::net::Ipv4Addr>() {
        let [first, second, ..] = number.octets();
        return number.is_private() || number.is_link_local() || first == 100 && (64..128).contains(&second);
    }
    if let Some(number) = host.strip_prefix('[').and_then(|host| host.strip_suffix(']')) {
        let number = number.parse::<std::net::Ipv6Addr>();
        return number.is_ok_and(|number| number.is_unique_local() || number.is_unicast_link_local());
    }
    let named = host != "localhost" && host.bytes().any(|b| b.is_ascii_alphabetic());
    named && (!host.contains('.') || [".local", ".lan", ".home.arpa"].iter().any(|end| host.ends_with(end)))
}

fn file() -> Option<PathBuf> {
    super::folder("pc.json")
}

fn read(file: &Path) -> Option<Pc> {
    let pc: Pc = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    pc.whole().then_some(pc)
}

fn write(file: &Path, pc: &Pc) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let part = file.with_extension("part");
    std::fs::write(&part, serde_json::to_vec(pc)?)?;
    std::fs::rename(&part, file)
}

pub fn begin() -> Option<&'static Pc> {
    NOW.get_or_init(|| read(&file()?)).as_ref()
}

pub fn now() -> Option<&'static Pc> {
    NOW.get()?.as_ref()
}

pub fn keep(pc: &Pc) -> std::io::Result<()> {
    write(&file().ok_or(std::io::ErrorKind::NotFound)?, pc)
}

fn with_id(kept: Pc, now: &Pc, id: &str) -> Option<Pc> {
    let same = (&kept.base, &kept.token) == (&now.base, &now.token);
    (same && kept.id != id).then(|| Pc { id: id.into(), ..kept })
}

pub fn learned(id: &str) -> std::io::Result<()> {
    let (Some(file), Some(now)) = (file(), now()) else { return Ok(()) };
    read(&file).and_then(|kept| with_id(kept, now, id)).map_or(Ok(()), |pc| write(&file, &pc))
}

pub fn set_refused(refused: bool) {
    REFUSED.store(refused, Ordering::Relaxed);
}

pub fn refused() -> bool {
    REFUSED.load(Ordering::Relaxed)
}

pub fn forget() -> std::io::Result<()> {
    match std::fs::remove_file(file().ok_or(std::io::ErrorKind::NotFound)?) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_read_the_way_people_type_it() {
        for typed in [
            "192.168.1.20",
            " 192.168.1.20:4321 ",
            "http://192.168.1.20",
            "HTTP://192.168.1.20:4321/",
            "http://192.168.1.20:4321/?token=abc",
        ] {
            assert_eq!(address(typed).as_deref(), Ok("http://192.168.1.20:4321"), "{typed}");
        }
        assert_eq!(address("My-PC.local:4400").as_deref(), Ok("http://my-pc.local:4400"));
        assert_eq!(address("[fe80::1]").as_deref(), Ok("http://[fe80::1]:4321"));
        assert_eq!(address("[fe80::1]:80").as_deref(), Ok("http://[fe80::1]:80"));
    }

    #[test]
    fn what_is_no_address_is_refused() {
        assert_eq!(address("  "), Err(Wrong::Empty));
        assert_eq!(address("https://yoru.duckdns.org"), Err(Wrong::Secure));
        for typed in
            ["my pc", "a@b", "192.168.1.20:99999", "192.168.1.20:0", "http://", ":4321", "..", "[x]", "fe80::1"]
        {
            assert_eq!(address(typed), Err(Wrong::Unclear), "{typed}");
        }
    }

    fn invited(link: &str) -> Option<(String, String)> {
        scanned(link).and_then(invite).map(|invite| (invite.base, invite.key))
    }

    #[test]
    fn a_scanned_link_names_the_pc_and_its_key() {
        let whole = |base: &str, key: &str| Some((base.to_string(), key.to_string()));
        for link in
            ["yoru://connect?pc=192.168.1.20%3A4430&key=aB3-_x", " YORU://Connect/?key=aB3-_x&pc=192.168.1.20:4430 "]
        {
            assert_eq!(invited(link), whole("http://192.168.1.20:4430", "aB3-_x"), "{link}");
        }
        assert_eq!(invited("yoru://connect?pc=10.0.0.5%3A80"), whole("http://10.0.0.5:80", ""));
        assert_eq!(invited("yoru://connect?pc=my-pc.local&key=a%20b"), whole("http://my-pc.local:4321", ""));
        assert_eq!(invited("yoru://connect?pc=%5Bfd00%3A%3A1%5D%3A4321"), whole("http://[fd00::1]:4321", ""));
        for other in ["yoru://anime/21", "https://connect?pc=10.0.0.5", "yoru:/connect?pc=10.0.0.5", ""] {
            assert!(scanned(other).is_none(), "{other}");
        }
    }

    #[test]
    fn a_link_only_leads_to_a_pc_at_home() {
        for pc in [
            "",
            "8.8.8.8",
            "127.0.0.1:4321",
            "localhost",
            "localhost.evil.example",
            "evil.example:4321",
            "192.168.1.20.evil.example",
            "2130706433",
            "https%3A%2F%2F192.168.1.20",
            "192.168.1.20%40evil.example",
            "%5B%3A%3A1%5D",
            "%5B2001%3Adb8%3A%3A1%5D",
        ] {
            assert_eq!(invited(&format!("yoru://connect?pc={pc}&key=a")), None, "{pc}");
        }
        for pc in ["100.64.0.9", "172.16.3.4:4321", "169.254.3.4", "desktop", "pc.lan"] {
            assert!(invited(&format!("yoru://connect?pc={pc}")).is_some(), "{pc}");
        }
    }

    #[test]
    fn a_kept_pc_comes_back_and_a_broken_one_does_not() {
        let folder = std::env::temp_dir().join(format!("yoru-pc-{}", std::process::id()));
        let file = folder.join("pc.json");
        let old = r#"{"base":"http://192.168.1.20:4321","token":"a","device":"b"}"#;
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&file, old).unwrap();
        let first = read(&file).unwrap();
        let pc = with_id(first.clone(), &first, "key").unwrap();
        write(&file, &pc).unwrap();
        assert!(read(&file).as_ref() == Some(&pc) && pc.id == "key" && first.id.is_empty());
        assert!(with_id(pc.clone(), &first, "key").is_none());
        assert!(with_id(Pc { token: "c".into(), ..pc.clone() }, &first, "new").is_none());
        for broken in [
            Pc { token: String::new(), ..pc.clone() },
            Pc { device: String::new(), ..pc.clone() },
            Pc { base: "http://192.168.1.20:4321/x".into(), ..pc.clone() },
        ] {
            write(&file, &broken).unwrap();
            assert!(read(&file).is_none());
        }
        std::fs::write(&file, "{").unwrap();
        assert!(read(&file).is_none());
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(read(&file).is_none());
    }
}
