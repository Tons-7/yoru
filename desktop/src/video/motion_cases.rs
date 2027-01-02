use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::Frames;
use super::av::Look;
use super::extras_cases::read;
use super::film::{Bright, Film};
use super::flow::{Kept, Shot};
use super::gpu::Gpu;
use super::light_math::to_pq;
use super::smooth::{Due, Files, Picture, Smooth, Stage, Status, Wish};

const SIZE: (usize, usize) = (1920, 1080);
const FPS: f64 = 24.;
const FRAMES: u64 = 40;
const AHEAD: f64 = 3.;
const SIDE: usize = 200;
const TOP: usize = 400;
const STEP: f64 = 24.;
const LONGEST: Duration = Duration::from_secs(90);
const BREATH: Duration = Duration::from_millis(2);
const SCREEN: Bright = Bright { white: 200., peak: 1000. };

fn left(at: f64) -> f64 {
    100. + STEP * at * FPS
}

fn coded(nits: f64) -> u16 {
    (64. + 876. * to_pq(nits)).round() as u16
}

fn shot(at: f64) -> Shot {
    let (from, lamp) = (left(at).round() as usize, coded(1000.));
    let light = (0..SIZE.0 * SIZE.1).map(|place| {
        let (x, y) = (place % SIZE.0, place / SIZE.0);
        let inside = (from..from + SIDE).contains(&x) && (TOP..TOP + SIDE).contains(&y);
        if inside { lamp } else { coded(60. + 40. * ((x / 48 + y / 48) % 2) as f64) }
    });
    let grey = vec![512u16; SIZE.0 / 2 * SIZE.1 / 2];
    let bytes = |plane: Vec<u16>| plane.into_iter().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let planes = [bytes(light.collect()), bytes(grey.clone()), bytes(grey)];
    let (wide, high) = (SIZE.0 as i32, SIZE.1 as i32);
    let look = Look {
        at,
        lasts: 1. / FPS,
        width: wide,
        height: high,
        shown_width: wide,
        shown_height: high,
        shape: 1.,
        depth: 10,
        chroma_x: 1,
        chroma_y: 1,
        matrix: 9,
        primaries: 9,
        transfer: 16,
        planes: [planes[0].as_ptr(), planes[1].as_ptr(), planes[2].as_ptr()],
        strides: [wide * 2, wide, wide],
        ..unsafe { std::mem::zeroed() }
    };
    Shot::new(Kept::Planes(planes), look)
}

fn half(bytes: &[u8]) -> f64 {
    let bits = u16::from_le_bytes([bytes[0], bytes[1]]);
    let (sign, lift, rest) = (bits >> 15, bits >> 10 & 31, (bits & 1023) as f64);
    let size = if lift == 0 { rest / 1024. / 16384. } else { (1. + rest / 1024.) * 2f64.powi(lift as i32 - 15) };
    if sign == 1 { -size } else { size }
}

fn lamp(gpu: &Gpu, picture: &Picture, deep: bool) -> (f64, f64) {
    let (bytes, each) = (read(gpu, picture.view()), if deep { 8 } else { 4 });
    assert_eq!(bytes.len(), SIZE.0 * SIZE.1 * each);
    let row = (TOP + SIDE / 2) * SIZE.0;
    let green = |x: usize| {
        let pixel = &bytes[(row + x) * each..];
        if deep { half(&pixel[2..]) } else { pixel[1] as f64 / 255. }
    };
    let row: Vec<f64> = (0..SIZE.0).map(green).collect();
    let most = row.iter().copied().fold(0., f64::max);
    let lit: Vec<usize> = (0..SIZE.0).filter(|x| row[*x] > most * 0.85).collect();
    (row[lit[lit.len() / 2]], lit.iter().sum::<usize>() as f64 / lit.len() as f64 - (SIDE - 1) as f64 / 2.)
}

fn play(gpu: &Gpu, files: Files, bright: Option<Bright>, letters: bool) -> (Vec<(f64, f64, f64)>, Status) {
    let wish = Wish { on: true, screen: 120., bright, letters, ..Wish::default() };
    let smooth = Smooth::open(gpu, files, wish, |gpu| Ok(Frames(Film::new(gpu)?))).unwrap();
    let (feeder, began) = (smooth.feeder(), Instant::now());
    let mut turn = 0;
    while smooth.status().stage != Stage::On {
        assert!(began.elapsed() < LONGEST, "{:?}", smooth.status());
        assert!(!matches!(smooth.status().stage, Stage::Failed(_) | Stage::Slow), "{:?}", smooth.status());
        turn += 1;
        for at in 0..3 {
            feeder.give(turn, at as f64 / FPS, 1. / FPS, shot(at as f64 / FPS));
        }
        smooth.due(turn, 0.);
        std::thread::sleep(Duration::from_millis(100));
    }
    turn += 1;
    let shots: Vec<Shot> = (0..FRAMES).map(|at| shot(at as f64 / FPS)).collect();
    let (mut shots, mut seen, mut count) = (shots.into_iter().peekable(), Vec::new(), 0);
    let start = Instant::now();
    let now = || start.elapsed().as_secs_f64() - AHEAD / FPS;
    while now() < (FRAMES - 4) as f64 / FPS {
        while let Some(shot) = shots.next_if(|shot| shot.look.at < now() + AHEAD / FPS) {
            feeder.give(turn, shot.look.at, shot.look.lasts, shot);
        }
        if let Due::Show(entry) = smooth.due(turn, now().max(0.)) {
            count += entry.made as usize;
            if entry.made && count.is_multiple_of(7) {
                entry.picture.finish(gpu, &mut None).unwrap();
                let (most, place) = lamp(gpu, &entry.picture, bright.is_some());
                seen.push((entry.at, most, place));
            }
        }
        std::thread::sleep(BREATH);
    }
    eprintln!("{bright:?} letters {letters}: {count} made, {}", smooth.status().text());
    (seen, smooth.status())
}

#[test]
fn hdr_films_are_made_smooth_with_their_full_light() {
    let Some(folder) = std::env::var_os("YORU_FLYHIGH").map(PathBuf::from) else { return };
    let Ok(gpu) = Gpu::open() else { return };
    let tuning = std::env::temp_dir().join("yoru-motion-cases");
    for (bright, letters, want) in [(Some(SCREEN), false, 2.008), (Some(SCREEN), true, 2.008), (None, false, 1.)] {
        let (seen, status) = play(&gpu, Files::in_folder(&folder, tuning.clone()), bright, letters);
        assert_eq!((status.stage, status.deep), (Stage::On, bright.is_some()));
        assert!(seen.len() >= 3, "only {} pictures", seen.len());
        for (at, most, place) in &seen {
            assert!((most - want).abs() < want * 0.05, "{at}: {most} is not {want}");
            assert!((place - left(*at)).abs() < 4., "{at}: {place} is not {}", left(*at));
        }
    }
}
