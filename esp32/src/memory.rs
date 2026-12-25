//! Remembers good tunes by band and frequency, and decides when to set the
//! relays before the transmitter comes on. The maths is in tune_memory.rs,
//! the design in docs/tuning-memory.md. No I/O here, so the tests also run on
//! a PC (`cargo test` in tools/tune_sim); memory_io.rs connects it to the
//! tuner, the flash and the web API.
//!
//! The module cannot measure frequency. It is told, either as a frequency
//! (follow the radio) or only as a band (a button), and then:
//!
//! - **Recall:** once there is no RF, the relays go to the saved setting.
//! - **Learn:** the first good, steady SWR after that is saved.
//!
//! Each report allows one transmission to be learned, so a band button
//! pressed an hour ago does not collect tunes from a band the radio has moved
//! to since. A program that follows the radio repeats the frequency, which
//! keeps learning on.

use std::time::Duration;

use crate::tune_memory::{band_index, cell_of, preset, Learned, Method, Network, Setting, BANDS};

/// Saved settings kept per band; when full, see [`least_missed`].
pub const MAX_PER_BAND: usize = 24;
/// Worst SWR worth saving, x100.
const GOOD_SWR: u16 = 200;
/// A match worse than this, x100, says little about the antenna, so estimates
/// go around it where they can.
const FAIR_SWR: u16 = 150;
/// Status frames in a row (about 0.4 s each) with RF and the same relays.
const STEADY: u8 = 3;
/// Wait for the dial to stop before setting relays for a new frequency.
const SETTLE: Duration = Duration::from_millis(400);

/// Times to send a recall that the tuner, with no RF, did not carry out.
const TRIES: u8 = 3;

const FORMAT: u8 = 1;
const RECORD: usize = 12;

/// What the module has been told about the radio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tuned {
    Band(usize),
    /// Hz, in or out of a band
    Freq(u32),
}

impl Tuned {
    pub fn band(self) -> Option<usize> {
        match self {
            Tuned::Band(b) => Some(b),
            Tuned::Freq(hz) => band_index(hz),
        }
    }

    pub fn hz(self) -> u32 {
        match self {
            Tuned::Band(_) => 0,
            Tuned::Freq(hz) => hz,
        }
    }

