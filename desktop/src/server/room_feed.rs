use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::room_board::{Event, News, Sample, Status};
use super::rooms::{Act, RoomLink, Seat};
use super::socket::{Heard, Socket};
use super::{Fault, Halt, Reply, Trouble, begun, new_device, now_millis};

const QUIET: Duration = Duration::from_secs(35);
const LOOK: Duration = Duration::from_millis(250);
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_PAUSE: Duration = Duration::from_secs(10);
const LOST: Duration = Duration::from_secs(2 * 60);
const GONE: Duration = Duration::from_secs(30 * 60);
const MISS_CAP: Duration = Duration::from_secs(60);
const SILENT_SOCKETS: u32 = 3;
const LEAVES_AGAIN: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(6), Duration::from_secs(20)];
const SAY_AGAIN: Duration = Duration::from_secs(2 * 60);

#[derive(Deserialize)]
struct Message {
    now: Option<i64>,
    #[serde(flatten)]
    event: Event,
}

pub struct Feed {
    halt: Arc<Halt>,
}

impl Feed {
    pub fn start(link: RoomLink, seat: Seat, tell: impl FnMut(News) + Send + 'static) -> Self {
        let halt = Arc::new(Halt::default());
        let follow = Follow::new(link, seat, halt.clone(), Box::new(tell));
        let _ = std::thread::Builder::new().name("room-feed".into()).spawn(move || follow.run());
        Self { halt }
    }

