//! Tuning memory: turns learned tunes into relay presets for new frequencies.
//! No I/O here, so the same code runs on the ESP32 and in tools/tune_sim.
//! Design: docs/tuning-memory.md.
//!
//! Each learned tune (frequency + relay setting) is turned back into the
//! antenna impedance that the L network matched. Impedances are interpolated
//! across frequency, and the relay setting that best matches the estimate is
//! found by trying all 32,768 settings. f32 throughout: the ESP32 has a
//! single-precision FPU.

#![allow(dead_code)]

use std::f32::consts::PI;
use std::ops::{Add, Div, Mul, Sub};

// ------------------------------------------------------------ complex numbers

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Cx {
    pub re: f32,
    pub im: f32,
}

pub const fn cx(re: f32, im: f32) -> Cx {
    Cx { re, im }
}

impl Add for Cx {
    type Output = Cx;
    fn add(self, o: Cx) -> Cx {
        cx(self.re + o.re, self.im + o.im)
    }
}
impl Sub for Cx {
    type Output = Cx;
    fn sub(self, o: Cx) -> Cx {
        cx(self.re - o.re, self.im - o.im)
    }
}
impl Mul for Cx {
    type Output = Cx;
    fn mul(self, o: Cx) -> Cx {
        cx(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
}
impl Div for Cx {
    type Output = Cx;
    fn div(self, o: Cx) -> Cx {
        let d = o.re * o.re + o.im * o.im;
        cx((self.re * o.re + self.im * o.im) / d, (self.im * o.re - self.re * o.im) / d)
    }
}
impl Cx {
    pub fn inv(self) -> Cx {
        cx(1.0, 0.0) / self
    }
    pub fn abs(self) -> f32 {
        (self.re * self.re + self.im * self.im).sqrt()
    }
}

// ------------------------------------------------------------ the tuner

pub const Z0: f32 = 50.0;

/// A relay setting: inductor bits, capacitor bits (bit 0 = smallest), and
/// whether the capacitors are on the output (antenna) side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Setting {
    pub ind: u8,
    pub cap: u8,
    pub c_out: bool,
}

/// Element values of the tuner, smallest first.
#[derive(Clone, Debug)]
pub struct Network {
    pub l_nh: [f32; 7],
    pub c_pf: [f32; 7],
    /// Inductance left in circuit with all inductors shorted (wiring), nH.
    pub l_min_nh: f32,
    /// Capacitance across the network with all capacitors off (relays, wiring), pF.
    pub c_min_pf: f32,
}

impl Default for Network {
    /// The N7DDC base model (docs/hardware-reference.md), no strays.
    fn default() -> Self {
        Network {
            l_nh: [50.0, 100.0, 220.0, 450.0, 1000.0, 2200.0, 4400.0],
            c_pf: [10.0, 22.0, 47.0, 100.0, 220.0, 470.0, 1000.0],
            l_min_nh: 0.0,
            c_min_pf: 0.0,
        }
    }
}

impl Network {
    pub fn l_h(&self, ind: u8) -> f32 {
        let nh: f32 = (0..7).filter(|b| ind & (1 << b) != 0).map(|b| self.l_nh[b]).sum();
        (nh + self.l_min_nh) * 1e-9
    }

    pub fn c_f(&self, cap: u8) -> f32 {
        let pf: f32 = (0..7).filter(|b| cap & (1 << b) != 0).map(|b| self.c_pf[b]).sum();
        (pf + self.c_min_pf) * 1e-12
    }

    /// Impedance the transmitter sees with `z_load` on the antenna side.
    pub fn z_in(&self, s: Setting, f_hz: f32, z_load: Cx) -> Cx {
        let w = 2.0 * PI * f_hz;
        let zl = cx(0.0, w * self.l_h(s.ind));
        let yc = cx(0.0, w * self.c_f(s.cap));
        if s.c_out {
            zl + (z_load.inv() + yc).inv()
        } else {
            ((zl + z_load).inv() + yc).inv()
        }
    }

    /// The load this setting matches perfectly to 50 Ω at `f_hz`: the
    /// antenna impedance implied by a finished tune.
    pub fn z_matched(&self, s: Setting, f_hz: f32) -> Cx {
        let w = 2.0 * PI * f_hz;
        let zl = cx(0.0, w * self.l_h(s.ind));
        let yc = cx(0.0, w * self.c_f(s.cap));
        if s.c_out {
            ((cx(Z0, 0.0) - zl).inv() - yc).inv()
        } else {
            (cx(1.0 / Z0, 0.0) - yc).inv() - zl
        }
    }

