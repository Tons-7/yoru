use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use anyhow::{Context as _, Result, bail, ensure};
use x11rb::connection::{Connection as _, RequestConnection as _};
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, SELECTION_NOTIFY_EVENT,
    SelectionNotifyEvent, SelectionRequestEvent, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::snapshot_file::Snapshot;

const LONGEST: Duration = Duration::from_secs(2);
const SPARE: usize = 1024;

x11rb::atom_manager! {
    Names: NameCookies {
        CLIPBOARD,
        TARGETS,
        PNG: b"image/png",
    }
}

struct Holder {
    line: RustConnection,
    window: u32,
    names: Names,
    file: Vec<u8>,
}

impl Holder {
    fn take(file: Vec<u8>) -> Result<Self> {
        let (line, screen) = x11rb::connect(None)?;
        ensure!(file.len() + SPARE < line.maximum_request_bytes(), "the picture is too large for the clipboard");
        let names = Names::new(&line)?.reply()?;
        let root = line.setup().roots.get(screen).context("no screen")?.root;
        let window = line.generate_id()?;
        let about = CreateWindowAux::new();
        line.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &about)?.check()?;
        line.set_selection_owner(window, names.CLIPBOARD, x11rb::CURRENT_TIME)?.check()?;
        let owner = line.get_selection_owner(names.CLIPBOARD)?.reply()?.owner;
        ensure!(owner == window, "another app is using the clipboard");
        Ok(Self { line, window, names, file })
    }

    fn give(&self, wish: &SelectionRequestEvent, into: Atom) -> Result<bool> {
        let (line, asked) = (&self.line, wish.requestor);
        if wish.target == self.names.TARGETS {
            let known = [self.names.TARGETS, self.names.PNG];
            line.change_property32(PropMode::REPLACE, asked, into, AtomEnum::ATOM, &known)?.check()?;
        } else if wish.target == self.names.PNG {
            line.change_property8(PropMode::REPLACE, asked, into, self.names.PNG, &self.file)?.check()?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn answer(&self, wish: &SelectionRequestEvent) -> Result<()> {
        let none = u32::from(AtomEnum::NONE);
        let into = if wish.property == none { wish.target } else { wish.property };
        let given = self.give(wish, into).unwrap_or(false);
        let word = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: wish.time,
            requestor: wish.requestor,
            selection: wish.selection,
            target: wish.target,
            property: if given { into } else { none },
        };
        self.line.send_event(false, wish.requestor, EventMask::NO_EVENT, word)?;
        self.line.flush()?;
        Ok(())
    }

    fn serve(self) -> Result<()> {
        loop {
            match self.line.wait_for_event()? {
                Event::SelectionRequest(wish) if wish.owner == self.window => self.answer(&wish)?,
                Event::SelectionClear(_) => return Ok(()),
                _ => {}
            }
        }
    }
}

fn hold(file: Vec<u8>, tell: Sender<Result<()>>) {
    match Holder::take(file) {
        Ok(holder) => {
            let _ = tell.send(Ok(()));
            let _ = holder.serve();
        }
        Err(why) => drop(tell.send(Err(why))),
    }
}

pub fn copy(_: &Snapshot, file: &[u8]) -> Result<()> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty()) {
        bail!("this desktop doesn't let Yoru copy pictures");
    }
    let (tell, done) = channel();
    let file = file.to_vec();
    std::thread::Builder::new().name("clipboard".into()).spawn(move || hold(file, tell))?;
    done.recv_timeout(LONGEST).context("the clipboard didn't answer")?
}