    /// The same as far as the memory is concerned: same band button, or
    /// frequencies in one 3 kHz cell.
    fn same(self, o: Tuned) -> bool {
        match (self, o) {
            (Tuned::Freq(a), Tuned::Freq(b)) => a == b || (cell_of(a).is_some() && cell_of(a) == cell_of(b)),
            _ => self == o,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    /// 0: saved for the band, frequency not known
    pub hz: u32,
    pub setting: Setting,
    /// x100; 0 = not measured
    pub swr: u16,
    /// larger = more recent
    pub age: u32,
}

/// The parts of a status frame the memory needs.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// no RF at all and no tune running: relays may switch
    pub quiet: bool,
    /// enough RF for the SWR to mean something
    pub rf: bool,
    /// bypass, test mode, tuning or overload: nothing to learn or set
    pub hold: bool,
    pub setting: Setting,
    /// x100
    pub swr: u16,
}

/// A recall that is due; [`Job::solve`] takes a while, so run it unlocked.
pub struct Job {
    tuned: Tuned,
    points: Vec<Point>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recall {
    pub setting: Setting,
    pub from: From,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum From {
    /// saved here; SWR x100 at the time
    Saved(u16),
    /// worked out from other frequencies in the band
    Estimate,
    /// saved for the band, frequency not known
    Band,
}

#[derive(Default)]
pub struct Memory {
    bands: [Vec<Point>; BANDS.len()],
    age: u32,
    tuned: Option<Tuned>,
    /// a recall is wanted, from this time on
    recall_at: Option<Duration>,
    /// the recall sent last, until the relays are there, and times sent
    sent: Option<(Setting, u8)>,
    /// a transmission may be learned
    open: bool,
    /// the transmitter has been off since the last report, so RF belongs to it
    quiet_seen: bool,
    saved_now: bool,
    steady: Option<(Setting, u8)>,
    /// bands changed since the last take_dirty()
    dirty: u16,
    /// what happened last, for the user
    pub note: String,
}

impl Memory {
    pub fn tuned(&self) -> Option<Tuned> {
        self.tuned
    }

    pub fn points(&self, band: usize) -> &[Point] {
        &self.bands[band]
    }

    /// Everything saved as a table for a spreadsheet, by band and frequency.
    /// L and C are the parts' nominal values.
    pub fn csv(&self) -> String {
        let net = Network::default();
        let mut out = String::from("Band,Frequency (MHz),L (uH),C (pF),C side,L relays,C relays,SWR\r\n");
        for (b, band) in BANDS.iter().enumerate() {
            let mut list = self.bands[b].clone();
            list.sort_by_key(|p| p.hz);
            for p in list {
                let x = p.setting;
                let mhz = if p.hz == 0 { "whole band".into() } else { format!("{}.{:06}", p.hz / 1_000_000, p.hz % 1_000_000) };
                let swr = if p.swr == 0 { String::new() } else { format!("{:.2}", p.swr as f32 / 100.0) };
                out += &format!(
                    "{},{mhz},{:.2},{:.0},{},{},{},{swr}\r\n",
                    band.name,
                    net.l_h(x.ind) * 1e6,
                    net.c_f(x.cap) * 1e12,
                    if x.c_out { "output" } else { "input" },
                    x.ind,
                    x.cap,
                );
            }
        }
        out
    }

    /// The radio is on this band or frequency.
    pub fn report(&mut self, t: Tuned, now: Duration) {
        let moved = !self.tuned.is_some_and(|c| c.same(t));
        // A button press always recalls; a repeated frequency leaves the
        // relays alone, whatever a tune has done with them since.
        let button = matches!(t, Tuned::Band(_));
        self.tuned = Some(t);
        let Some(band) = t.band() else {
            self.open = false;
            self.recall_at = None;
            self.sent = None;
            self.note = format!("{:.3} MHz is outside the bands", t.hz() as f32 / 1e6);
            return;
        };
        self.open = true;
        if moved || button {
            self.quiet_seen = false;
            self.saved_now = false;
            self.steady = None;
            self.sent = None;
            self.recall_at = Some(if button { now } else { now + SETTLE });
            self.note = format!("{}: waiting for the transmitter to be off", BANDS[band].name);
        }
    }

    /// A tune was asked for: its result may be saved.
    pub fn arm(&mut self) {
        if self.tuned.and_then(Tuned::band).is_some() {
            self.open = true;
            self.saved_now = false;
        }
    }

    /// Look at a new status frame: learn from it, and return the recall that
    /// is due, if any. `idle`: no other command is on its way to the tuner.
    pub fn sample(&mut self, s: &Sample, idle: bool, now: Duration) -> Option<Job> {
        self.learn(s);
        self.check_sent(s, idle, now);
        let t = self.tuned?;
        let band = t.band()?;
        if !(self.recall_at.is_some_and(|at| now >= at) && s.quiet && !s.hold && idle) {
            return None;
        }
        self.recall_at = None;
        if self.bands[band].is_empty() {
            self.note = format!("{}: nothing saved yet. Transmit or tune, and a good match is saved", BANDS[band].name);
            return None;
        }
        Some(Job { tuned: t, points: self.bands[band].clone() })
    }

    /// Take the result of a [`Job`]. Returns the setting to send, or None if
    /// the relays are already there or the radio has moved on.
    pub fn recalled(&mut self, job: &Job, r: Recall, relays: Setting) -> Option<Setting> {
        let t = self.tuned.filter(|t| t.same(job.tuned))?;
        let name = BANDS[t.band()?].name;
        self.note = match r.from {
            From::Saved(0) => format!("{name}: saved setting"),
            From::Saved(swr) => format!("{name}: saved setting, SWR was {:.2}", swr as f32 / 100.0),
            From::Estimate => format!("{name}: estimated from saved settings nearby"),
            From::Band => format!("{name}: the band's saved setting"),
        };
        if r.setting == relays {
            self.sent = None;
            return None;
        }
        self.sent = Some((r.setting, self.sent.map_or(0, |(_, n)| n) + 1));
        Some(r.setting)
    }

    /// Did the last recall reach the relays? The PIC skips it when RF came on
    /// first, and a command can get lost: then recall again.
    fn check_sent(&mut self, s: &Sample, idle: bool, now: Duration) {
        let Some((want, n)) = self.sent else { return };
        if s.setting == want {
            self.sent = None;
        } else if !s.quiet {
            self.sent = Some((want, 0));
        } else if idle && !s.hold && self.recall_at.is_none() {
            if n < TRIES {
                self.recall_at = Some(now);
            } else {
                self.sent = None;
                self.note = "the tuner did not take the saved setting: its PIC firmware may need an update".into();
            }
        }
    }

    fn learn(&mut self, s: &Sample) {
        if !s.rf {
            self.steady = None;
            if s.quiet {
                self.quiet_seen = true;
                if self.saved_now {
                    self.open = false;
                    self.saved_now = false;
                }
            }
            return;
        }
        if s.hold || !self.open || !self.quiet_seen {
            self.steady = None;
            return;
        }
        let n = match self.steady {
            Some((set, n)) if set == s.setting => n.saturating_add(1),
            _ => 1,
        };
        self.steady = Some((s.setting, n));
        if n == STEADY && (100..=GOOD_SWR).contains(&s.swr) {
            self.save(s.setting, s.swr);
        } else if n == STEADY {
            self.steady = Some((s.setting, n - 1)); // look again at the next frame
        }
    }

    /// Save this setting for the present band or frequency.
    pub fn save(&mut self, setting: Setting, swr: u16) -> bool {
        let Some(t) = self.tuned else { return false };
        let Some(band) = t.band() else { return false };
        self.saved_now = true;
        self.recall_at = None;
        self.sent = None;
        self.age += 1;
        let list = &mut self.bands[band];
        let new = Point { hz: t.hz(), setting, swr, age: self.age };
        let old = list.iter_mut().find(|p| match t {
            Tuned::Band(_) => p.hz == 0,
            Tuned::Freq(hz) => p.hz != 0 && cell_of(p.hz) == cell_of(hz),
        });
        let known = old.as_ref().is_some_and(|p| p.setting == setting);
        match old {
            Some(p) => *p = new,
            None => {
                if list.len() >= MAX_PER_BAND {
                    list.swap_remove(least_missed(list));
                }
                list.push(new);
            }
        }
        if !known {
            self.dirty |= 1 << band; // the same relays again: not worth a flash write
        }
        self.note = match swr {
            0 => format!("{}: saved", BANDS[band].name),
            _ => format!("{}: saved, SWR {:.2}", BANDS[band].name, swr as f32 / 100.0),
        };
        true
    }

    /// Forget one band, or everything.
    pub fn forget(&mut self, band: Option<usize>) {
        for b in 0..BANDS.len() {
            if band.is_none_or(|x| x == b) && !self.bands[b].is_empty() {
                self.bands[b].clear();
                self.dirty |= 1 << b;
            }
        }
        self.note = match band {
            Some(b) => format!("{}: forgotten", BANDS[b].name),
            None => "all bands forgotten".into(),
        };
    }

    /// Bands to write to flash, with their contents.
    pub fn take_dirty(&mut self) -> Vec<(usize, Vec<u8>)> {
        let d = std::mem::take(&mut self.dirty);
        (0..BANDS.len()).filter(|b| d & (1 << b) != 0).map(|b| (b, encode(&self.bands[b]))).collect()
    }

    /// Writing this band to flash failed: try again later.
    pub fn mark_dirty(&mut self, band: usize) {
        self.dirty |= 1 << band;
    }

    pub fn load(&mut self, band: usize, bytes: &[u8]) -> bool {
        let Some(list) = decode(band, bytes) else { return false };
        self.age = list.iter().map(|p| p.age).fold(self.age, u32::max);
        self.bands[band] = list;
        true
    }
}

impl Job {
    /// Work out the setting. Trying every relay setting takes the ESP32 a
    /// while, but only an estimate needs that.
    pub fn solve(&self) -> Recall {
        let newest = *self.points.iter().max_by_key(|p| p.age).expect("a job has points");
        let Tuned::Freq(hz) = self.tuned else {
            return Recall { setting: newest.setting, from: From::Saved(newest.swr) };
        };
        if let Some(p) = self.points.iter().find(|p| p.hz != 0 && cell_of(p.hz) == cell_of(hz)) {
            return Recall { setting: p.setting, from: From::Saved(p.swr) };
        }
        let exact: Vec<Learned> = worth_using(&self.points)
            .iter()
            .map(|p| Learned { f_hz: p.hz, setting: p.setting, swr: p.swr as f32 / 100.0, age: p.age })
            .collect();
        match preset(&Network::default(), &exact, hz, method(&exact, hz)) {
            Some(p) => Recall { setting: p.setting, from: From::Estimate },
            None => Recall { setting: newest.setting, from: From::Band },
        }
    }
}

/// The point to drop from a full band: the one whose neighbours are closest
/// together, as an estimate between them replaces it best. That spreads the
/// points over the band, however much one part of it is used. The outermost
/// points and the one without a frequency stay.
fn least_missed(points: &[Point]) -> usize {
    let mut by_hz: Vec<usize> = (0..points.len()).filter(|&i| points[i].hz != 0).collect();
    by_hz.sort_by_key(|&i| points[i].hz);
    by_hz
        .windows(3)
        .min_by_key(|w| (points[w[2]].hz - points[w[0]].hz, points[w[1]].age))
        .map_or(0, |w| w[1])
}

/// The points to estimate from. Working out the antenna takes each saved
/// setting for a perfect match, so a poor one between two better ones would
/// only spoil the line. Beyond the better ones it is still the best there is.
fn worth_using(points: &[Point]) -> Vec<Point> {
    let fair = |p: &&Point| p.hz != 0 && p.swr <= FAIR_SWR; // 0 = saved by hand
    let low = points.iter().filter(fair).map(|p| p.hz).min().unwrap_or(u32::MAX);
    let high = points.iter().filter(fair).map(|p| p.hz).max().unwrap_or(0);
    points.iter().filter(|p| p.hz != 0 && (fair(p) || p.hz < low || p.hz > high)).copied().collect()
}

/// Between two points, a straight line. Beyond the last one, a line only as
/// far out as the two nearest points are apart: further, small errors in
/// close points would grow, so use the nearest point's impedance.
fn method(points: &[Learned], hz: u32) -> Method {
    let below = points.iter().any(|p| p.f_hz <= hz);
    let above = points.iter().any(|p| p.f_hz > hz);
    if below && above {
        return Method::LinearImpedance;
    }
    let mut d: Vec<u32> = points.iter().map(|p| p.f_hz.abs_diff(hz)).collect();
    d.sort_unstable();
    match d[..] {
        [a, b, ..] if a <= b - a => Method::LinearImpedance,
        _ => Method::NearestImpedance,
    }
}

fn encode(points: &[Point]) -> Vec<u8> {
    let mut out = vec![FORMAT];
    for p in points {
        out.extend(p.hz.to_le_bytes());
        out.extend([p.setting.ind, p.setting.cap | (p.setting.c_out as u8) << 7]);
        out.extend(p.swr.to_le_bytes());
        out.extend(p.age.to_le_bytes());
    }
    out
}

fn decode(band: usize, bytes: &[u8]) -> Option<Vec<Point>> {
    let (&FORMAT, body) = bytes.split_first()? else { return None };
    if body.len() % RECORD != 0 || body.len() / RECORD > MAX_PER_BAND {
        return None;
    }
    body.chunks(RECORD)
        .map(|r| {
            let hz = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
            (hz == 0 || band_index(hz) == Some(band)).then(|| Point {
                hz,
                setting: Setting { ind: r[4] & 0x7F, cap: r[5] & 0x7F, c_out: r[5] & 0x80 != 0 },
                swr: u16::from_le_bytes([r[6], r[7]]),
                age: u32::from_le_bytes([r[8], r[9], r[10], r[11]]),
            })
        })
        .collect()
}

pub fn band_by_name(name: &str) -> Option<usize> {
    BANDS.iter().position(|b| b.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn set(ind: u8, cap: u8, c_out: bool) -> Setting {
        Setting { ind, cap, c_out }
    }
    // Real results from Larry's tuner, 2026-12-23
    const M40: Setting = set(4, 32, false);
    const M30: Setting = set(0, 12, true);
    const M20: Setting = set(0, 4, true);

    /// A tuner that does what it is told.
    struct Bench {
        m: Memory,
        ms: u64,
        relays: Setting,
        sent: Vec<Setting>,
        /// the PIC carries recalls out
        obeys: bool,
    }

    impl Bench {
        fn new() -> Self {
            Bench { m: Memory::default(), ms: 0, relays: set(0, 0, false), sent: vec![], obeys: true }
        }
        fn now(&self) -> Duration {
            Duration::from_millis(self.ms)
        }
        fn band(&mut self, name: &str) {
            let n = self.now();
            self.m.report(Tuned::Band(band_by_name(name).unwrap()), n);
        }
        fn freq(&mut self, hz: u32) {
            let n = self.now();
            self.m.report(Tuned::Freq(hz), n);
        }
        fn frame(&mut self, s: Sample, idle: bool) {
            self.ms += 400;
            let now = self.now();
            if let Some(job) = self.m.sample(&s, idle, now) {
                assert!(s.quiet && !s.hold, "relays switched under RF");
                if let Some(x) = self.m.recalled(&job, job.solve(), self.relays) {
                    if self.obeys {
                        self.relays = x;
                    }
                    self.sent.push(x);
                }
            }
        }
        fn quiet(&mut self, n: usize) {
            for _ in 0..n {
                self.frame(Sample { quiet: true, rf: false, hold: false, setting: self.relays, swr: 0 }, true);
            }
        }
        fn tx(&mut self, swr: u16, n: usize) {
            for _ in 0..n {
                self.frame(Sample { quiet: false, rf: true, hold: false, setting: self.relays, swr }, true);
            }
        }
        /// Transmit; the tuner finds `s` on its own.
        fn autotune(&mut self, s: Setting, swr: u16) {
            self.tx(450, 1);
            self.relays = s;
            self.tx(swr, 5);
        }
    }

    #[test]
    fn band_buttons_learn_then_recall() {
        let mut b = Bench::new();
        for (name, s, swr) in [("40m", M40, 113), ("30m", M30, 110), ("20m", M20, 108)] {
            b.band(name);
            b.quiet(2);
            b.autotune(s, swr);
            b.quiet(2);
        }
        assert!(b.sent.is_empty(), "nothing was saved to recall");
        for (name, s) in [("40m", M40), ("20m", M20), ("30m", M30)] {
            b.band(name);
            b.quiet(1);
            assert_eq!(b.relays, s, "{name}");
        }
        assert_eq!(b.sent, [M40, M20, M30]);
    }

    #[test]
    fn never_recalls_under_rf() {
        let mut b = Bench::new();
        b.band("40m");
        b.quiet(1);
        b.autotune(M40, 113);
        b.quiet(2);
        b.relays = M20;
        b.tx(108, 2);
        b.band("40m");
        b.tx(108, 10); // still the old band's carrier: no switching, no learning
        assert!(b.sent.is_empty());
        assert_eq!(b.m.points(3)[0].setting, M40);
        b.quiet(1);
        assert_eq!(b.sent, [M40]);
    }

    #[test]
    fn recalls_again_when_rf_came_first() {
        let mut b = Bench::new();
        b.band("40m");
        b.quiet(1);
        b.autotune(M40, 113);
        b.quiet(1);
        b.relays = M20;
        b.band("40m");
        b.obeys = false;
        b.quiet(1); // sent, but RF comes on and the PIC skips it
        b.tx(300, 4);
        assert_eq!(b.sent, [M40]);
        b.obeys = true;
        b.quiet(1);
        assert_eq!((b.relays, b.sent.len()), (M40, 2));
        // once there, changes by hand are left alone
        b.quiet(1);
        b.relays = M30;
        b.quiet(5);
        assert_eq!(b.sent.len(), 2);
    }

    #[test]
    fn gives_up_on_a_tuner_that_ignores_recalls() {
        let mut b = Bench::new();
        b.band("40m");
        b.quiet(1);
        b.autotune(M40, 113);
        b.quiet(1);
        b.relays = M20;
        b.band("40m");
        b.obeys = false;
        b.quiet(20);
        assert_eq!(b.sent.len(), TRIES as usize);
        assert!(b.m.note.contains("PIC firmware"));
    }

    #[test]
    fn waits_for_other_commands_and_bypass() {
        let mut b = Bench::new();
        b.band("40m");
        b.quiet(1);
        b.autotune(M40, 113);
        b.quiet(1);
        b.relays = M20;
        b.band("40m");
        let s = Sample { quiet: true, rf: false, hold: false, setting: M20, swr: 0 };
        b.frame(s, false);
        b.frame(Sample { hold: true, ..s }, true);
        assert!(b.sent.is_empty());
        b.frame(s, true);
        assert_eq!(b.sent, [M40]);
    }

    #[test]
    fn a_forgotten_band_button_learns_only_once() {
        let mut b = Bench::new();
        b.band("40m");
        b.quiet(1);
        b.autotune(M40, 113);
        b.quiet(5);
        // the radio moves to 20 m and nobody tells the module
        b.autotune(M20, 108);
        assert_eq!(b.m.points(3)[0].setting, M40);
        // a tune from the app is wanted, though
        b.quiet(2);
        b.m.arm();
        b.autotune(M30, 120);
        assert_eq!(b.m.points(3)[0].setting, M30);
    }

    #[test]
    fn a_tune_during_the_same_transmission_wins() {
        let mut b = Bench::new();
        b.band("40m");
        b.quiet(1);
        b.tx(190, 4);
        assert_eq!(b.m.points(3)[0].swr, 190);
        b.autotune(M40, 113);
        assert_eq!((b.m.points(3).len(), b.m.points(3)[0].setting), (1, M40));
    }

    #[test]
    fn poor_or_unsteady_matches_are_not_saved() {
        let mut b = Bench::new();
        b.band("40m");
        b.quiet(1);
        b.tx(260, 20);
        for i in 0..20 {
            b.relays = set(i + 1, 0, false); // hunting
            b.tx(150, 2);
        }
        assert!(b.m.points(3).is_empty());
        // SWR comes good late with steady relays
        b.tx(260, 5);
        b.tx(150, 1);
        assert_eq!(b.m.points(3).len(), 1);
    }

    #[test]
    fn follows_the_radio() {
        let mut b = Bench::new();
        for (hz, s, swr) in [(7_105_000, M40, 113), (10_135_000, M30, 110), (14_100_000, M20, 108)] {
            b.freq(hz);
            b.quiet(3);
            b.autotune(s, swr);
            b.quiet(1);
        }
        for (hz, s) in [(7_105_400, M40), (14_099_500, M20), (10_135_000, M30)] {
            b.freq(hz);
            b.quiet(3);
            assert_eq!(b.relays, s, "{hz}");
        }
        // repeats do not undo a manual change
        b.relays = M20;
        let n = b.sent.len();
        for _ in 0..5 {
            b.freq(10_135_000);
            b.quiet(2);
        }
        assert_eq!(b.sent.len(), n);
    }

    #[test]
    fn spinning_the_dial_sets_relays_once() {
        let mut b = Bench::new();
        b.freq(7_105_000);
        b.quiet(3);
        b.autotune(M40, 113);
        b.quiet(1);
        b.relays = M20;
        for i in 0..50 {
            b.freq(7_000_000 + i * 5_000);
            b.ms += 100;
            let s = Sample { quiet: true, rf: false, hold: false, setting: M20, swr: 0 };
            let now = b.now();
            assert!(b.m.sample(&s, true, now).is_none());
        }
        b.quiet(3);
        assert_eq!(b.sent.len(), 1);
    }

    #[test]
    fn estimates_are_close_on_a_dipole() {
        use crate::tune_memory::cx;
        let net = Network::default();
        let z = |f: f32| {
            let u = f / 7.15e6;
            cx(65.0 * u * u, 12.0 * 65.0 * (u - 1.0 / u))
        };
        let mut b = Bench::new();
        for hz in [7_050_000u32, 7_200_000] {
            let (s, swr) = net.best_setting(hz as f32, z(hz as f32));
            b.freq(hz);
            b.quiet(3);
            b.autotune(s, (swr * 100.0) as u16);
            b.quiet(1);
        }
        for hz in [7_010_000u32, 7_125_000, 7_290_000] {
            b.freq(hz);
            b.quiet(3);
            let swr = net.swr(b.relays, hz as f32, z(hz as f32));
            assert!(swr < 1.3, "{hz}: {swr}");
        }
    }

    #[test]
    fn close_points_are_not_stretched_across_the_band() {
        let p = |f_hz| Learned { f_hz, setting: M40, swr: 1.1, age: 0 };
        assert_eq!(method(&[p(7_100_000), p(7_105_000)], 7_250_000), Method::NearestImpedance);
        assert_eq!(method(&[p(7_100_000), p(7_105_000)], 7_102_000), Method::LinearImpedance);
        assert_eq!(method(&[p(7_050_000), p(7_150_000)], 7_250_000), Method::LinearImpedance);
        assert_eq!(method(&[p(7_050_000)], 7_250_000), Method::NearestImpedance);
    }

    #[test]
    fn survives_a_restart() {
        let mut m = Memory::default();
        m.report(Tuned::Freq(7_105_000), Duration::ZERO);
        m.save(M40, 113);
        m.report(Tuned::Band(5), Duration::ZERO);
        m.save(M20, 0);
        let d = m.take_dirty();
        assert_eq!(d.len(), 2);
        assert!(m.take_dirty().is_empty());
        let mut n = Memory::default();
        for (b, bytes) in &d {
            assert!(n.load(*b, bytes));
            assert_eq!(n.points(*b), m.points(*b));
        }
        assert!(!n.load(3, &d[0].1[..5]) && !n.load(4, &d[0].1) && !n.load(3, &[]));
        n.report(Tuned::Band(3), Duration::ZERO);
        n.save(M30, 120);
        assert_eq!(n.points(3).iter().map(|p| p.age).max(), Some(3));
    }

    #[test]
    fn full_band_stays_spread_out() {
        let mut m = Memory::default();
        let mut save = |t, s| {
            m.report(t, Duration::ZERO);
            m.save(s, 110);
        };
        save(Tuned::Band(1), M20);
        for hz in [3_500_000, 3_600_000, 3_700_000, 3_800_000, 3_900_000, 3_999_000] {
            save(Tuned::Freq(hz), M40);
        }
        // then a lot of operating in one corner
        for i in 0..100 {
            save(Tuned::Freq(3_800_000 + (i * 7 % 33) * 3_000), M40);
        }
        let p = m.points(1);
        assert_eq!(p.len(), MAX_PER_BAND);
        for hz in [0, 3_500_000, 3_600_000, 3_700_000, 3_999_000] {
            assert!(p.iter().any(|p| p.hz == hz), "{hz} is gone");
        }
        m.forget(Some(1));
        assert!(m.points(1).is_empty() && m.take_dirty().len() == 1);
    }

    #[test]
    fn estimates_go_around_poor_matches() {
        let p = |hz, swr| Point { hz, setting: M40, swr, age: 0 };
        let used = |v: &[Point]| worth_using(v).iter().map(|p| p.hz).collect::<Vec<_>>();
        assert_eq!(used(&[p(0, 110), p(3_600_000, 110), p(3_700_000, 180), p(3_800_000, 0)]), [3_600_000, 3_800_000]);
        // past the last good one, poor is better than far away
        assert_eq!(used(&[p(3_550_000, 110), p(3_600_000, 110), p(3_900_000, 180)]).len(), 3);
        assert_eq!(used(&[p(3_550_000, 180), p(3_600_000, 170)]).len(), 2);
    }

    /// 80 m dipole: a poor match saved between two good ones. The estimate
    /// next to it must follow the good ones.
    #[test]
    fn a_poor_match_does_not_spoil_its_neighbours() {
        use crate::tune_memory::cx;
        let net = Network::default();
        let z = |f: f32| {
            let u = f / 3.7e6;
            cx(60.0 * u * u, 14.0 * 60.0 * (u - 1.0 / u))
        };
        let good = |hz: u32| {
            let (setting, swr) = net.best_setting(hz as f32, z(hz as f32));
            Point { hz, setting, swr: (swr * 100.0) as u16, age: 1 }
        };
        // detuned until SWR is around 1.8
        let mut poor = good(3_700_000);
        while net.swr(poor.setting, 3.7e6, z(3.7e6)) < 1.7 {
            poor.setting.cap += 1;
        }
        poor.swr = (net.swr(poor.setting, 3.7e6, z(3.7e6)) * 100.0) as u16;
        assert!((170..=GOOD_SWR).contains(&poor.swr), "{}", poor.swr);
        let at = 3_706_000;
        let swr = |points: Vec<Point>| {
            let r = Job { tuned: Tuned::Freq(at), points }.solve();
            net.swr(r.setting, at as f32, z(at as f32))
        };
        let with = swr(vec![good(3_600_000), poor, good(3_800_000)]);
        assert!(with < 1.3, "{with}");
        assert!(swr(vec![poor, good(3_800_000)]) > with + 0.2, "the test proves nothing");
    }

    #[test]
    fn table_for_a_spreadsheet() {
        let mut m = Memory::default();
        for (t, s, swr) in [
            (Tuned::Freq(14_100_000), M20, 108),
            (Tuned::Freq(7_105_000), M40, 113),
            (Tuned::Band(3), M40, 0),
            (Tuned::Freq(10_135_000), M30, 110),
        ] {
            m.report(t, Duration::ZERO);
            m.save(s, swr);
        }
        // L and C as the tuner showed them on 2026-12-23
        let rows = [
            "Band,Frequency (MHz),L (uH),C (pF),C side,L relays,C relays,SWR",
            "40m,whole band,0.22,470,input,4,32,",
            "40m,7.105000,0.22,470,input,4,32,1.13",
            "30m,10.135000,0.00,147,output,0,12,1.10",
            "20m,14.100000,0.00,47,output,0,4,1.08",
            "",
        ];
        assert_eq!(m.csv(), rows.join("\r\n"));
    }

    /// Saved by the version before: 40 m by button, 7.105 MHz by frequency.
    #[test]
    fn reads_what_is_already_in_the_flash() {
        let old = [
            1, 0, 0, 0, 0, 4, 32, 113, 0, 1, 0, 0, 0, //
            0xE8, 0x69, 0x6C, 0, 0, 12 | 0x80, 110, 0, 2, 0, 0, 0,
        ];
        let mut m = Memory::default();
        assert!(m.load(3, &old));
        assert_eq!(m.points(3)[0], Point { hz: 0, setting: M40, swr: 113, age: 1 });
        assert_eq!(m.points(3)[1], Point { hz: 7_105_000, setting: M30, swr: 110, age: 2 });
        assert_eq!(encode(m.points(3)), old);
    }

    #[test]
    fn outside_the_bands_does_nothing() {
        let mut b = Bench::new();
        b.freq(12_000_000);
        b.quiet(3);
        b.autotune(M20, 110);
        assert!(b.sent.is_empty() && !b.m.save(M20, 110) && b.m.take_dirty().is_empty());
    }
}