    /// The setting with the lowest SWR into `z_load`, trying all of them.
    pub fn best_setting(&self, f_hz: f32, z_load: Cx) -> (Setting, f32) {
        let w = 2.0 * PI * f_hz;
        let xl: Vec<f32> = (0..128u8).map(|i| w * self.l_h(i)).collect();
        let bc: Vec<f32> = (0..128u8).map(|c| w * self.c_f(c)).collect();
        let yload = z_load.inv();
        let mut best = (Setting::default(), f32::MAX);
        for c_out in [false, true] {
            for ind in 0..128u8 {
                let zl = cx(0.0, xl[ind as usize]);
                let zs = zl + z_load; // C on input: L in series with the load first
                for cap in 0..128u8 {
                    let yc = cx(0.0, bc[cap as usize]);
                    let zin = if c_out { zl + (yload + yc).inv() } else { (zs.inv() + yc).inv() };
                    let g = gamma(zin);
                    if g < best.1 {
                        best = (Setting { ind, cap, c_out }, g);
                    }
                }
            }
        }
        (best.0, swr_from_gamma(best.1))
    }

    pub fn swr(&self, s: Setting, f_hz: f32, z_load: Cx) -> f32 {
        swr_from_gamma(gamma(self.z_in(s, f_hz, z_load)))
    }
}

/// Reflection coefficient against 50 Ω.
pub fn to_gamma(z: Cx) -> Cx {
    (z - cx(Z0, 0.0)) / (z + cx(Z0, 0.0))
}

/// Impedance from a reflection coefficient.
pub fn from_gamma(g: Cx) -> Cx {
    cx(Z0, 0.0) * (cx(1.0, 0.0) + g) / (cx(1.0, 0.0) - g)
}

/// |reflection coefficient| against 50 Ω.
pub fn gamma(z: Cx) -> f32 {
    ((z - cx(Z0, 0.0)) / (z + cx(Z0, 0.0))).abs()
}

pub fn swr_from_gamma(g: f32) -> f32 {
    if g >= 0.999 {
        999.0
    } else {
        (1.0 + g) / (1.0 - g)
    }
}

// ------------------------------------------------------------ bands and cells

pub struct Band {
    pub name: &'static str,
    pub low_hz: u32,
    pub high_hz: u32,
}

pub const BANDS: &[Band] = &[
    Band { name: "160m", low_hz: 1_800_000, high_hz: 2_000_000 },
    Band { name: "80m", low_hz: 3_500_000, high_hz: 4_000_000 },
    Band { name: "60m", low_hz: 5_250_000, high_hz: 5_450_000 },
    Band { name: "40m", low_hz: 7_000_000, high_hz: 7_300_000 },
    Band { name: "30m", low_hz: 10_100_000, high_hz: 10_150_000 },
    Band { name: "20m", low_hz: 14_000_000, high_hz: 14_350_000 },
    Band { name: "17m", low_hz: 18_068_000, high_hz: 18_168_000 },
    Band { name: "15m", low_hz: 21_000_000, high_hz: 21_450_000 },
    Band { name: "12m", low_hz: 24_890_000, high_hz: 24_990_000 },
    Band { name: "10m", low_hz: 28_000_000, high_hz: 29_700_000 },
    Band { name: "6m", low_hz: 50_000_000, high_hz: 54_000_000 },
];

pub const CELL_HZ: u32 = 3_000;

pub fn band_index(f_hz: u32) -> Option<usize> {
    BANDS.iter().position(|b| (b.low_hz..=b.high_hz).contains(&f_hz))
}

/// (band, cell) for a frequency; cells are 3 kHz wide from the band's lower edge.
pub fn cell_of(f_hz: u32) -> Option<(usize, u16)> {
    let b = band_index(f_hz)?;
    Some((b, ((f_hz - BANDS[b].low_hz) / CELL_HZ) as u16))
}

pub fn cell_centre_hz(band: usize, cell: u16) -> u32 {
    BANDS[band].low_hz + cell as u32 * CELL_HZ + CELL_HZ / 2
}

// ------------------------------------------------------------ learned points

#[derive(Clone, Debug)]
pub struct Learned {
    pub f_hz: u32,
    pub setting: Setting,
    /// SWR at the end of the tune.
    pub swr: f32,
    /// Larger = more recent.
    pub age: u32,
}

/// How a preset was worked out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Method {
    /// Copy the relay setting of the nearest learned point (the plain idea).
    NearestRelays,
    /// Nearest point's antenna impedance, re-solved for the new frequency.
    NearestImpedance,
    /// Straight line in R and X between the two learned points either side
    /// (nearest two when outside them).
    LinearImpedance,
    /// Straight line in the reflection coefficient's magnitude and phase
    /// between the same two points. Feed-line length turns into a phase that
    /// changes steadily with frequency, which this follows.
    LinearGamma,
    /// Antenna model fitted to the nearest points: R = r0 + r1*f,
    /// X = a*f + c - b/f (a series-resonant antenna plus an offset).
    ModelFit,
}

