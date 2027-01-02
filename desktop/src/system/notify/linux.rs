use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use futures::future::{Either, select};
use futures::{FutureExt as _, StreamExt as _};
use gpui_platform_linux::{allow_activation, take_activation};
use serde::{Deserialize, Serialize};
use zbus::{Connection, Message, Proxy, Variant};

use super::super::single::ACTIVATION;
use super::super::{Post, apart, bus, identity, let_go, post};
use super::{Button, Click, Notice, plain};

const PLACE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const OPENS: &str = "default";
const ALONE: &str = "--show-alert";
const SHOWN: &str = "shown";
const LEAVES_WITHIN: Duration = Duration::from_secs(1);
const WAITS_FOR_A_CLICK: Duration = Duration::from_secs(12 * 60 * 60);

pub struct Notices {
    bus: Option<Connection>,
    orders: Option<UnboundedSender<Order>>,
}

enum Order {
    Show(Box<Notice>),
    Close(String),
    Leave(mpsc::Sender<()>),
}

#[derive(Serialize, Deserialize)]
struct Alone {
    title: String,
    body: String,
    link: String,
    picture: Option<String>,
}

struct Board {
    place: Proxy<'static>,
    markup: bool,
    shown: HashMap<String, u32>,
}

async fn place(bus: &Connection) -> zbus::Result<Proxy<'static>> {
    Proxy::new(bus, PLACE, PATH, PLACE).await
}

fn answers(bus: &Connection) -> bool {
    let asked = async {
        let place = place(bus).await?;
        place.call::<_, _, (String, String, String, String)>("GetServerInformation", &()).await
    };
    zbus::block_on(asked).is_ok()
}

impl Notices {
    pub fn new(post: Post<Click>, links: bool) -> Result<Self> {
        let bus = bus::session().inspect_err(|error| eprintln!("alerts: {error}")).ok();
        let orders = match &bus {
            Some(_) if !links => Some(bus::worker("alerts", async move |bus, orders| keep(&bus, orders, &post).await)?),
            _ => None,
        };
        Ok(Self { bus, orders })
    }

    pub fn allowed(&self) -> bool {
        self.bus.as_ref().is_some_and(answers)
    }

    pub fn show(&mut self, notice: &Notice) -> Result<()> {
        match &self.orders {
            Some(orders) => orders.unbounded_send(Order::Show(Box::new(notice.clone()))).context("alerts have stopped"),
            None if self.bus.is_some() => show_alone(notice),
            None => bail!("this desktop has no session bus"),
        }
    }

    pub fn close(&mut self, tag: &str) -> Result<()> {
        match &self.orders {
            Some(orders) => orders.unbounded_send(Order::Close(tag.into())).context("alerts have stopped"),
            None => Ok(()),
        }
    }
}

impl Drop for Notices {
    fn drop(&mut self) {
        let Some(orders) = self.orders.take() else { return };
        let (left, gone) = mpsc::channel();
        if orders.unbounded_send(Order::Leave(left)).is_ok() {
            let _ = gone.recv_timeout(LEAVES_WITHIN);
        }
    }
}

impl Board {
    async fn at(bus: &Connection) -> zbus::Result<Self> {
        let place = place(bus).await?;
        let can: Vec<String> = place.call("GetCapabilities", &()).await.unwrap_or_default();
        Ok(Self { place, markup: can.iter().any(|can| can == "body-markup"), shown: HashMap::new() })
    }

    async fn show(&mut self, notice: &Notice) -> zbus::Result<()> {
        let before = self.shown.get(&notice.tag).copied().unwrap_or(0);
        let mut actions = vec![OPENS, "Open"];
        for button in &notice.buttons {
            actions.extend([button.id(), button.label()]);
        }
        let mut hints = HashMap::from([("desktop-entry", Variant::from(identity::APP))]);
        if notice.quiet {
            hints.insert("suppress-sound", Variant::from(true));
        }
        let picture = notice.picture.as_deref().and_then(|picture| picture.to_str());
        if let Some(picture) = picture {
            hints.insert("image-path", Variant::from(picture));
        }
        let body = if self.markup { plain(&notice.body) } else { notice.body.clone() };
        let words =
            (identity::NAME, before, identity::APP, notice.title.as_str(), body.as_str(), actions, hints, -1i32);
        let number: u32 = self.place.call("Notify", &words).await?;
        self.shown.insert(notice.tag.clone(), number);
        Ok(())
    }

    async fn close(&mut self, tag: &str) -> zbus::Result<()> {
        match self.shown.remove(tag) {
            Some(number) => self.place.call_noreply("CloseNotification", &(number,)).await,
            None => Ok(()),
        }
    }

