//! Input calibration of the camera warp: whether the mouse turns the camera at all, how many pixels of image shift a
//! count gives, and how late the picture shows it. Pure logic on the host's clock: mouse counts in, the measured image
//! shift between consecutive source frames in, a shift to apply to a frame out.
//!
//! The picture of a streamed or captured game shows the input of `lag` ms before its arrival (the network, the encoder,
//! the game's own frame). The shift between two frames is therefore explained by the counts of the same interval moved
//! back by `lag`; the calibrator searches the lag that explains the recent shifts best and fits the gain through the
//! origin. It turns the warp on only when the fit is strong, and off at once when the mouse moved and the picture did
//! not (a menu, a map, a game whose mouse drives a cursor), or when the host says the mouse is not captured.
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CalibOptions {
    /// How far back the fit looks, in ms.
    pub window_ms: f64,
    /// The latest lag searched, in ms: a cloud stream on a slow network shows input late.
    pub max_lag_ms: f64,
    pub lag_step_ms: f64,
    /// Correlation that turns the warp on, and the one below which it turns off.
    pub on_r: f64,
    pub off_r: f64,
    /// The largest shift the warp applies, in pixels: a misfit never throws the picture across the screen.
    pub max_shift_px: f64,
}

impl Default for CalibOptions {
    fn default() -> Self {
        CalibOptions {
            window_ms: 2000.0,
            max_lag_ms: 200.0,
            lag_step_ms: 2.0,
            on_r: 0.9,
            off_r: 0.6,
            max_shift_px: 400.0,
        }
    }
}

/// What the calibrator believes now.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Calibration {
    pub on: bool,
    /// The host captured the mouse (relative input, no cursor).
    pub captured: bool,
    /// Correlation of the last fit between counts and image shifts.
    pub r: f64,
    pub lag_ms: f64,
    /// Image pixels per count, horizontal and vertical (signed: a game may invert either axis).
    pub gain_x: f64,
    pub gain_y: f64,
}

#[derive(Clone, Copy, Debug)]
struct Pair {
    t0: f64,
    t1: f64,
    sx: f64,
    sy: f64,
}

pub struct InputCalibrator {
    opts: CalibOptions,
    /// Cumulative counts at each mouse event (time, x, y), oldest first.
    mouse: VecDeque<(f64, f64, f64)>,
    pairs: VecDeque<Pair>,
    last_frame: Option<f64>,
    last_fit: f64,
    misses: u32,
    /// After a fast off, the fit only looks at pairs from here on: the ones before still say "on".
    fresh_from: f64,
    state: Calibration,
}

impl InputCalibrator {
    pub fn set_options(&mut self, opts: CalibOptions) {
        self.opts = opts;
    }

    pub fn new(opts: CalibOptions) -> InputCalibrator {
        InputCalibrator {
            opts,
            mouse: VecDeque::new(),
            pairs: VecDeque::new(),
            last_frame: None,
            last_fit: f64::NEG_INFINITY,
            misses: 0,
            fresh_from: f64::NEG_INFINITY,
            state: Calibration { captured: true, ..Calibration::default() },
        }
    }

    pub fn report(&self) -> Calibration {
        self.state
    }

    /// Mouse counts at host time `t` (relative input, as the game receives it).
    pub fn mouse(&mut self, t: f64, dx: f64, dy: f64) {
        // one NaN would stay in every count summed after it
        if !(t.is_finite() && dx.is_finite() && dy.is_finite()) {
            return;
        }
        let (x, y) = self.mouse.back().map_or((0.0, 0.0), |m| (m.1, m.2));
        if self.mouse.is_empty() {
            self.mouse.push_back((t - 1.0, 0.0, 0.0));
        }
        self.mouse.push_back((t, x + dx, y + dy));
        let keep = self.opts.window_ms + self.opts.max_lag_ms + 1000.0;
        while self.mouse.len() > 2 && self.mouse[1].0 < t - keep {
            self.mouse.pop_front();
        }
    }

    /// Whether the host has the mouse captured; released (a cursor on screen) turns the warp off at once.
    pub fn set_captured(&mut self, captured: bool) {
        self.state.captured = captured;
        if !captured {
            self.state.on = false;
        }
    }

    /// Counts between host times `a` and `b`.
    pub fn counts_between(&self, a: f64, b: f64) -> (f64, f64) {
        let (xa, ya) = self.cumulative(a);
        let (xb, yb) = self.cumulative(b);
        (xb - xa, yb - ya)
    }

