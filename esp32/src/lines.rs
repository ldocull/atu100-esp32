//! Plain-text tuner commands, the same lines as the Windows app's TCP
//! bridge (pc/src/bridge.rs), answered by the module itself. Used by the
//! Bluetooth link (ble.rs); one command per line, not case sensitive, every
//! reply is one line:
//!
//! ```text
//! STATUS               -> STATUS module=1 tuner=1 swr=1.25 power=12.3 l_uh=1.20 c_pf=100
//!                                ind=5 cap=12 sw=1 auto=1 bypass=0 tuning=0 overload=0
//!                                freq=14074000 band=20m saved=40m,20m tx=0
//! WATCH ON | WATCH OFF -> OK; while on, a STATUS line is sent whenever it changes
//! TUNE                 -> OK            start a tune (key the radio for it)
//! BYPASS ON | OFF      -> OK
//! AUTO ON | OFF        -> OK
//! SET <ind> <cap> <sw> -> OK            ind/cap 0-127, sw 0/1
//! RESET                -> OK            L and C to zero
//! WAKE                 -> OK            turn the tuner's display on
//! FREQ                 -> FREQ 14074000 band=20m   (FREQ none if only the band is known)
//! FREQ <hz>            -> OK band=20m   the radio's frequency (normally it comes as CI-V)
//! BAND                 -> BAND 20m      (BAND none outside the ham bands)
//! BAND <name>          -> OK            only the band is known, like a band button
//! CALLSIGN             -> CALLSIGN WR9R (Bluetooth only; see ble.rs)
//! HEAP                 -> HEAP free=123456 min=98765 largest=65536   (bytes)
//! CALLSIGN <call>|NONE -> OK name=ATU-100 WR9R
//! HELP                 -> HELP <command list>
//! QUIT                 -> BYE
//! ```
//!
//! Errors are `ERR <message>`. The STATUS fields match the bridge's, with
//! saved and tx added at the end, so a parser for one reads the other.
//!
//! FREQ and BAND go to the band memory (memory.rs) exactly as
//! `POST /api/freq` does, so a frequency from Bluetooth sets the saved L/C
//! before transmitting just as one over Wi-Fi does, and either link sees
//! what the other set.

use std::time::Duration;

use crate::link::{flags, Command};
use crate::memory::{band_by_name, Tuned};
use crate::tune_memory::{band_index, BANDS};
use crate::{Shared, SharedRef};

/// What the radio side has told us that the band memory doesn't keep.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Radio {
    pub tx: bool,
}

/// Per-connection state.
#[derive(Default)]
pub struct Session {
    pub watch: bool,
    pub last_sent: String,
}

/// First line to a new client: also says how long the module has been up
/// and why it last restarted, so a dropped link can be told from a restart.
/// `last_end`: why the previous Bluetooth link ended, if one did.
pub fn greeting(now: Duration, last_end: Option<&str>) -> String {
    use esp_idf_svc::sys;
    let why = match unsafe { sys::esp_reset_reason() } {
        sys::esp_reset_reason_t_ESP_RST_POWERON => "power on",
        sys::esp_reset_reason_t_ESP_RST_SW => "restart",
        sys::esp_reset_reason_t_ESP_RST_PANIC => "crash",
        sys::esp_reset_reason_t_ESP_RST_INT_WDT | sys::esp_reset_reason_t_ESP_RST_TASK_WDT | sys::esp_reset_reason_t_ESP_RST_WDT => {
            "watchdog"
        }
        sys::esp_reset_reason_t_ESP_RST_BROWNOUT => "brownout",
        sys::esp_reset_reason_t_ESP_RST_EXT => "reset pin",
        _ => "other",
    };
    let link = last_end.map(|e| format!(", last link ended: {e}")).unwrap_or_default();
    format!("ATU-100 ready, up {} s, last start: {why}{link}. Type HELP.", now.as_secs())
}

pub fn band_name(hz: u64) -> Option<&'static str> {
    let hz = u32::try_from(hz).ok()?;
    band_index(hz).map(|i| BANDS[i].name)
}

/// freq, band and the bands with saved settings (`saved=40m,20m` or `saved=none`).
fn freq_fields(s: &Shared) -> String {
    let t = s.mem.tuned();
    let saved: Vec<&str> =
        BANDS.iter().enumerate().filter(|(b, _)| !s.mem.points(*b).is_empty()).map(|(_, x)| x.name).collect();
    format!(
        "freq={} band={} saved={}",
        t.map_or(0, Tuned::hz),
        t.and_then(Tuned::band).map_or("none", |b| BANDS[b].name),
        if saved.is_empty() { "none".to_string() } else { saved.join(",") }
    )
}

/// Tell the band memory where the radio is; `now` is time since boot.
pub fn report_freq(shared: &SharedRef, hz: u64, now: Duration) {
    if let Ok(hz) = u32::try_from(hz) {
        shared.lock().unwrap().mem.report(Tuned::Freq(hz), now);
    }
}

fn on_off(arg: Option<&str>) -> Option<bool> {
    match arg?.to_ascii_uppercase().as_str() {
        "ON" | "1" | "TRUE" => Some(true),
        "OFF" | "0" | "FALSE" => Some(false),
        _ => None,
    }
}

