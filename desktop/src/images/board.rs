use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;

use super::decode::{self, Ready};
use super::fetch::{Got, Miss, Place, Web};
use super::shelf::{self, Shelf, Stamp};
use super::want::{Turn, Want};

const READERS: usize = 3;
const FETCHERS: usize = 8;
const MOST_UNREAD: usize = 8;
const TRY_AGAIN: Duration = Duration::from_secs(2);
const CHECK_AGAIN: Duration = Duration::from_secs(600);
const MOST_CHECKS: usize = 200;
const MOST_CHECKED: usize = 4000;
const NAP: Duration = Duration::from_secs(60);

pub enum Answer {
    Ready(Ready),
    Missing { passing: bool },
}

pub struct News {
    pub id: u64,
    pub want: Want,
    pub answer: Answer,
}

#[derive(Clone)]
struct Before {
    stamp: Stamp,
    mark: u128,
}

#[derive(Clone)]
enum Step {
    Look,
    Fetch(Option<Before>),
    Open(Arc<Vec<u8>>),
}

#[derive(Clone, Copy, PartialEq)]
enum Lane {
    Read,
    Fetch,
}

struct Job {
    want: Want,
    url: Arc<str>,
    step: Step,
    turn: Turn,
    order: u64,
    tried: bool,
    from: Option<Instant>,
    busy: bool,
    stop: Arc<AtomicBool>,
}

impl Job {
    fn lane(&self) -> Lane {
        if matches!(self.step, Step::Fetch(_)) { Lane::Fetch } else { Lane::Read }
    }

    fn unread(&self) -> bool {
        matches!(self.step, Step::Open(_))
    }
}

struct Taken {
    id: u64,
    want: Want,
    url: Arc<str>,
    step: Step,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct Jobs {
    jobs: HashMap<u64, Job>,
    loading: HashSet<Arc<str>>,
    checked: HashMap<Arc<str>, Instant>,
    next: u64,
    tidy: bool,
    closed: bool,
}

impl Jobs {
    fn check(&mut self, url: &Arc<str>) {
        if self.checked.len() >= MOST_CHECKED {
            self.checked.clear();
        }
        self.checked.insert(url.clone(), Instant::now());
    }