    fn heard(&mut self, signal: &Message) -> Option<(String, Option<String>)> {
        let header = signal.header();
        let body = signal.body();
        let (number, pressed) = match header.member()?.as_str() {
            "ActionInvoked" => body.deserialize::<(u32, String)>().ok().map(|(number, key)| (number, Some(key)))?,
            "NotificationClosed" => (body.deserialize::<(u32, u32)>().ok()?.0, None),
            "ActivationToken" => {
                let (number, token) = body.deserialize::<(u32, String)>().ok()?;
                if self.shown.values().any(|shown| *shown == number) {
                    allow_activation(token);
                }
                return None;
            }
            _ => return None,
        };
        let tag = self.shown.iter().find(|(_, shown)| **shown == number)?.0.clone();
        self.shown.remove(&tag);
        Some((tag, pressed))
    }
}

async fn keep(bus: &Connection, mut orders: UnboundedReceiver<Order>, post: &Post<Click>) -> zbus::Result<()> {
    let mut board = Board::at(bus).await?;
    let mut signals = board.place.receive_all_signals().await?;
    loop {
        match select(orders.next(), signals.next()).await {
            Either::Left((Some(Order::Show(notice)), _)) => {
                if let Err(error) = board.show(&notice).await {
                    eprintln!("alert: {error}");
                }
            }
            Either::Left((Some(Order::Close(tag)), _)) => {
                let _ = board.close(&tag).await;
            }
            Either::Left((Some(Order::Leave(left)), _)) => {
                for tag in board.shown.keys().cloned().collect::<Vec<_>>() {
                    let _ = board.close(&tag).await;
                }
                let _ = left.send(());
                return Ok(());
            }
            Either::Right((Some(signal), _)) => {
                if let Some((tag, Some(key))) = board.heard(&signal) {
                    post.send(Click { tag, button: Button::read(&key) });
                }
            }
            Either::Left((None, _)) | Either::Right((None, _)) => return Ok(()),
        }
    }
}

