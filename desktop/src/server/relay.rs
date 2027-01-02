use std::io::{self, BufRead as _, BufReader, Read, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use super::{Client, new_device};

const LONGEST_HEAD: u64 = 16 << 10;
const HEAD_WAIT: Duration = Duration::from_secs(10);
const PIECE: usize = 128 << 10;
const NEEDED: bool = cfg!(any(target_os = "android", target_os = "linux"));
const PASSED_ON: [&str; 5] = ["content-type", "content-length", "content-range", "accept-ranges", "last-modified"];

static PORT: OnceLock<Option<u16>> = OnceLock::new();
static ROADS: Mutex<Vec<(String, Client)>> = Mutex::new(Vec::new());

fn port() -> Option<u16> {
    *PORT.get_or_init(|| {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0));
        let started = listener.and_then(|listener| {
            let port = listener.local_addr()?.port();
            std::thread::Builder::new().name("relay".into()).spawn(move || serve(&listener))?;
            Ok(port)
        });
        started.inspect_err(|error| eprintln!("no relay for a secure address: {error}")).ok()
    })
}

fn serve(listener: &TcpListener) {
    for line in listener.incoming().flatten() {
        let passing = move || {
            if let Err(error) = pass(line)
                && !matches!(error.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset)
            {
                eprintln!("the relay: {error}");
            }
        };
        if let Err(error) = std::thread::Builder::new().name("relay line".into()).spawn(passing) {
            eprintln!("no thread for the relay: {error}");
        }
    }
}

fn road(yoru: &Client) -> String {
    let mut roads = ROADS.lock().unwrap_or_else(PoisonError::into_inner);
    let same = |own: &Client| own.place().base == yoru.place().base && own.place().headers() == yoru.place().headers();
    if let Some((secret, _)) = roads.iter().find(|(_, own)| same(own)) {
        return secret.clone();
    }
    let secret = new_device();
    roads.push((secret.clone(), yoru.patient()));
    secret
}

fn client(secret: &str) -> Option<Client> {
    let roads = ROADS.lock().unwrap_or_else(PoisonError::into_inner);
    roads.iter().find(|(own, _)| own == secret).map(|(_, yoru)| yoru.clone())
}

fn relayed(yoru: &Client, url: &str) -> Option<String> {
    let rest = url.strip_prefix(&yoru.place().base).filter(|rest| rest.starts_with('/'))?;
    Some(format!("http://127.0.0.1:{}/{}{rest}", port()?, road(yoru)))
}

pub fn through(yoru: &Client, url: String, headers: String) -> (String, String) {
    if !NEEDED || !url.starts_with("https://") {
        return (url, headers);
    }
    match relayed(yoru, &url) {
        Some(near) => (near, String::new()),
        None => (url, headers),
    }
}

fn asked(line: &TcpStream) -> io::Result<(String, Option<String>)> {
    line.set_read_timeout(Some(HEAD_WAIT))?;
    let mut lines = BufReader::new(line.take(LONGEST_HEAD)).lines();
    let first = lines.next().ok_or(io::ErrorKind::UnexpectedEof)??;
    let path = first.strip_prefix("GET ").and_then(|rest| rest.split(' ').next()).unwrap_or_default().to_string();
    let mut range = None;
    for line in lines {
        let line = line?;
        if line.is_empty() {
            return Ok((path, range));
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("range")
        {
            range = Some(value.trim().to_string());
        }
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

fn told(line: &mut TcpStream, status: u16) -> io::Result<()> {
    write!(line, "HTTP/1.1 {status} No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

fn pass(mut line: TcpStream) -> io::Result<()> {
    let (path, range) = asked(&line)?;
    let parts = path.strip_prefix('/').and_then(|path| path.split_once('/'));
    let Some((yoru, rest)) = parts.and_then(|(secret, rest)| Some((client(secret)?, rest))) else {
        return told(&mut line, 404);
    };
    let Ok(answer) = yoru.fetch(&format!("/{rest}"), range.as_deref()) else { return told(&mut line, 502) };
    let (head, body) = answer.into_parts();
    write!(line, "HTTP/1.1 {} Yoru\r\nConnection: close\r\n", head.status.as_u16())?;
    for name in PASSED_ON {
        if let Some(value) = head.headers.get(name) {
            line.write_all(&[name.as_bytes(), b": ", value.as_bytes(), b"\r\n"].concat())?;
        }
    }
    line.write_all(b"\r\n")?;
    let (mut body, mut piece) = (body.into_reader(), vec![0; PIECE]);
    loop {
        match body.read(&mut piece)? {
            0 => return Ok(()),
            got => line.write_all(&piece[..got])?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Fake, reply};
    use super::super::{Client, Place};
    use super::*;

    fn get(url: &str, range: &str) -> (u16, String) {
        let client = Client::new(Place::at(url));
        let answer = client.fetch("", Some(range).filter(|range| !range.is_empty())).unwrap();
        (answer.status().as_u16(), answer.into_body().read_to_string().unwrap())
    }

    #[test]
    fn the_relay_passes_a_part_on_with_the_key_and_nothing_else() {
        let fake = Fake::start(|_, _, line| reply(line, 206, "Content-Range: bytes 5-9/10\r\n", "56789"));
        let yoru = Client::new(Place::paired(&fake.base, "key", "device"));
        let near = relayed(&yoru, &format!("{}/api/film?x=1", fake.base)).unwrap();
        assert_eq!(get(&near, "bytes=5-"), (206, "56789".into()));
        let asked = fake.asked()[0].to_lowercase();
        assert!(asked.starts_with("get /api/film?x=1 ") && asked.contains("range: bytes=5-"));
        assert!(asked.contains("authorization: bearer key") && asked.contains("yoru_device=device"));
        assert_eq!(relayed(&yoru, &format!("{}/api/film?x=1", fake.base)).unwrap(), near);
        assert_eq!(relayed(&yoru, "https://elsewhere.example/film"), None);
        let (start, _) = near.split_once("/api").unwrap();
        let (house, secret) = start.rsplit_once('/').unwrap();
        assert_eq!(get(&format!("{house}/{}/api/film", "0".repeat(secret.len())), "").0, 404);
        assert_eq!(fake.asked().len(), 1);
    }

    #[test]
    fn only_a_phone_or_linux_with_a_secure_address_takes_the_relay() {
        let yoru = Client::new(Place::at("https://yoru.example"));
        let given = || ("https://yoru.example/api/film".to_string(), "Cookie: x\r\n".to_string());
        let (url, headers) = given();
        assert_eq!(through(&yoru, url, headers) == given(), !NEEDED);
    }
}