    fn cumulative(&self, t: f64) -> (f64, f64) {
        let m = &self.mouse;
        if m.is_empty() || t <= m[0].0 || t.is_nan() {
            return m.front().map_or((0.0, 0.0), |e| (e.1, e.2));
        }
        if t >= m[m.len() - 1].0 {
            let e = m[m.len() - 1];
            return (e.1, e.2);
        }
        let i = m.partition_point(|e| e.0 <= t);
        let (p, q) = (m[i - 1], m[i]);
        let f = (t - p.0) / (q.0 - p.0).max(1e-9);
        (p.1 + f * (q.1 - p.1), p.2 + f * (q.2 - p.2))
    }

    /// A source frame arrived at host time `t`; `shift` is the image shift (pixels, x and y) against the previous one,
    /// None when it could not be measured (a cut, a flat picture).
    pub fn frame(&mut self, t: f64, shift: Option<(f64, f64)>) {
        if let (Some(t0), Some((sx, sy))) = (self.last_frame, shift) {
            self.check(t0, t, sx);
            self.pairs.push_back(Pair { t0, t1: t, sx, sy });
            while self.pairs.front().is_some_and(|p| p.t1 < t - self.opts.window_ms) {
                self.pairs.pop_front();
            }
        }
        self.last_frame = Some(t);
        if t - self.last_fit >= 100.0 {
            self.last_fit = t;
            self.fit();
        }
    }

    fn check(&mut self, t0: f64, t1: f64, sx: f64) {
        if !self.state.on {
            return;
        }
        let pred = self.state.gain_x * self.counts_between(t0 - self.state.lag_ms, t1 - self.state.lag_ms).0;
        if pred.abs() > 5.0 && sx.abs() < 0.3 * pred.abs() {
            self.misses += 1;
        } else {
            self.misses = 0;
        }
        if self.misses >= 2 {
            self.state.on = false;
            self.misses = 0;
            self.fresh_from = t1;
        }
    }

    fn fit(&mut self) {
        let pairs: Vec<Pair> = self.pairs.iter().copied().filter(|p| p.t0 >= self.fresh_from).collect();
        if pairs.len() < 30 {
            return;
        }
        // the lag with the smallest sum of absolute errors over all pairs: a fit that drops outliers cannot rank lags
        // (it drops what a wrong lag misses), and clipping the shifts clips the flicks, which tell the lag
        let y: Vec<f64> = pairs.iter().map(|p| p.sx).collect();
        let mut best: Option<(f64, f64)> = None; // (error, lag)
        let mut lag = 0.0;
        while lag <= self.opts.max_lag_ms {
            let x: Vec<f64> = pairs.iter().map(|p| self.counts_between(p.t0 - lag, p.t1 - lag).0).collect();
            if let Some(e) = absolute_error(&x, &y) {
                if best.is_none_or(|b| e < b.0) {
                    best = Some((e, lag));
                }
            }
            // a step of zero would never end the search
            lag += self.opts.lag_step_ms.max(0.1);
        }
        let Some((_, lag)) = best else { return };
        let x: Vec<f64> = pairs.iter().map(|p| self.counts_between(p.t0 - lag, p.t1 - lag).0).collect();
        let Some((r, gx)) = robust_fit(&x, &y) else { return };
        self.state.r = r;
        self.state.lag_ms = lag;
        self.state.gain_x = gx;
        // HACK: no vertical gain yet: borrow the horizontal one (same sensitivity), assuming the axis is not inverted
        let x: Vec<f64> = pairs.iter().map(|p| self.counts_between(p.t0 - lag, p.t1 - lag).1).collect();
        let y: Vec<f64> = pairs.iter().map(|p| p.sy).collect();
        match robust_fit(&x, &y) {
            Some((ry, gy)) if ry > self.opts.off_r => self.state.gain_y = gy,
            _ if self.state.gain_y == 0.0 => self.state.gain_y = gx,
            _ => {}
        }
        if !self.state.on && r > self.opts.on_r && self.state.captured {
            self.state.on = true;
        } else if self.state.on && r < self.opts.off_r {
            self.state.on = false;
        }
    }