pub struct Preset {
    pub setting: Setting,
    /// SWR this setting gives into the estimated impedance (a confidence hint).
    pub predicted_swr: f32,
    pub z_est: Cx,
}

/// The preset for `f_hz` from points learned in the same band.
pub fn preset(net: &Network, points: &[Learned], f_hz: u32, method: Method) -> Option<Preset> {
    if points.is_empty() {
        return None;
    }
    let f = f_hz as f32;
    let mut by_dist: Vec<&Learned> = points.iter().collect();
    by_dist.sort_by(|a, b| {
        let da = (a.f_hz as f32 - f).abs();
        let db = (b.f_hz as f32 - f).abs();
        da.partial_cmp(&db).unwrap()
    });
    let z_of = |p: &Learned| net.z_matched(p.setting, p.f_hz as f32);

    if method == Method::NearestRelays {
        let p = by_dist[0];
        let z = z_of(p);
        return Some(Preset { setting: p.setting, predicted_swr: net.swr(p.setting, f, z), z_est: z });
    }

    let z = match method {
        Method::NearestImpedance => z_of(by_dist[0]),
        Method::LinearImpedance | Method::LinearGamma => {
            if points.len() == 1 {
                z_of(by_dist[0])
            } else {
                let below = points.iter().filter(|p| p.f_hz <= f_hz).max_by_key(|p| p.f_hz);
                let above = points.iter().filter(|p| p.f_hz > f_hz).min_by_key(|p| p.f_hz);
                let (a, b) = match (below, above) {
                    (Some(a), Some(b)) => (a, b),
                    _ => (by_dist[0], by_dist[1]),
                };
                let (za, zb) = (z_of(a), z_of(b));
                let (fa, fb) = (a.f_hz as f32, b.f_hz as f32);
                if (fb - fa).abs() < 1.0 {
                    za
                } else {
                    let t = (f - fa) / (fb - fa);
                    if method == Method::LinearImpedance {
                        za + (zb - za) * cx(t, 0.0)
                    } else {
                        let (ga, gb) = (to_gamma(za), to_gamma(zb));
                        let (ma, pa) = (ga.abs(), ga.im.atan2(ga.re));
                        let (mb, pb) = (gb.abs(), gb.im.atan2(gb.re));
                        let mut dp = pb - pa;
                        while dp > PI {
                            dp -= 2.0 * PI;
                        }
                        while dp < -PI {
                            dp += 2.0 * PI;
                        }
                        let m = (ma + (mb - ma) * t).clamp(0.0, 0.995);
                        let ph = pa + dp * t;
                        from_gamma(cx(m * ph.cos(), m * ph.sin()))
                    }
                }
            }
        }
        Method::ModelFit => {
            let near: Vec<&Learned> = by_dist.iter().take(5).copied().collect();
            fit_model(&near.iter().map(|p| (p.f_hz as f32, z_of(p))).collect::<Vec<_>>(), f)
        }
        Method::NearestRelays => unreachable!(),
    };
    let (setting, predicted_swr) = net.best_setting(f, z);
    Some(Preset { setting, predicted_swr, z_est: z })
}

/// Least-squares antenna model through (f, Z) points, evaluated at `f`.
/// Uses as many terms as the points support: 1 point = constant,
/// 2 = R linear and X = a*f - b/f, 3+ = X gets a constant term too.
/// Frequencies are scaled to the target to keep f32 well conditioned.
fn fit_model(pts: &[(f32, Cx)], f: f32) -> Cx {
    match pts.len() {
        0 => cx(Z0, 0.0),
        1 => pts[0].1,
        n => {
            let u: Vec<f32> = pts.iter().map(|p| p.0 / f).collect(); // target at u = 1
            // R: straight line in u.
            let r = lstsq(&u.iter().map(|&x| vec![1.0, x]).collect::<Vec<_>>(), &pts.iter().map(|p| p.1.re).collect::<Vec<_>>());
            let r_at = r.map(|c| c[0] + c[1]).unwrap_or(pts[0].1.re);
            // X: a*u - b/u (+ c with 3 or more points).
            let rows: Vec<Vec<f32>> = u.iter().map(|&x| if n >= 3 { vec![x, -1.0 / x, 1.0] } else { vec![x, -1.0 / x] }).collect();
            let x = lstsq(&rows, &pts.iter().map(|p| p.1.im).collect::<Vec<_>>());
            let x_at = x.map(|c| c[0] - c[1] + c.get(2).copied().unwrap_or(0.0)).unwrap_or(pts[0].1.im);
            cx(r_at.max(1.0), x_at)
        }
    }
}

