//! Scores the tuning memory (esp32/src/tune_memory.rs) on simulated antennas.
//!
//! For each antenna and band: "tune" at a few frequencies (the best relay
//! setting for the true antenna, like an ideal autotune), learn those, then
//! for every 3 kHz cell of the band work out a preset with each method and
//! measure the SWR it really gives on the simulated antenna.
//!
//!   cargo run --release            (from tools/tune_sim)
//!
//! The "strays" runs give the simulated tuner some wiring inductance and
//! relay capacitance that the memory doesn't know about.

#[path = "../../../esp32/src/tune_memory.rs"]
mod tune_memory;

use std::f32::consts::PI;
use tune_memory::*;

// ------------------------------------------------------------ antennas

/// Series-resonant antenna (a dipole near its resonance).
fn resonant(f: f32, f0: f32, r0: f32, q: f32) -> Cx {
    let u = f / f0;
    cx(r0 * u * u, q * r0 * (u - 1.0 / u))
}

/// `z_load` seen through `len_m` of 50 Ω coax with velocity factor `vf`
/// (lossless).
fn through_coax(z_load: Cx, f: f32, len_m: f32, vf: f32) -> Cx {
    let beta_l = 2.0 * PI * f * len_m / (299_792_458.0 * vf);
    let t = cx(0.0, beta_l.tan());
    let z0 = cx(50.0, 0.0);
    z0 * (z_load + z0 * t) / (z0 + z_load * t)
}

struct Antenna {
    name: &'static str,
    band: &'static str,
    z: Box<dyn Fn(f32) -> Cx>,
}

fn antennas() -> Vec<Antenna> {
    vec![
        Antenna { name: "40m dipole, resonant 7.15", band: "40m", z: Box::new(|f| resonant(f, 7.15e6, 65.0, 12.0)) },
        Antenna { name: "80m dipole, resonant 3.70", band: "80m", z: Box::new(|f| resonant(f, 3.70e6, 60.0, 14.0)) },
        Antenna { name: "160m inverted-L, resonant 1.85", band: "160m", z: Box::new(|f| resonant(f, 1.85e6, 25.0, 6.0)) },
        Antenna {
            name: "40m dipole on 20m via 18m coax",
            band: "20m",
            z: Box::new(|f| through_coax(resonant(f, 7.15e6, 65.0, 12.0) + cx(1800.0 * (f / 14.2e6 - 1.0).abs(), 0.0), f, 18.0, 0.66)),
        },
        Antenna {
            name: "20m dipole on 10m via 12m coax",
            band: "10m",
            z: Box::new(|f| through_coax(resonant(f, 14.2e6, 70.0, 9.0), f, 12.0, 0.66)),
        },
        Antenna { name: "6m dipole, resonant 50.4", band: "6m", z: Box::new(|f| resonant(f, 50.4e6, 70.0, 10.0)) },
    ]
}

// ------------------------------------------------------------ scoring

/// Deterministic pseudo-random numbers (no dependencies).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f32) / (1u64 << 31) as f32
    }
}

fn percentile(v: &mut [f32], p: f32) -> f32 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f32 * p).round() as usize]
}

struct Score {
    median: f32,
    p90: f32,
    under_1_5: f32,
    under_2: f32,
    search_steps: f32,
}

fn score(swrs: &mut [f32], steps: &[u32]) -> Score {
    let n = swrs.len() as f32;
    Score {
        median: percentile(swrs, 0.5),
        p90: percentile(swrs, 0.9),
        under_1_5: swrs.iter().filter(|&&s| s <= 1.5).count() as f32 / n * 100.0,
        under_2: swrs.iter().filter(|&&s| s <= 2.0).count() as f32 / n * 100.0,
        search_steps: steps.iter().sum::<u32>() as f32 / steps.len().max(1) as f32,
    }
}

/// Tunes into known loads at the middle of each band, as the start-up
/// calibration would: a 50 ohm dummy load, plus optionally 100 ohm.
fn calibrate(real: &Network, loads: &[f32]) -> Network {
    let mut cal = Vec::new();
    for b in BANDS {
        let f = (b.low_hz + b.high_hz) / 2;
        for &r in loads {
            let z = cx(r, 0.0);
            cal.push(CalPoint { f_hz: f, setting: real.best_setting(f as f32, z).0, z_load: z });
        }
    }
    fit_strays(&Network::default(), &cal)
}

