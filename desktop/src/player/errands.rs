use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use futures::channel::oneshot;

use crate::server::Client;

type Errand = Box<dyn FnOnce(&Client) + Send>;

pub struct Errands(Sender<Errand>);

impl Errands {
    pub fn new(yoru: Client) -> Self {
        let (send, take) = channel::<Errand>();
        let work = move || {
            while let Ok(errand) = take.recv() {
                errand(&yoru);
            }
        };
        if let Err(error) = std::thread::Builder::new().name("player errands".into()).spawn(work) {
            eprintln!("no thread for the player's errands: {error}");
        }
        Self(send)
    }

    pub fn run(&self, errand: impl FnOnce(&Client) + Send + 'static) {
        let _ = self.0.send(Box::new(errand));
    }

    pub fn done(&self) -> Receiver<()> {
        let (tell, told) = channel();
        self.run(move |_| {
            let _ = tell.send(());
        });
        told
    }

    pub fn finish(&self, most: Duration) {
        let _ = self.done().recv_timeout(most);
    }
}

pub fn away<T: Send + 'static>(name: &str, work: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    let (tell, told) = oneshot::channel();
    let run = move || drop(tell.send(work()));
    if let Err(error) = std::thread::Builder::new().name(name.into()).spawn(run) {
        eprintln!("no thread for {name}: {error}");
    }
    told
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::server::Place;

    #[test]
    fn errands_run_in_their_order() {
        let errands = Errands::new(Client::new(Place::at("http://127.0.0.1:9")));
        let list = Arc::new(Mutex::new(Vec::new()));
        for number in 0..20 {
            let list = list.clone();
            errands.run(move |_| list.lock().unwrap().push(number));
        }
        errands.finish(Duration::from_secs(5));
        assert_eq!(*list.lock().unwrap(), (0..20).collect::<Vec<_>>());
    }
}