fn show_alone(notice: &Notice) -> Result<()> {
    let picture = notice.picture.as_deref().and_then(|picture| picture.to_str()).map(String::from);
    let (title, body) = (notice.title.clone(), notice.body.clone());
    let words = serde_json::to_string(&Alone { title, body, link: notice.link.address(), picture })?;
    let mut command = Command::new(std::env::current_exe()?);
    command.args([ALONE, &words]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = apart(&mut command).spawn()?;
    let mut said = String::new();
    if let Some(says) = child.stdout.take() {
        BufReader::new(says).read_line(&mut said)?;
    }
    let_go(child);
    if said.trim() == SHOWN { Ok(()) } else { bail!("the desktop did not show it") }
}

pub fn errand(args: &[String]) -> Option<i32> {
    args.first().filter(|arg| *arg == ALONE)?;
    let shown = args.get(1).context("nothing to show").and_then(|words| {
        let alone: Alone = serde_json::from_str(words)?;
        let (app, bus) = (std::env::current_exe()?, bus::session()?);
        if zbus::block_on(wait_for_click(&bus, &alone))? {
            let mut command = Command::new(app);
            command.arg(&alone.link).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            command.envs(take_activation().map(|token| (ACTIVATION, token)));
            apart(&mut command).spawn()?;
        }
        Ok(())
    });
    Some(i32::from(shown.inspect_err(|error| eprintln!("alert: {error}")).is_err()))
}

async fn wait_for_click(bus: &Connection, alone: &Alone) -> Result<bool> {
    let mut board = Board::at(bus).await?;
    let mut signals = board.place.receive_all_signals().await?;
    let notice = Notice {
        tag: ALONE.into(),
        title: alone.title.clone(),
        body: alone.body.clone(),
        link: super::Link::Shared(alone.link.clone()),
        buttons: Vec::new(),
        picture: alone.picture.as_ref().map(Into::into),
        quiet: false,
    };
    board.show(&notice).await?;
    let mut out = std::io::stdout();
    writeln!(out, "{SHOWN}").and_then(|()| out.flush())?;
    let (late, mut too_late) = post::<()>();
    std::thread::Builder::new().name("alert-ends".into()).stack_size(64 << 10).spawn(move || {
        std::thread::sleep(WAITS_FOR_A_CLICK);
        late.send(());
    })?;
    let clicked = async {
        while let Some(signal) = signals.next().await {
            if let Some((_, pressed)) = board.heard(&signal) {
                return pressed.is_some();
            }
        }
        false
    };
    Ok(match select(clicked.boxed_local(), too_late.next()).await {
        Either::Left((clicked, _)) => clicked,
        Either::Right(_) => false,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use zbus::object_server::SignalEmitter;
    use zbus::{OwnedVariant, interface};

    use super::super::Alert;
    use super::*;

    #[derive(Clone, Debug, Default)]
    struct Told {
        title: String,
        body: String,
        actions: Vec<String>,
        hints: Vec<String>,
    }

    #[derive(Clone)]
    struct Desktop {
        shown: Arc<Mutex<Vec<(u32, Told)>>>,
        closed: mpsc::Sender<u32>,
        came: mpsc::Sender<(u32, Told)>,
    }

    #[interface(name = "org.freedesktop.Notifications")]
    impl Desktop {
        fn get_server_information(&self) -> (String, String, String, String) {
            ("test".into(), "yoru".into(), "1".into(), "1.2".into())
        }

        fn get_capabilities(&self) -> Vec<String> {
            ["actions", "body", "body-markup"].map(String::from).to_vec()
        }

        #[expect(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app: String,
            before: u32,
            _icon: String,
            title: String,
            body: String,
            actions: Vec<String>,
            hints: HashMap<String, OwnedVariant>,
            _wait: i32,
        ) -> u32 {
            let mut shown = self.shown.lock().unwrap();
            let number = if before == 0 { shown.len() as u32 + 1 } else { before };
            let told = Told { title, body, actions, hints: hints.into_keys().collect() };
            shown.push((number, told.clone()));
            self.came.send((number, told)).unwrap();
            number
        }

        fn close_notification(&self, number: u32) {
            self.closed.send(number).unwrap();
        }

        #[zbus(signal)]
        async fn action_invoked(emitter: &SignalEmitter<'_>, number: u32, key: &str) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn notification_closed(emitter: &SignalEmitter<'_>, number: u32, why: u32) -> zbus::Result<()>;
    }

    const SOON: Duration = Duration::from_secs(5);

    #[test]
    fn alerts_reach_the_desktop_and_clicks_come_back() {
        let Some(place) = bus::for_tests(PLACE) else { return };
        let (came, comes) = mpsc::channel();
        let (closed, closes) = mpsc::channel();
        let desktop = Desktop { shown: Arc::default(), closed, came };
        zbus::block_on(place.object_server().at(PATH, desktop)).unwrap();
        let from = SignalEmitter::new(&place, PATH).unwrap();

        let (post, mut clicks) = post();
        let mut notices = Notices::new(post, false).unwrap();
        assert!(notices.allowed());
        let alert = Alert { id: 7, kind: "release".into(), show: 21, episode: 4, ..Alert::default() };
        let notice = Notice { title: "A & B".into(), body: "1 < 2".into(), quiet: true, ..alert.notice() };
        notices.show(&notice).unwrap();
        let (number, told) = comes.recv_timeout(SOON).unwrap();
        assert_eq!((told.title.as_str(), told.body.as_str()), ("A & B", "1 &lt; 2"));
        assert_eq!(told.actions, ["default", "Open", "download", "Download", "upnext", "Up next"]);
        assert!(told.hints.contains(&"suppress-sound".into()) && told.hints.contains(&"desktop-entry".into()));

        notices.show(&notice).unwrap();
        assert_eq!(comes.recv_timeout(SOON).unwrap().0, number);
        zbus::block_on(Desktop::action_invoked(&from, number, "download")).unwrap();
        let click = zbus::block_on(clicks.next()).unwrap();
        assert_eq!(click, Click { tag: "yoru-7".into(), button: Some(Button::Download) });

        for tag in ["a", "b", "c"] {
            notices.show(&Notice { tag: tag.into(), ..notice.clone() }).unwrap();
        }
        let numbers: Vec<_> = (0..3).map(|_| comes.recv_timeout(SOON).unwrap().0).collect();
        zbus::block_on(Desktop::notification_closed(&from, numbers[0], 2)).unwrap();
        zbus::block_on(Desktop::action_invoked(&from, numbers[1], OPENS)).unwrap();
        assert_eq!(zbus::block_on(clicks.next()).unwrap(), Click { tag: "b".into(), button: None });
        drop(notices);
        assert_eq!(closes.recv_timeout(SOON).unwrap(), numbers[2]);
        assert!(closes.try_recv().is_err());

        let alone = Alone { title: "t".into(), body: "b".into(), link: "yoru://".into(), picture: None };
        for (ends, wanted) in [(true, true), (false, false)] {
            let answers = std::thread::scope(|scope| {
                let waits = scope.spawn(|| zbus::block_on(wait_for_click(&bus::session().unwrap(), &alone)).unwrap());
                let (number, _) = comes.recv_timeout(SOON).unwrap();
                std::thread::sleep(Duration::from_millis(100));
                let said = match ends {
                    true => zbus::block_on(Desktop::action_invoked(&from, number, OPENS)),
                    false => zbus::block_on(Desktop::notification_closed(&from, number, 2)),
                };
                said.unwrap();
                waits.join().unwrap()
            });
            assert_eq!(answers, wanted);
        }
    }

    #[test]
    fn only_the_first_word_asks_for_an_errand() {
        assert_eq!(errand(&["yoru://".into(), ALONE.into()]), None);
        assert_eq!(errand(&[ALONE.into()]), Some(1));
        assert_eq!(errand(&[]), None);
    }
}