fn main() {
    let methods = [Method::NearestRelays, Method::LinearImpedance, Method::LinearGamma, Method::ModelFit];
    let learn_counts = [1usize, 2, 3, 5];
    let strays = Network { l_min_nh: 40.0, c_min_pf: 15.0, ..Network::default() };
    let cal50 = calibrate(&strays, &[50.0]);
    let cal100 = calibrate(&strays, &[50.0, 100.0]);
    let scenarios: Vec<(String, Network, Network)> = vec![
        ("ideal tuner (memory model exact)".into(), Network::default(), Network::default()),
        ("tuner WITH strays (40 nH, 15 pF), memory unaware".into(), strays.clone(), Network::default()),
        (
            format!("tuner WITH strays, calibrated on 50 ohm dummy loads (fitted {:.0} nH, {:.0} pF)", cal50.l_min_nh, cal50.c_min_pf),
            strays.clone(),
            cal50,
        ),
        (
            format!("tuner WITH strays, calibrated on 50 + 100 ohm loads (fitted {:.0} nH, {:.0} pF)", cal100.l_min_nh, cal100.c_min_pf),
            strays.clone(),
            cal100,
        ),
    ];
    let only: Option<String> = std::env::args().nth(1);

    for (label, real, memory_net) in &scenarios {
        println!();
        println!("=== {label} ===");

        for ant in antennas() {
            if let Some(o) = &only {
                if !ant.band.eq_ignore_ascii_case(o) {
                    continue;
                }
            }
            let b = BANDS.iter().position(|b| b.name == ant.band).unwrap();
            let band = &BANDS[b];
            let cells = (band.high_hz - band.low_hz) / CELL_HZ + 1;
            // Score every cell on narrow bands, a sample on the wide ones.
            let step = (cells / 150).max(1);
            let freqs: Vec<u32> = (0..cells).step_by(step as usize).map(|c| band.low_hz + c * CELL_HZ + CELL_HZ / 2).collect();

            // Best possible: a full autotune at every cell.
            let mut best: Vec<f32> = freqs.iter().map(|&f| real.best_setting(f as f32, (ant.z)(f as f32)).1).collect();
            let best_score = score(&mut best, &[]);
            println!();
            println!(
                "{} ({}, {} cells, scoring {}): full autotune everywhere gives median SWR {:.2}, 90% {:.2}",
                ant.name, ant.band, cells, freqs.len(), best_score.median, best_score.p90
            );
            println!("  {:<18} {:>6} {:>8} {:>8} {:>8} {:>8} {:>12}", "method", "learn", "median", "90%", "<=1.5", "<=2.0", "search steps");

            for &n in &learn_counts {
                // Learn n frequencies spread over the band, jittered.
                let mut rng = Lcg(0x5EED ^ (n as u64) << 8 ^ b as u64);
                let learned: Vec<Learned> = (0..n)
                    .map(|i| {
                        let span = (band.high_hz - band.low_hz) as f32;
                        let pos = (i as f32 + 0.2 + 0.6 * rng.next()) / n as f32;
                        let f = band.low_hz + (span * pos) as u32;
                        let (setting, swr) = real.best_setting(f as f32, (ant.z)(f as f32));
                        Learned { f_hz: f, setting, swr, age: i as u32 }
                    })
                    .collect();

                for &m in &methods {
                    let mut swrs = Vec::with_capacity(freqs.len());
                    let mut steps = Vec::with_capacity(freqs.len());
                    for &f in &freqs {
                        let z_true = (ant.z)(f as f32);
                        let p = preset(memory_net, &learned, f, m).unwrap();
                        swrs.push(real.swr(p.setting, f as f32, z_true));
                        // Then finish with a local search on the "real" tuner.
                        let (_, _, k) = local_search(p.setting, 1.3, |s| real.swr(s, f as f32, z_true));
                        steps.push(k);
                    }
                    let s = score(&mut swrs, &steps);
                    println!(
                        "  {:<18} {:>6} {:>8.2} {:>8.2} {:>7.0}% {:>7.0}% {:>12.1}",
                        format!("{m:?}"),
                        n,
                        s.median.min(99.0),
                        s.p90.min(99.0),
                        s.under_1_5,
                        s.under_2,
                        s.search_steps
                    );
                }
            }
        }
    }
}
