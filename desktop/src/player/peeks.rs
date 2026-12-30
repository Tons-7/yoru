use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::ensure;
use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::{Context, RenderImage, Task, WeakEntity};
use image::{Frame, RgbaImage, imageops};

use super::errands::away;
use crate::images::{paintable, whole};
use crate::server::Client;
use crate::server::stream::Sheet;
use crate::state::store::here;
use crate::video::preview::{Arrived, Episode, Preview, Previews, Still};

const SOON: Duration = Duration::from_millis(1500);
const LATER: Duration = Duration::from_secs(15);
const HIDDEN: Duration = Duration::from_secs(1);
const AT_FIRST: Duration = Duration::from_secs(20);
const TRIES: u32 = 8;
const WHOLE: i64 = -1;

struct Held {
    sheet: Sheet,
    picture: RgbaImage,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum From {
    Sheet(u32),
    Film(u64),
}

pub struct Peeks {
    stream: String,
    held: Option<Held>,
    own: Option<Previews>,
    looking: bool,
    cell: Option<(From, Arc<RenderImage>)>,
    _asking: Task<()>,
    _hearing: Task<()>,
}

fn version(sheet: &Sheet) -> i64 {
    if sheet.partial { sheet.version } else { WHOLE }
}

fn cell_at(sheet: &Sheet, seconds: f64) -> Option<u32> {
    if !sheet.ready || sheet.interval <= 0. || sheet.count <= 0 || !seconds.is_finite() {
        return None;
    }
    let cell = ((seconds / sheet.interval).max(0.) as i64).min(sheet.count - 1);
    let there = !sheet.partial || sheet.have.as_bytes().get(cell as usize) == Some(&b'1');
    there.then_some(cell as u32)
}

fn fits(sheet: &Sheet, size: (u32, u32)) -> bool {
    let all = [sheet.columns, sheet.rows, sheet.width, sheet.height];
    all.iter().all(|side| (1..=4096).contains(side))
        && sheet.count <= sheet.columns * sheet.rows
        && sheet.columns * sheet.width <= i64::from(size.0)
        && sheet.rows * sheet.height <= i64::from(size.1)
}

fn cut(held: &Held, cell: u32) -> RgbaImage {
    let (columns, width, height) = (held.sheet.columns as u32, held.sheet.width as u32, held.sheet.height as u32);
    let (left, top) = (cell % columns * width, cell / columns * height);
    imageops::crop_imm(&held.picture, left, top, width, height).to_image()
}

fn fetch(yoru: &Client, stream: &str, sheet: Sheet) -> anyhow::Result<Held> {
    let raw = yoru.thumbnail_sheet(stream, version(&sheet)).map_err(|fault| anyhow::anyhow!("{}", fault.words))?;
    let picture = whole(&raw.bytes)?;
    ensure!(fits(&sheet, picture.dimensions()), "the preview pictures have another size");
    Ok(Held { sheet, picture })
}

async fn follow(peeks: WeakEntity<Peeks>, stream: String, yoru: Client, cx: &mut gpui::AsyncApp) {
    let begun = Instant::now();
    let (mut missing, mut shown) = (0, None);
    loop {
        while cx.update(|cx| here(cx).read(cx).hidden()) {
            cx.background_executor().timer(HIDDEN).await;
        }
        let ask = {
            let (yoru, stream) = (yoru.clone(), stream.clone());
            move || yoru.thumbnails(&stream)
        };
        let Ok(told) = away("player previews", ask).await else { return };
        let mut pause = LATER;
        match told {
            Err(fault) if fault.status != 404 => {}
            Ok(sheet) if sheet.interval > 0. => {
                missing = 0;
                if sheet.working || !sheet.ready && begun.elapsed() < AT_FIRST {
                    pause = SOON;
                }
                if sheet.ready && shown != Some(version(&sheet)) {
                    let (partial, now) = (sheet.partial, version(&sheet));
                    let (yoru, stream) = (yoru.clone(), stream.clone());
                    let Ok(held) = away("player previews", move || fetch(&yoru, &stream, sheet)).await else { return };
                    match held {
                        Ok(held) => {
                            shown = Some(now);
                            if peeks.update(cx, |peeks, cx| peeks.show(held, cx)).is_err() || !partial {
                                return;
                            }
                        }
                        Err(why) => {
                            eprintln!("preview pictures: {why:#}");
                            missing += 1;
                            pause = LATER;
                        }
                    }
                }
            }
            _ => missing += 1,
        }
        if missing > TRIES || peeks.upgrade().is_none() {
            return;
        }
        cx.background_executor().timer(pause).await;
    }
}

impl Peeks {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.on_release(|peeks, cx| {
            if let Some((_, old)) = peeks.cell.take() {
                cx.drop_image(old, None);
            }
        })
        .detach();
        Self {
            stream: String::new(),
            held: None,
            own: None,
            looking: false,
            cell: None,
            _asking: Task::ready(()),
            _hearing: Task::ready(()),
        }
    }

    pub fn of(&mut self, stream: &str, film: Option<Episode>, cx: &mut Context<Self>) {
        if self.stream == stream {
            return;
        }
        self.play(film.filter(|_| !stream.is_empty()), cx);
        self.stream = stream.into();
        self.held = None;
        self.let_go(cx);
        self._asking = if stream.is_empty() {
            Task::ready(())
        } else {
            let (stream, yoru) = (self.stream.clone(), here(cx).read(cx).yoru().clone());
            cx.spawn(async move |peeks, cx| follow(peeks, stream, yoru, cx).await)
        };
        cx.notify();
    }

