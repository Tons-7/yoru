use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use zbus::Connection;
use zbus::connection::Builder;

const ANSWERS_WITHIN: Duration = Duration::from_secs(5);

static SHARED: Mutex<Option<Connection>> = Mutex::new(None);

pub fn session() -> zbus::Result<Connection> {
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(bus) = shared.as_ref().filter(|bus| !bus.is_closed()) {
        return Ok(bus.clone());
    }
    let bus = zbus::block_on(Builder::session().method_timeout(ANSWERS_WITHIN).build())?;
    *shared = Some(bus.clone());
    Ok(bus)
}

pub fn worker<O: Send + 'static>(
    name: &'static str,
    work: impl AsyncFnOnce(Connection, UnboundedReceiver<O>) -> zbus::Result<()> + Send + 'static,
) -> std::io::Result<UnboundedSender<O>> {
    let (orders, queue) = unbounded();
    std::thread::Builder::new().name(name.into()).spawn(move || {
        if let Err(error) = session().and_then(|bus| zbus::block_on(work(bus, queue))) {
            eprintln!("{name}: {error}");
        }
    })?;
    Ok(orders)
}

pub fn each<O: Send + 'static>(
    name: &'static str,
    mut act: impl AsyncFnMut(&Connection, O) -> zbus::Result<()> + Send + 'static,
) -> std::io::Result<UnboundedSender<O>> {
    worker(name, async move |bus, mut orders: UnboundedReceiver<O>| {
        while let Some(order) = orders.next().await {
            if let Err(error) = act(&bus, order).await {
                eprintln!("{name}: {error}");
            }
        }
        Ok(())
    })
}

#[cfg(test)]
pub fn for_tests(name: &'static str) -> Option<Connection> {
    std::env::var_os("YORU_TEST_BUS")?;
    Some(zbus::block_on(Builder::session().name(name).build()).expect("a bus of its own, with nothing on it"))
}