    /// The shift to apply to a frame that arrived at host time `t_frame` when it is shown at `now`: the counts since
    /// the input the frame shows, through the gain. None while the warp is off.
    pub fn shift(&self, t_frame: f64, now: f64) -> Option<(f64, f64)> {
        if !self.state.on || !self.state.captured {
            return None;
        }
        let (cx, cy) = self.counts_between(t_frame - self.state.lag_ms, now);
        Some(self.through_gain(cx, cy))
    }

    /// The shift that moves an in-between at phase `t` of the source frames that arrived at `ta` and `tb` from the
    /// blend of their cameras to the camera of its own moment: the counts up to that moment less the blend of the
    /// sources' counts, through the gain. A turn that sped up or slowed down between the sources is where the two
    /// differ. None while the warp is off.
    pub fn middle_shift(&self, ta: f64, tb: f64, t: f64) -> Option<(f64, f64)> {
        self.middle(ta, tb, t).map(|m| m.0)
    }

    /// `middle_shift` and the camera's own image motion from the first source to the second.
    pub fn middle(&self, ta: f64, tb: f64, t: f64) -> Option<((f64, f64), (f64, f64))> {
        if !self.state.on || !self.state.captured {
            return None;
        }
        let lag = self.state.lag_ms;
        let (ax, ay) = self.counts_between(ta - lag, ta + t * (tb - ta) - lag);
        let (bx, by) = self.counts_between(ta - lag, tb - lag);
        Some((self.through_gain(ax - t * bx, ay - t * by), self.through_gain(bx, by)))
    }

    fn through_gain(&self, cx: f64, cy: f64) -> (f64, f64) {
        let (sx, sy) = (self.state.gain_x * cx, self.state.gain_y * cy);
        let m = (sx * sx + sy * sy).sqrt();
        let k = if m > self.opts.max_shift_px { self.opts.max_shift_px / m } else { 1.0 };
        (sx * k, sy * k)
    }
}

/// The sum of |y - g x| at the slope g through the origin that makes it smallest (the median of y / x weighted by |x|),
/// None when the counts are too few to tell a lag.
fn absolute_error(x: &[f64], y: &[f64]) -> Option<f64> {
    let total = x.iter().map(|v| v.abs()).sum::<f64>();
    if total < 50.0 {
        return None;
    }
    let mut slopes: Vec<(f64, f64)> =
        x.iter().zip(y).filter(|(a, _)| a.abs() > 1e-9).map(|(a, b)| (b / a, a.abs())).collect();
    slopes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut weight = 0.0;
    let g = slopes.iter().find(|s| {
        weight += s.1;
        weight >= 0.5 * total
    })?;
    Some(x.iter().zip(y).map(|(a, b)| (b - g.0 * a).abs()).sum())
}

/// Slope through the origin and |r| of `y` on `x`, refitted without residuals over three times the median.
fn robust_fit(x: &[f64], y: &[f64]) -> Option<(f64, f64)> {
    let sxx: f64 = x.iter().map(|v| v * v).sum();
    if x.iter().map(|v| v.abs()).sum::<f64>() < 50.0 || sxx <= 1e-9 {
        return None;
    }
    let g0 = x.iter().zip(y).map(|(a, b)| a * b).sum::<f64>() / sxx;
    let res: Vec<f64> = x.iter().zip(y).map(|(a, b)| (b - g0 * a).abs()).collect();
    let mut sorted = res.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let cut = 3.0 * sorted[sorted.len() / 2] + 0.5;
    let keep: Vec<usize> = (0..x.len()).filter(|&i| res[i] < cut).collect();
    if keep.len() < 10 {
        return None;
    }
    let (kx, ky): (Vec<f64>, Vec<f64>) = keep.iter().map(|&i| (x[i], y[i])).unzip();
    let sxx: f64 = kx.iter().map(|v| v * v).sum();
    let g = kx.iter().zip(&ky).map(|(a, b)| a * b).sum::<f64>() / sxx.max(1e-9);
    let n = kx.len() as f64;
    let (mx, my) = (kx.iter().sum::<f64>() / n, ky.iter().sum::<f64>() / n);
    let cov: f64 = kx.iter().zip(&ky).map(|(a, b)| (a - mx) * (b - my)).sum();
    let vx: f64 = kx.iter().map(|a| (a - mx).powi(2)).sum();
    let vy: f64 = ky.iter().map(|b| (b - my).powi(2)).sum();
    let r = if vx > 1e-12 && vy > 1e-12 { cov / (vx * vy).sqrt() } else { 0.0 };
    Some((r.abs(), g))
}