    fn show(&mut self, held: Held, cx: &mut Context<Self>) {
        self.held = Some(held);
        self.let_go(cx);
        cx.notify();
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if let Some((_, old)) = self.cell.take() {
            cx.defer(move |cx| cx.drop_image(old, None));
        }
    }

    fn play(&mut self, film: Option<Episode>, cx: &mut Context<Self>) {
        (self.own, self.looking, self._hearing) = (None, false, Task::ready(()));
        let Some(film) = film else { return };
        let (tell, mut told) = unbounded();
        let made = Previews::open(film, move || {
            let _ = tell.unbounded_send(());
        });
        match made {
            Ok(own) => self.own = Some(own),
            Err(why) => return eprintln!("preview pictures: {why:#}"),
        }
        self._hearing = cx.spawn(async move |peeks, cx| {
            let mut said = None;
            while told.next().await.is_some() {
                let trouble = peeks.update(cx, |peeks, cx| {
                    cx.notify();
                    peeks.own.as_ref().and_then(Previews::trouble)
                });
                let Ok(trouble) = trouble else { return };
                if trouble.is_some() && trouble != said {
                    eprintln!("preview pictures: {}", trouble.as_deref().unwrap_or_default());
                    said = trouble;
                }
            }
        });
    }

    pub fn arrived(&self, parts: &Arrived, calm: bool) {
        if let Some(own) = &self.own {
            own.set_arrived(parts.clone());
            own.set_calm(calm);
        }
    }

    pub fn rest(&mut self) {
        if std::mem::take(&mut self.looking)
            && let Some(own) = &self.own
        {
            own.rest();
        }
    }

    pub fn at(&mut self, seconds: f64, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        self.looking = true;
        let (still, exact) = match self.own.as_ref().map(|own| own.want(seconds)) {
            Some(Preview::Ready(still)) => (Some(still), true),
            Some(Preview::Soon(still) | Preview::Away(still)) => (still, false),
            None => (None, false),
        };
        let cell = self.held.as_ref().and_then(|held| cell_at(&held.sheet, seconds)).filter(|_| !exact);
        let from = match (cell, &still) {
            (Some(cell), _) => From::Sheet(cell),
            (None, Some(still)) => From::Film(still.at.to_bits()),
            (None, None) => return None,
        };
        if self.cell.as_ref().is_none_or(|(shown, _)| *shown != from) {
            let picture = match (cell, still) {
                (Some(cell), _) => paintable(cut(self.held.as_ref()?, cell)),
                (None, still) => whole_still(still.as_deref()?)?,
            };
            self.let_go(cx);
            self.cell = Some((from, picture));
        }
        self.cell.as_ref().map(|(_, picture)| picture.clone())
    }
}

fn whole_still(still: &Still) -> Option<Arc<RenderImage>> {
    let picture = RgbaImage::from_raw(still.width, still.height, still.pixels.clone())?;
    Some(Arc::new(RenderImage::new([Frame::new(picture)])))
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    fn sheet() -> Sheet {
        Sheet { ready: true, interval: 10., columns: 3, rows: 2, count: 5, width: 4, height: 2, ..Sheet::default() }
    }

    #[test]
    fn each_moment_has_its_own_picture() {
        let sheet = sheet();
        let cells = [-5., 0., 9.9, 10., 49., 4000.].map(|at| cell_at(&sheet, at));
        assert_eq!(cells, [Some(0), Some(0), Some(0), Some(1), Some(4), Some(4)]);
        assert_eq!(cell_at(&sheet, f64::NAN), None);
        assert_eq!(cell_at(&Sheet { ready: false, ..sheet.clone() }, 5.), None);
        assert_eq!(cell_at(&Sheet { interval: 0., ..sheet.clone() }, 5.), None);
        assert_eq!(cell_at(&Sheet { count: 0, ..sheet }, 5.), None);
    }

    #[test]
    fn a_part_that_has_not_arrived_shows_none() {
        let sheet = Sheet { partial: true, have: "101".into(), ..sheet() };
        assert_eq!([0., 10., 20., 30.].map(|at| cell_at(&sheet, at)), [Some(0), None, Some(2), None]);
    }

    #[test]
    fn a_sheet_of_another_size_is_refused() {
        let good = sheet();
        assert!(fits(&good, (12, 4)));
        assert!(!fits(&good, (11, 4)) && !fits(&good, (12, 3)));
        assert!(!fits(&Sheet { count: 7, ..good.clone() }, (12, 4)));
        assert!(!fits(&Sheet { width: 0, ..good.clone() }, (12, 4)));
        assert!(!fits(&Sheet { columns: i64::MAX, ..good }, (12, 4)));
    }

    #[test]
    fn the_right_part_is_cut_out() {
        let picture = RgbaImage::from_fn(12, 4, |x, y| Rgba([(x / 4) as u8, (y / 2) as u8, 0, 255]));
        let held = Held { sheet: sheet(), picture };
        let part = cut(&held, 4);
        assert_eq!(part.dimensions(), (4, 2));
        assert!(part.pixels().all(|pixel| pixel.0[..2] == [1, 1]));
    }
}
