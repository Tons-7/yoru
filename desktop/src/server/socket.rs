use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ureq::Error;
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::time;
use ureq::unversioned::transport::{ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport};

use super::{Fault, Reply, Trouble, owner, settings_for};

const LARGEST: usize = 4 << 20;
const LARGEST_HEAD: usize = 32 << 10;
const OPEN_WAIT: Duration = Duration::from_secs(10);
const WRITE_WAIT: Duration = Duration::from_secs(10);

const MORE: u8 = 0;
const TEXT: u8 = 1;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

type Line = Box<dyn Transport>;

#[derive(Clone, Debug, Default)]
struct Caught(Arc<Mutex<Option<Line>>>);

#[derive(Debug)]
struct Catch {
    inner: DefaultConnector,
    caught: Caught,
}

impl Connector for Catch {
    type Out = Line;

    fn connect(&self, details: &ConnectionDetails, chained: Option<()>) -> Result<Option<Line>, Error> {
        let line = self.inner.connect(details, chained)?;
        if let Ok(mut place) = self.caught.0.lock() {
            *place = line;
        }
        Err(Error::ConnectionFailed)
    }
}

impl Caught {
    fn take(&self) -> Option<Line> {
        self.0.lock().ok().and_then(|mut place| place.take())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Heard {
    Text(String),
    Nothing,
    Closed,
}

pub struct Socket {
    line: Line,
    held: Vec<u8>,
    parts: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
struct Frame {
    last: bool,
    kind: u8,
    body: Vec<u8>,
}

fn wait(time: Duration) -> NextTimeout {
    let after = time::Duration::from_millis(time.as_millis().max(1) as u64);
    NextTimeout { after, reason: ureq::Timeout::Global, ..NextTimeout::default() }
}

fn ran_out(err: &Error) -> bool {
    match err {
        Error::Timeout(_) => true,
        Error::Io(err) => matches!(err.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock),
        _ => false,
    }
}

fn lost(err: &Error) -> Fault {
    Fault::unreachable(&err.to_string())
}

fn four() -> [u8; 4] {
    use std::hash::{BuildHasher, RandomState};
    let [a, b, c, d, ..] = RandomState::new().hash_one(0u8).to_le_bytes();
    [a, b, c, d]
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let whole = three.iter().fold(0u32, |sum, byte| sum << 8 | u32::from(*byte)) << (8 * (3 - three.len()));
        for place in 0..4 {
            let letter = LETTERS[(whole >> (18 - 6 * place) & 63) as usize];
            out.push(if place <= three.len() { letter as char } else { '=' });
        }
    }
    out
}

fn packed(kind: u8, body: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut out = vec![0x80 | kind];
    match body.len() {
        n @ 0..=125 => out.push(0x80 | n as u8),
        n @ 126..=0xFFFF => {
            out.push(0x80 | 126);
            out.extend((n as u16).to_be_bytes());
        }
        n => {
            out.push(0x80 | 127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    out.extend(mask);
    out.extend(body.iter().zip(mask.iter().cycle()).map(|(byte, m)| byte ^ m));
    out
}

fn size_of(held: &[u8]) -> Option<(usize, usize)> {
    let short = usize::from(held.get(1)? & 0x7F);
    match short {
        126 => Some((4, usize::from(u16::from_be_bytes(held.get(2..4)?.try_into().ok()?)))),
        127 => {
            let size = u64::from_be_bytes(held.get(2..10)?.try_into().ok()?);
            Some((10, usize::try_from(size).unwrap_or(usize::MAX)))
        }
        short => Some((2, short)),
    }
}

fn next_frame(held: &mut Vec<u8>) -> Result<Option<Frame>, Fault> {
    let Some((mut head, size)) = size_of(held) else { return Ok(None) };
    if size > LARGEST {
        return Err(Fault::cut("a message was too large"));
    }
    let masked = held[1] & 0x80 != 0;
    let mask = if masked { held.get(head..head + 4).map(<[u8]>::to_vec) } else { Some(Vec::new()) };
    let Some(mask) = mask else { return Ok(None) };
    head += mask.len();
    if held.len() < head + size {
        return Ok(None);
    }
    let mut body = held[head..head + size].to_vec();
    if masked {
        body.iter_mut().zip(mask.iter().cycle()).for_each(|(byte, m)| *byte ^= m);
    }
    let frame = Frame { last: held[0] & 0x80 != 0, kind: held[0] & 0x0F, body };
    held.drain(..head + size);
    Ok(Some(frame))
}

fn place_of(link: &str) -> (&str, &str) {
    let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
    match rest.find('/') {
        Some(at) => rest.split_at(at),
        None => (rest, "/"),
    }
}

fn line_to(link: &str) -> Reply<Line> {
    let caught = Caught::default();
    let catch = Catch { inner: DefaultConnector::default(), caught: caught.clone() };
    let agent = ureq::Agent::with_parts(settings_for(link), catch, DefaultResolver::default());
    let failed = agent.get(link).config().timeout_global(Some(OPEN_WAIT)).build().call();
    caught.take().ok_or_else(|| match failed {
        Err(err) => lost(&err),
        Ok(_) => Fault::unreachable("no connection"),
    })
}

impl Socket {
    pub fn open(link: &str) -> Reply<Self> {
        if owner::too_early(link) {
            return Err(Fault::unreachable("this phone's server is starting"));
        }
        let (host, path) = place_of(link);
        let mut key = Vec::new();
        (0..4).for_each(|_| key.extend(four()));
        let owner = owner::key_for(link).map(|key| format!("{}: {key}\r\n", owner::HEADER)).unwrap_or_default();
        let ask = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {}\r\n{owner}\r\n",
            base64(&key)
        );
        let mut socket = Self { line: line_to(link)?, held: Vec::new(), parts: Vec::new() };
        socket.write(ask.as_bytes())?;
        socket.greeted()?;
        Ok(socket)
    }

    fn greeted(&mut self) -> Reply<()> {
        let until = Instant::now() + OPEN_WAIT;
        let end = loop {
            if let Some(at) = self.held.windows(4).position(|four| four == b"\r\n\r\n") {
                break at + 4;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || self.held.len() > LARGEST_HEAD || !self.fill(left)? {
                return Err(Fault::unreachable("no answer to the live connection"));
            }
        };
        let head: Vec<u8> = self.held.drain(..end).collect();
        let head = String::from_utf8_lossy(&head);
        let status = head.split(' ').nth(1).and_then(|n| n.parse::<u16>().ok()).unwrap_or_default();
        if status == 101 {
            return Ok(());
        }
        let mut fault = Fault::answered(status, &[]);
        fault.cause = "the live connection was refused".into();
        Err(fault)
    }

    fn write(&mut self, bytes: &[u8]) -> Reply<()> {
        let mut rest = bytes;
        while !rest.is_empty() {
            let out = self.line.buffers().output();
            let size = rest.len().min(out.len());
            if size == 0 {
                return Err(Fault::unreachable("no room to send"));
            }
            out[..size].copy_from_slice(&rest[..size]);
            self.line.transmit_output(size, wait(WRITE_WAIT)).map_err(|err| lost(&err))?;
            rest = &rest[size..];
        }
        Ok(())
    }

    fn fill(&mut self, time: Duration) -> Reply<bool> {
        match self.line.maybe_await_input(wait(time)) {
            Ok(more) => {
                let got = self.line.buffers().input().to_vec();
                self.line.buffers().input_consume(got.len());
                self.held.extend(&got);
                Ok(more || !got.is_empty())
            }
            Err(err) if ran_out(&err) => Err(Fault::words(Trouble::Stopped, "")),
            Err(err) => Err(lost(&err)),
        }
    }

    pub fn say(&mut self, text: &str) -> Reply<()> {
        self.write(&packed(TEXT, text.as_bytes(), four()))
    }

    pub fn hear(&mut self, time: Duration) -> Reply<Heard> {
        let until = Instant::now() + time;
        loop {
            while let Some(frame) = next_frame(&mut self.held)? {
                if let Some(heard) = self.take(frame)? {
                    return Ok(heard);
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(Heard::Nothing);
            }
            match self.fill(left) {
                Ok(true) => {}
                Ok(false) => return Ok(Heard::Closed),
                Err(fault) if fault.trouble == Trouble::Stopped => return Ok(Heard::Nothing),
                Err(fault) => return Err(fault),
            }
        }
    }

    fn take(&mut self, frame: Frame) -> Reply<Option<Heard>> {
        match frame.kind {
            PING => self.write(&packed(PONG, &frame.body, four()))?,
            CLOSE => {
                let _ = self.write(&packed(CLOSE, &frame.body, four()));
                return Ok(Some(Heard::Closed));
            }
            TEXT | MORE => {
                if self.parts.len() + frame.body.len() > LARGEST {
                    return Err(Fault::cut("a message was too large"));
                }
                self.parts.extend(&frame.body);
                if frame.last {
                    let whole = std::mem::take(&mut self.parts);
                    return Ok(Some(Heard::Text(String::from_utf8_lossy(&whole).into_owned())));
                }
            }
            _ => {}
        }
        Ok(None)
    }

    pub fn close(mut self) {
        let _ = self.write(&packed(CLOSE, &1000u16.to_be_bytes(), four()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_survive_the_way_there_and_back() {
        for size in [0, 5, 125, 126, 70_000] {
            let body = vec![b'x'; size];
            let mut held = packed(TEXT, &body, [1, 2, 3, 4]);
            let end = held.pop();
            assert_eq!(next_frame(&mut held), Ok(None));
            held.extend(end);
            held.push(0x81);
            assert_eq!(next_frame(&mut held), Ok(Some(Frame { last: true, kind: TEXT, body })));
            assert_eq!(held, [0x81]);
        }
    }

    #[test]
    fn huge_frames_are_refused() {
        let mut held = vec![0x81, 127, 255, 255, 255, 255, 255, 255, 255, 255];
        assert!(next_frame(&mut held).is_err());
    }

    #[test]
    fn letters_match_the_standard() {
        assert_eq!(base64(b"the sample nonce"), "dGhlIHNhbXBsZSBub25jZQ==");
        assert_eq!(base64(b"abc"), "YWJj");
        assert_eq!(base64(b"ab"), "YWI=");
    }

    #[test]
    fn links_split_into_host_and_path() {
        assert_eq!(place_of("https://a.example/x?y=1"), ("a.example", "/x?y=1"));
        assert_eq!(place_of("http://127.0.0.1:9"), ("127.0.0.1:9", "/"));
    }
}