    pub fn stop(&self) {
        self.halt.now();
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Follow {
    link: RoomLink,
    seat: Seat,
    halt: Arc<Halt>,
    tell: Box<dyn FnMut(News) + Send>,
    status: Status,
    unreachable: bool,
    said: Option<i64>,
    pause: Duration,
    silent: u32,
    missing: Duration,
    missed: Instant,
}

impl Follow {
    fn new(link: RoomLink, seat: Seat, halt: Arc<Halt>, tell: Box<dyn FnMut(News) + Send>) -> Self {
        Self {
            link,
            seat,
            halt,
            tell,
            status: Status::Connecting,
            unreachable: false,
            said: None,
            pause: FIRST_PAUSE,
            silent: 0,
            missing: Duration::ZERO,
            missed: Instant::now(),
        }
    }

    fn run(mut self) {
        while !self.halt.halted() {
            let heard = self.listen();
            if self.halt.halted() || self.status == Status::Refused {
                return;
            }
            if !heard {
                self.silent += 1;
            }
            if !self.look() || self.halt.rest(self.pause) {
                return;
            }
            self.pause = (self.pause * 2).min(LONGEST_PAUSE);
        }
    }

    fn say(&mut self, news: News) {
        if !self.halt.halted() {
            (self.tell)(news);
        }
    }

    fn becomes(&mut self, status: Status) {
        if self.status != status {
            self.status = status;
            self.say(News::Status(status));
        }
    }

    fn reach(&mut self, on: bool) {
        self.missed = Instant::now();
        if on {
            self.missing = Duration::ZERO;
        }
        let lost = self.missing > LOST;
        if self.unreachable != lost {
            self.unreachable = lost;
            self.say(News::Unreachable(lost));
        }
    }

    fn listen(&mut self) -> bool {
        let Ok(mut socket) = Socket::open(&self.link.socket(&self.seat, self.said)) else { return false };
        let mut heard = false;
        let mut last = Instant::now();
        while !self.halt.halted() && last.elapsed() < QUIET {
            match socket.hear(LOOK) {
                Ok(Heard::Text(text)) => {
                    heard = true;
                    last = Instant::now();
                    self.silent = 0;
                    self.pause = FIRST_PAUSE;
                    self.reach(true);
                    let Ok(message) = super::read::<Message>(text.as_bytes()) else { continue };
                    if message.event == Event::Tick && socket.say("1").is_err() {
                        break;
                    }
                    self.pass_on(message);
                    if self.status == Status::Refused {
                        break;
                    }
                }
                Ok(Heard::Nothing) => {}
                Ok(Heard::Closed) | Err(_) => return heard,
            }
        }
        socket.close();
        heard
    }

    fn pass_on(&mut self, message: Message) {
        match &message.event {
            Event::Pending => self.status = Status::Pending,
            Event::Refused => self.status = Status::Refused,
            Event::Room(room) => {
                self.said.get_or_insert(room.said);
                self.status = Status::In;
            }
            Event::Chat(chat) | Event::React(chat) if self.said.is_some() && chat.id.is_some() => self.said = chat.id,
            _ => {}
        }
        let sample = message.now.map(|now| {
            let (wall, ran) = (now_millis(), begun().elapsed().as_millis() as i64);
            Sample { offset: now - wall, skew: wall - ran, ran }
        });
        self.say(News::Event(message.event, sample));
    }

    fn look(&mut self) -> bool {
        match self.link.room() {
            Ok(_) => {
                self.reach(true);
                if self.silent >= SILENT_SOCKETS {
                    self.becomes(Status::Unseated);
                    return false;
                }
            }
            Err(fault) => {
                self.missing += self.missed.elapsed().min(MISS_CAP);
                self.reach(false);
                if !lost_on_the_way(&fault) || self.missing >= GONE {
                    self.becomes(Status::Ended);
                    return false;
                }
                self.silent = 0;
            }
        }
        if self.status == Status::In {
            self.becomes(Status::Connecting);
        }
        true
    }
}

fn lost_on_the_way(fault: &Fault) -> bool {
    fault.nobody_there() || fault.trouble == Trouble::Cut
}

type Answered = Box<dyn FnOnce(Reply<()>) + Send>;

#[derive(Clone)]
pub struct Acts {
    queue: mpsc::Sender<(Act, Answered)>,
}

impl Acts {
    pub fn start(link: RoomLink, seat: Seat) -> Self {
        let (queue, asked) = mpsc::channel::<(Act, Answered)>();
        let send = move || {
            let mut unsure = Unsure::default();
            for (act, answered) in asked {
                let act = unsure.keyed(act);
                let mut reply = link.act(&seat, &act);
                for pause in LEAVES_AGAIN {
                    let lost = |fault: &Fault| fault.nobody_there() || fault.trouble == Trouble::Cut;
                    if act != Act::Leave || !reply.as_ref().is_err_and(lost) {
                        break;
                    }
                    std::thread::sleep(pause);
                    reply = link.act(&seat, &act);
                }
                unsure.learn(&act, reply.is_ok());
                answered(reply);
            }
        };
        let _ = std::thread::Builder::new().name("room-acts".into()).spawn(send);
        Self { queue }
    }

    #[cfg(test)]
    pub fn unanswered() -> Self {
        let (queue, asked) = mpsc::channel();
        std::mem::forget(asked);
        Self { queue }
    }

    pub fn act(&self, act: Act, answered: impl FnOnce(Reply<()>) + Send + 'static) {
        if let Err(mpsc::SendError((_, answered))) = self.queue.send((act, Box::new(answered))) {
            answered(Err(Fault::stopped()));
        }
    }

    pub fn chat(&self, text: &str, reply: Option<i64>, answered: impl FnOnce(Reply<()>) + Send + 'static) {
        self.act(Act::Chat { text: text.to_string(), key: String::new(), reply }, answered);
    }
}

#[derive(Default)]
struct Unsure {
    keys: HashMap<String, (String, Instant)>,
}

impl Unsure {
    fn keyed(&mut self, act: Act) -> Act {
        self.keys.retain(|_, (_, at)| at.elapsed() < SAY_AGAIN);
        match act {
            Act::Chat { text, key, reply } if key.is_empty() => {
                let key = self.keys.get(&text).map_or_else(|| new_device()[..24].to_string(), |(key, _)| key.clone());
                Act::Chat { text, key, reply }
            }
            act => act,
        }
    }

    fn learn(&mut self, act: &Act, arrived: bool) {
        let Act::Chat { text, key, .. } = act else { return };
        if arrived {
            self.keys.remove(text);
        } else {
            self.keys.insert(text.clone(), (key.clone(), Instant::now()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(text: &str) -> Act {
        Act::Chat { text: text.into(), key: String::new(), reply: None }
    }

    #[test]
    fn only_yoru_itself_can_say_that_a_room_is_over() {
        let lost = |status, body: &str| lost_on_the_way(&Fault::answered(status, body.as_bytes()));
        for status in [502, 504, 530] {
            assert!(lost(status, "<html>Argo Tunnel error</html>"), "{status}");
        }
        assert!(!lost(404, r#"{"error":"the room has ended"}"#));
        assert!(!lost(403, "") && !lost(500, r#"{"error":"broken"}"#));
    }

    #[test]
    fn a_line_said_again_keeps_its_key_until_it_arrives() {
        let mut unsure = Unsure::default();
        let first = unsure.keyed(chat("hi"));
        unsure.learn(&first, false);
        let again = unsure.keyed(chat("hi"));
        assert_eq!(first, again);
        assert_ne!(first, unsure.keyed(chat("other")));
        unsure.learn(&again, true);
        assert_ne!(first, unsure.keyed(chat("hi")));
    }
}
