use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui::{App, Global, Task, Window};

use super::errands::away;
use super::media::number_of;
use crate::server::tv::{Orders, Word};
use crate::state::store::here;
use crate::system::airplay::{AirPlay, ListClosed};
use crate::system::web::Area;

const ASKS_EVERY: Duration = Duration::from_millis(500);
const STARTS_WITHIN: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct OnMac {
    air: Option<AirPlay>,
    window: isize,
    runs: Option<Task<()>>,
    closed: u32,
    _hears: Option<Task<()>>,
}

impl Global for OnMac {}

pub fn closed(cx: &App) -> u32 {
    cx.try_global::<OnMac>().map_or(0, |mac| mac.closed)
}

fn made<'a>(window: &Window, cx: &'a mut App) -> Option<&'a mut OnMac> {
    let number = number_of(window).filter(|_| !crate::hidden())?;
    let now = cx.default_global::<OnMac>();
    if now.runs.is_none() && (now.air.is_none() || now.window != number) {
        let (post, mut news) = crate::system::post::<ListClosed>();
        let air = AirPlay::new(number, post).inspect_err(|why| eprintln!("airplay: {why}")).ok()?;
        let hears = cx.spawn(async move |cx| {
            while news.next().await.is_some() {
                cx.update(|cx| {
                    cx.default_global::<OnMac>().closed += 1;
                    cx.refresh_windows();
                });
            }
        });
        let now = cx.default_global::<OnMac>();
        (now.air, now.window, now._hears) = (Some(air), number, Some(hears));
    }
    Some(cx.default_global::<OnMac>())
}

pub fn lay(area: Area, window: &Window, cx: &mut App) {
    if let Some(air) = made(window, cx).and_then(|mac| mac.air.as_ref()) {
        air.lay(area);
    }
}

pub fn hide(cx: &mut App) {
    if let Some(air) = &cx.default_global::<OnMac>().air {
        air.hide();
    }
}

pub fn open_list(window: &Window, cx: &mut App) {
    if let Some(air) = made(window, cx).and_then(|mac| mac.air.as_ref()) {
        air.open_list();
    }
}

fn word(cx: &mut App) -> Option<Word> {
    cx.default_global::<OnMac>().air.as_mut().map(AirPlay::word)
}

fn follow(orders: &Orders, cx: &mut App) {
    if let Some(air) = &mut cx.default_global::<OnMac>().air
        && let Err(why) = air.follow(orders)
    {
        eprintln!("airplay: {why}");
    }
}

pub fn runs(cx: &mut App) {
    let yoru = here(cx).read(cx).yoru().clone();
    let mac = cx.default_global::<OnMac>();
    if let Some(air) = &mut mac.air {
        air.stop();
    }
    let runs = cx.spawn(async move |cx| {
        let _awake = cx.background_executor().prevent_app_nap("AirPlay");
        let begun = Instant::now();
        let mut lived = false;
        while let Some(word) = cx.update(word) {
            let yoru = yoru.clone();
            match away("telling about AirPlay", move || yoru.tell_airplay(&word)).await {
                Ok(Ok(orders)) => {
                    lived |= !orders.over;
                    cx.update(|cx| follow(&orders, cx));
                    if orders.over && (lived || begun.elapsed() > STARTS_WITHIN) {
                        break;
                    }
                }
                Ok(Err(fault)) => eprintln!("airplay: {}", fault.words),
                Err(_) => break,
            }
            cx.background_executor().timer(ASKS_EVERY).await;
        }
        cx.update(|cx| cx.default_global::<OnMac>().runs = None);
    });
    cx.default_global::<OnMac>().runs = Some(runs);
}
