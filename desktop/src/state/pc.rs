use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::server::Place;

const USUAL_PORT: u16 = 4321;
const LONGEST: usize = 300;

static NOW: OnceLock<Option<Pc>> = OnceLock::new();

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pc {
    pub base: String,
    pub token: String,
    pub device: String,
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

    #[test]
    fn a_kept_pc_comes_back_and_a_broken_one_does_not() {
        let folder = std::env::temp_dir().join(format!("yoru-pc-{}", std::process::id()));
        let file = folder.join("pc.json");
        let pc = Pc { base: "http://192.168.1.20:4321".into(), token: "a".into(), device: "b".into() };
        write(&file, &pc).unwrap();
        assert!(read(&file).as_ref() == Some(&pc));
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