    fn next(&mut self, lane: Lane, now: Instant, soonest: &mut Option<Instant>) -> Option<Taken> {
        if lane == Lane::Fetch && self.jobs.values().filter(|job| job.unread()).count() >= MOST_UNREAD {
            return None;
        }
        let loading = &mut self.loading;
        let open = self.jobs.iter_mut().filter(|(_, job)| job.lane() == lane && !job.busy);
        let open = open.filter(|(_, job)| lane == Lane::Read || !loading.contains(&job.url));
        let due = open.filter(|(_, job)| {
            let later = job.from.filter(|from| *from > now);
            *soonest = [*soonest, later].into_iter().flatten().min();
            later.is_none()
        });
        let (id, job) = due.min_by_key(|(_, job)| (job.turn, job.order))?;
        job.busy = true;
        if lane == Lane::Fetch {
            loading.insert(job.url.clone());
        }
        Some(Taken {
            id: *id,
            want: job.want.clone(),
            url: job.url.clone(),
            step: job.step.clone(),
            stop: job.stop.clone(),
        })
    }
}

pub struct Board {
    jobs: Mutex<Jobs>,
    readers: Condvar,
    fetchers: Condvar,
    shelf: Option<Shelf>,
    web: Web,
    news: UnboundedSender<News>,
}

enum Task {
    Job(Taken),
    Tidy,
}

#[cfg(windows)]
fn stay_behind() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

#[cfg(target_os = "macos")]
fn stay_behind() {
    let _ = unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn stay_behind() {
    const BEHIND: libc::c_int = 5;
    let _ = unsafe { libc::setpriority(libc::PRIO_PROCESS as _, libc::gettid() as libc::id_t, BEHIND) };
}

impl Board {
    pub fn start(shelf: Option<Shelf>, place: Place, news: UnboundedSender<News>) -> Arc<Self> {
        let jobs = Jobs { tidy: shelf.is_some(), ..Default::default() };
        let board = Arc::new(Self {
            jobs: Mutex::new(jobs),
            readers: Condvar::new(),
            fetchers: Condvar::new(),
            shelf,
            web: Web::new(place),
            news,
        });
        for (lane, count, name) in [(Lane::Read, READERS, "pictures"), (Lane::Fetch, FETCHERS, "picture-net")] {
            for n in 0..count {
                let board = board.clone();
                let _ = std::thread::Builder::new().name(format!("{name}-{n}")).spawn(move || {
                    stay_behind();
                    board.run(lane);
                });
            }
        }
        board
    }

    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake(&self, lane: Lane) {
        match lane {
            Lane::Read => self.readers.notify_one(),
            Lane::Fetch => self.fetchers.notify_one(),
        }
    }

    pub fn ask(&self, want: Want, turn: Turn) -> u64 {
        let url = self.web.full(&want.url).into();
        let mut jobs = self.jobs();
        jobs.next += 1;
        let id = jobs.next;
        let job = Job {
            want,
            url,
            step: Step::Look,
            turn,
            order: id,
            tried: false,
            from: None,
            busy: false,
            stop: Arc::default(),
        };
        jobs.jobs.insert(id, job);
        drop(jobs);
        self.wake(Lane::Read);
        id
    }

    pub fn turn(&self, id: u64, turn: Turn) {
        if let Some(job) = self.jobs().jobs.get_mut(&id) {
            job.turn = turn;
        }
    }

    pub fn cancel(&self, id: u64) {
        if let Some(job) = self.jobs().jobs.remove(&id) {
            job.stop.store(true, Ordering::Relaxed);
            if job.unread() {
                self.wake(Lane::Fetch);
            }
        }
    }

    pub fn waiting(&self) -> usize {
        self.jobs().jobs.len()
    }

    pub fn shelf(&self) -> Option<&Shelf> {
        self.shelf.as_ref()
    }

    pub fn move_to(&self, place: Place) {
        self.web.move_to(place);
    }

    pub fn close(&self) {
        let mut jobs = self.jobs();
        jobs.closed = true;
        for (_, job) in jobs.jobs.drain() {
            job.stop.store(true, Ordering::Relaxed);
        }
        drop(jobs);
        self.readers.notify_all();
        self.fetchers.notify_all();
    }

    fn take(&self, lane: Lane) -> Option<Task> {
        let mut held = self.jobs();
        loop {
            if held.closed {
                return None;
            }
            let now = Instant::now();
            let mut soonest = None;
            if let Some(taken) = held.next(lane, now, &mut soonest) {
                if soonest.is_some() {
                    self.wake(lane);
                }
                return Some(Task::Job(taken));
            }
            if lane == Lane::Read && std::mem::take(&mut held.tidy) {
                return Some(Task::Tidy);
            }
            let nap = soonest.map_or(NAP, |from: Instant| from.saturating_duration_since(now));
            let door = if lane == Lane::Read { &self.readers } else { &self.fetchers };
            held = door.wait_timeout(held, nap + Duration::from_millis(1)).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn run(&self, lane: Lane) {
        while let Some(task) = self.take(lane) {
            match task {
                Task::Tidy => {
                    if let Some(shelf) = &self.shelf {
                        shelf.tidy();
                    }
                }
                Task::Job(job) => match &job.step {
                    Step::Look => self.look(&job),
                    Step::Open(bytes) => {
                        self.open(&job, bytes);
                        self.wake(Lane::Fetch);
                    }
                    Step::Fetch(before) => self.fetch(&job, before.as_ref()),
                },
            }
        }
    }

    fn on(&self, job: &Taken, step: Step, turn: Option<Turn>, from: Option<Instant>) {
        let mut jobs = self.jobs();
        let Some(held) = jobs.jobs.get_mut(&job.id) else { return };
        held.step = step;
        held.busy = false;
        held.from = from;
        held.turn = turn.unwrap_or(held.turn);
        let lane = held.lane();
        drop(jobs);
        self.wake(lane);
    }

    fn end(&self, job: &Taken, answer: Option<Answer>) {
        let known = self.jobs().jobs.remove(&job.id).is_some();
        if let Some(answer) = answer.filter(|_| known) {
            self.tell(job, answer);
        }
    }

    fn tell(&self, job: &Taken, answer: Answer) {
        let _ = self.news.unbounded_send(News { id: job.id, want: job.want.clone(), answer });
    }

    fn look(&self, job: &Taken) {
        let Some(kept) = self.shelf.as_ref().and_then(|shelf| shelf.read(&job.url)) else {
            return self.on(job, Step::Fetch(None), None, None);
        };
        if job.stop.load(Ordering::Relaxed) {
            return self.end(job, None);
        }
        let Ok(ready) = decode::prepare(&kept.bytes, &job.want) else {
            if let Some(shelf) = &self.shelf {
                shelf.forget(&job.url);
            }
            return self.on(job, Step::Fetch(None), None, None);
        };
        if kept.stamp.until > shelf::now() || !self.may_check(&job.url) {
            return self.end(job, Some(Answer::Ready(ready)));
        }
        self.tell(job, Answer::Ready(ready));
        let before = Before { mark: shelf::mark(&kept.bytes), stamp: kept.stamp };
        self.on(job, Step::Fetch(Some(before)), Some(Turn::Check), None);
    }

    fn may_check(&self, url: &Arc<str>) -> bool {
        let mut jobs = self.jobs();
        let checks = jobs.jobs.values().filter(|job| job.turn == Turn::Check).count();
        if checks >= MOST_CHECKS || jobs.checked.get(url).is_some_and(|at| at.elapsed() < CHECK_AGAIN) {
            return false;
        }
        jobs.check(url);
        true
    }

    fn open(&self, job: &Taken, bytes: &[u8]) {
        if job.stop.load(Ordering::Relaxed) {
            return self.end(job, None);
        }
        match decode::prepare(bytes, &job.want) {
            Ok(ready) => self.end(job, Some(Answer::Ready(ready))),
            Err(_) => {
                if let Some(shelf) = &self.shelf {
                    shelf.forget(&job.url);
                }
                self.missed(job, Miss::Later(TRY_AGAIN), false);
            }
        }
    }

    fn fetch(&self, job: &Taken, before: Option<&Before>) {
        let got = self.web.get(&job.url, before.map(|before| &before.stamp), shelf::now(), &job.stop);
        match got {
            Ok(Got::Same { until }) => {
                if let Some(shelf) = &self.shelf {
                    shelf.refresh(&job.url, until);
                }
                self.end(job, None);
            }
            Ok(Got::New { bytes, .. }) if !decode::known(&bytes) => {
                self.missed(job, Miss::Later(TRY_AGAIN), before.is_some());
            }
            Ok(Got::New { bytes, stamp, keep }) => {
                self.jobs().check(&job.url);
                let same = before.is_some_and(|before| before.mark == shelf::mark(&bytes));
                if let Some(shelf) = &self.shelf {
                    if same {
                        shelf.refresh(&job.url, stamp.until);
                    } else if keep {
                        let _ = shelf.save(&job.url, &bytes, &stamp);
                    } else {
                        shelf.forget(&job.url);
                    }
                }
                if same {
                    self.end(job, None);
                } else {
                    self.on(job, Step::Open(Arc::new(bytes)), None, None);
                }
            }
            Err(miss) => self.missed(job, miss, before.is_some()),
        }
        self.loaded(&job.url);
    }

    fn loaded(&self, url: &Arc<str>) {
        let mut jobs = self.jobs();
        jobs.loading.remove(url);
        for job in jobs.jobs.values_mut() {
            if job.url == *url && !job.busy && job.from.is_none() && matches!(job.step, Step::Fetch(None)) {
                job.step = Step::Look;
            }
        }
        drop(jobs);
        self.readers.notify_all();
        self.fetchers.notify_one();
    }

    fn missed(&self, job: &Taken, miss: Miss, shown: bool) {
        let mut jobs = self.jobs();
        let Some(held) = jobs.jobs.get_mut(&job.id) else { return };
        if let Miss::Later(wait) = miss
            && !held.tried
        {
            held.tried = true;
            drop(jobs);
            let step = if let Step::Open(_) = job.step { Step::Fetch(None) } else { job.step.clone() };
            return self.on(job, step, None, Some(Instant::now() + wait));
        }
        drop(jobs);
        let passing = matches!(miss, Miss::Later(_));
        self.end(job, (!shown).then_some(Answer::Missing { passing }));
    }
}