/// Ordinary least squares by the normal equations (at most 3 unknowns).
fn lstsq(rows: &[Vec<f32>], y: &[f32]) -> Option<Vec<f32>> {
    let k = rows.first()?.len();
    let mut a = vec![vec![0.0f64; k + 1]; k];
    for (row, &yy) in rows.iter().zip(y) {
        for i in 0..k {
            for j in 0..k {
                a[i][j] += (row[i] * row[j]) as f64;
            }
            a[i][k] += (row[i] * yy) as f64;
        }
    }
    // Gaussian elimination with partial pivoting.
    for col in 0..k {
        let piv = (col..k).max_by(|&i, &j| a[i][col].abs().partial_cmp(&a[j][col].abs()).unwrap())?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        for i in 0..k {
            if i != col {
                let m = a[i][col] / a[col][col];
                for j in col..=k {
                    a[i][j] -= m * a[col][j];
                }
            }
        }
    }
    Some((0..k).map(|i| (a[i][k] / a[i][i]) as f32).collect())
}

// ------------------------------------------------------------ calibration

/// One tune into a known load (a 50 Ω dummy load, or a 100 Ω / 25 Ω one):
/// the frequency, the setting the autotune finished on, and the load.
#[derive(Clone, Debug)]
pub struct CalPoint {
    pub f_hz: u32,
    pub setting: Setting,
    pub z_load: Cx,
}

/// Estimates the tuner's stray inductance and capacitance from tunes into
/// known loads: the strays for which those finished settings match their
/// loads best. A grid search (0-150 nH in 2 nH, 0-60 pF in 1 pF) is
/// plenty: ~2,300 candidates times a few points.
pub fn fit_strays(base: &Network, cal: &[CalPoint]) -> Network {
    let mut best = (base.clone(), f32::MAX);
    for l in (0..=75).map(|i| i as f32 * 2.0) {
        for c in (0..=60).map(|i| i as f32) {
            let net = Network { l_min_nh: l, c_min_pf: c, ..base.clone() };
            let cost: f32 = cal.iter().map(|p| gamma(net.z_in(p.setting, p.f_hz as f32, p.z_load)).powi(2)).sum();
            if cost < best.1 {
                best = (net, cost);
            }
        }
    }
    best.0
}

// ------------------------------------------------------------ finishing the tune

/// Coordinate search from `start`: step the inductor and capacitor values up
/// and down (and try the other capacitor side), keeping any change that
/// lowers the measured SWR, until nothing helps or SWR <= `good`.
/// `measure` does one relay change plus one SWR reading on the real tuner.
/// Returns the final setting, its SWR and how many measurements it took.
pub fn local_search(start: Setting, good: f32, mut measure: impl FnMut(Setting) -> f32) -> (Setting, f32, u32) {
    let mut cur = start;
    let mut cur_swr = measure(cur);
    let mut steps = 1;
    let mut stride = 4i16;
    while cur_swr > good && steps < 200 {
        let mut improved = false;
        let candidates = [
            (stride, 0),
            (-stride, 0),
            (0, stride),
            (0, -stride),
        ];
        for (di, dc) in candidates {
            let ind = cur.ind as i16 + di;
            let cap = cur.cap as i16 + dc;
            if !(0..128).contains(&ind) || !(0..128).contains(&cap) {
                continue;
            }
            let s = Setting { ind: ind as u8, cap: cap as u8, c_out: cur.c_out };
            let v = measure(s);
            steps += 1;
            if v < cur_swr {
                cur = s;
                cur_swr = v;
                improved = true;
                break;
            }
        }
        if !improved {
            if stride > 1 {
                stride /= 2;
            } else {
                let s = Setting { c_out: !cur.c_out, ..cur };
                let v = measure(s);
                steps += 1;
                if v < cur_swr {
                    cur = s;
                    cur_swr = v;
                    stride = 4;
                } else {
                    break;
                }
            }
        }
    }
    (cur, cur_swr, steps)
}
