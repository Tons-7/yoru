use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use gpui::{PlatformDispatcher, Priority, PriorityQueueReceiver, PriorityQueueSender, RunnableVariant};
use ndk::looper::{FdEvent, ThreadLooper};

const TURN: Duration = Duration::from_millis(6);
const WORKERS: usize = 8;

struct Bell {
    rung: AtomicBool,
    end: UnixStream,
}

impl Bell {
    fn ring(&self) {
        if self.rung.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Err(error) = (&self.end).write(&[1])
            && error.kind() != ErrorKind::WouldBlock
        {
            log::error!("the UI thread cannot be woken: {error}");
        }
    }
}

pub struct Dispatcher {
    main: ThreadId,
    to_main: PriorityQueueSender<RunnableVariant>,
    bell: Arc<Bell>,
    to_workers: PriorityQueueSender<RunnableVariant>,
    to_timer: mpsc::Sender<(Instant, RunnableVariant)>,
}

impl Dispatcher {
    pub fn new() -> Result<Self> {
        let looper = ThreadLooper::for_thread().context("this thread has no looper")?;
        let (end, mut heard) = UnixStream::pair()?;
        end.set_nonblocking(true)?;
        heard.set_nonblocking(true)?;
        let bell = Arc::new(Bell { rung: AtomicBool::new(false), end });
        let (to_main, mut jobs) = PriorityQueueReceiver::<RunnableVariant>::new();

        let descriptor = heard.as_fd().try_clone_to_owned()?;
        let ringer = bell.clone();
        let turn = move |_: std::os::fd::BorrowedFd, _: FdEvent| {
            let mut rings = [0; 16];
            while heard.read(&mut rings).is_ok_and(|read| read == rings.len()) {}
            ringer.rung.store(false, Ordering::Release);
            let started = Instant::now();
            while let Ok(Some(job)) = jobs.try_pop() {
                run(job);
                if started.elapsed() > TURN {
                    ringer.ring();
                    break;
                }
            }
            true
        };
        looper.add_fd_with_callback(descriptor.as_fd(), FdEvent::INPUT, turn).map_err(|error| anyhow!("{error}"))?;
        std::mem::forget(descriptor);

        let (to_workers, work) = PriorityQueueReceiver::<RunnableVariant>::new();
        for number in 0..WORKERS {
            let work = work.clone();
            thread::Builder::new().name(format!("ui-work-{number}")).spawn(move || {
                for job in work.iter() {
                    run(job);
                }
            })?;
        }
        let (to_timer, timed) = mpsc::channel();
        thread::Builder::new().name("ui-timer".into()).spawn(move || keep_time(&timed))?;
        Ok(Self { main: thread::current().id(), to_main, bell, to_workers, to_timer })
    }
}

fn run(job: RunnableVariant) {
    if catch_unwind(AssertUnwindSafe(|| job.run())).is_err() {
        log::error!("a job of the controls panicked");
        crate::broke();
    }
}

fn keep_time(timed: &mpsc::Receiver<(Instant, RunnableVariant)>) {
    let mut waiting: BTreeMap<(Instant, u64), RunnableVariant> = BTreeMap::new();
    let mut count = 0u64;
    loop {
        let now = Instant::now();
        while let Some(first) = waiting.first_entry()
            && first.key().0 <= now
        {
            run(first.remove());
        }
        let next = waiting.first_key_value().map(|((when, _), _)| when.saturating_duration_since(Instant::now()));
        let heard = match next {
            Some(wait) => timed.recv_timeout(wait),
            None => timed.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match heard {
            Ok((when, job)) => {
                count += 1;
                waiting.insert((when, count), job);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl PlatformDispatcher for Dispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main
    }

    fn dispatch(&self, job: RunnableVariant, priority: Priority) {
        if let Err(error) = self.to_workers.send(priority, job) {
            std::mem::forget(error);
        }
    }

    fn dispatch_on_main_thread(&self, job: RunnableVariant, priority: Priority) {
        match self.to_main.send(priority, job) {
            Ok(()) => self.bell.ring(),
            Err(error) => std::mem::forget(error),
        }
    }

    fn dispatch_after(&self, wait: Duration, job: RunnableVariant) {
        if let Err(error) = self.to_timer.send((Instant::now() + wait, job)) {
            std::mem::forget(error);
        }
    }

    fn spawn_realtime(&self, work: Box<dyn FnOnce() + Send>) {
        thread::spawn(work);
    }
}