/// Answer one line. `now` is time since boot.
pub fn handle(line: &str, shared: &SharedRef, radio: &Radio, session: &mut Session, now: Duration) -> String {
    let mut words = line.split_whitespace();
    let verb = words.next().unwrap_or("").to_ascii_uppercase();
    let args: Vec<&str> = words.collect();
    let cmd = match verb.as_str() {
        "STATUS" => return status_line(shared, radio),
        "HELP" => {
            return "HELP STATUS | WATCH ON|OFF | TUNE | BYPASS ON|OFF | AUTO ON|OFF | SET ind cap sw | RESET | WAKE | FREQ [hz] | BAND [name] | CALLSIGN [call] | HEAP | QUIT".into()
        }
        "QUIT" | "EXIT" => return "BYE".into(),
        "HEAP" => return heap_line(),
        "WATCH" => {
            return match on_off(args.first().copied()) {
                Some(on) => {
                    session.watch = on;
                    "OK".into()
                }
                None => "ERR use WATCH ON or WATCH OFF".into(),
            }
        }
        "FREQ" => {
            return match args.first() {
                None => match shared.lock().unwrap().mem.tuned() {
                    Some(Tuned::Freq(hz)) => format!("FREQ {hz} band={}", band_name(hz.into()).unwrap_or("none")),
                    _ => "FREQ none".into(),
                },
                Some(v) => match v.parse::<u64>() {
                    Ok(hz) if (100_000..=500_000_000).contains(&hz) => {
                        report_freq(shared, hz, now);
                        format!("OK band={}", band_name(hz).unwrap_or("none"))
                    }
                    _ => "ERR use FREQ <hz>, for example FREQ 14074000".into(),
                },
            }
        }
        "BAND" => {
            return match args.first() {
                None => {
                    let t = shared.lock().unwrap().mem.tuned();
                    format!("BAND {}", t.and_then(Tuned::band).map_or("none", |b| BANDS[b].name))
                }
                Some(name) => match band_by_name(name) {
                    Some(b) => {
                        shared.lock().unwrap().mem.report(Tuned::Band(b), now);
                        "OK".into()
                    }
                    None => "ERR use BAND <160m|80m|60m|40m|30m|20m|17m|15m|12m|10m|6m>".into(),
                },
            }
        }
        "TUNE" => Command::Tune,
        "RESET" => Command::Reset,
        "WAKE" => Command::Wake,
        "BYPASS" => match on_off(args.first().copied()) {
            Some(on) => Command::Bypass(on),
            None => return "ERR use BYPASS ON or BYPASS OFF".into(),
        },
        "AUTO" => match on_off(args.first().copied()) {
            Some(on) => Command::Auto(on),
            None => return "ERR use AUTO ON or AUTO OFF".into(),
        },
        "SET" => {
            let n = |i: usize| args.get(i).and_then(|v| v.parse::<u8>().ok());
            match (n(0), n(1), n(2)) {
                (Some(ind), Some(cap), Some(sw)) if ind <= 127 && cap <= 127 && sw <= 1 => {
                    Command::SetLc { ind, cap, sw: sw == 1 }
                }
                _ => return "ERR use SET <ind 0-127> <cap 0-127> <sw 0|1>".into(),
            }
        }
        _ => return format!("ERR unknown command {verb}; type HELP"),
    };
    let mut s = shared.lock().unwrap();
    // The command would wait until the tuner talks again, which could be
    // much later; refuse it instead (as the bridge does).
    if !s.online() {
        return "ERR tuner not talking to the module".into();
    }
    if s.pic.job.is_some() {
        return "ERR the tuner is being programmed".into();
    }
    s.outbox.push(cmd);
    "OK".into()
}

/// One STATUS line from the latest status frame.
pub fn status_line(shared: &SharedRef, radio: &Radio) -> String {
    let s = shared.lock().unwrap();
    let tx = radio.tx as u8;
    match s.status {
        Some(st) if s.online() => format!(
            "STATUS module=1 tuner=1 swr={:.2} power={:.1} l_uh={:.2} c_pf={} ind={} cap={} sw={} auto={} bypass={} tuning={} overload={} {} tx={tx}",
            st.swr(),
            st.power_w(),
            st.l_nh as f32 / 1000.0,
            st.c_pf,
            st.ind,
            st.cap,
            st.has(flags::SW) as u8,
            st.has(flags::AUTO) as u8,
            st.has(flags::BYPASS) as u8,
            st.has(flags::TUNING) as u8,
            st.has(flags::OVERLOAD) as u8,
            freq_fields(&s),
        ),
        _ => format!("STATUS module=1 tuner=0 {} tx={tx}", freq_fields(&s)),
    }
}

/// Free memory now, the least there has been since boot, and the largest
/// block; for checking the headroom with Wi-Fi and Bluetooth both running.
pub fn heap_line() -> String {
    use esp_idf_svc::sys;
    let (free, min, largest) = unsafe {
        (
            sys::esp_get_free_heap_size(),
            sys::esp_get_minimum_free_heap_size(),
            sys::heap_caps_get_largest_free_block(sys::MALLOC_CAP_8BIT),
        )
    };
    format!("HEAP free={free} min={min} largest={largest}")
}
