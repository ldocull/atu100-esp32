//! Plain-text tuner commands, the same lines as the Windows app's TCP
//! bridge (pc/src/bridge.rs), answered by the module itself. Used by the
//! Bluetooth link (ble.rs); one command per line, not case sensitive, every
//! reply is one line:
//!
//! ```text
//! STATUS               -> STATUS module=1 tuner=1 swr=1.25 power=12.3 l_uh=1.20 c_pf=100
//!                                ind=5 cap=12 sw=1 auto=1 bypass=0 tuning=0 overload=0
//!                                freq=14074000 band=20m tx=0
//! WATCH ON | WATCH OFF -> OK; while on, a STATUS line is sent whenever it changes
//! TUNE                 -> OK            start a tune (key the radio for it)
//! BYPASS ON | OFF      -> OK
//! AUTO ON | OFF        -> OK
//! SET <ind> <cap> <sw> -> OK            ind/cap 0-127, sw 0/1
//! RESET                -> OK            L and C to zero
//! WAKE                 -> OK            turn the tuner's display on
//! FREQ                 -> FREQ 14074000 band=20m   (FREQ none before one arrives)
//! FREQ <hz>            -> OK band=20m   set it by hand (normally it comes as CI-V)
//! BAND                 -> BAND 20m      (BAND none outside the ham bands)
//! CALLSIGN             -> CALLSIGN WR9R (Bluetooth only; see ble.rs)
//! CALLSIGN <call>|NONE -> OK name=ATU-100 WR9R
//! HELP                 -> HELP <command list>
//! QUIT                 -> BYE
//! ```
//!
//! Errors are `ERR <message>`. The STATUS fields match the bridge's, with
//! freq, band and tx added at the end, so a parser for one reads the other.

use crate::link::{flags, Command};
use crate::tune_memory::{band_index, BANDS};
use crate::SharedRef;

/// What the radio side has told us (CI-V frames from the server).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Radio {
    pub freq_hz: Option<u64>,
    pub tx: bool,
}

/// Per-connection state.
#[derive(Default)]
pub struct Session {
    pub watch: bool,
    pub last_sent: String,
}

pub const GREETING: &str = "ATU-100 ready. Type HELP.";

pub fn band_name(hz: u64) -> Option<&'static str> {
    let hz = u32::try_from(hz).ok()?;
    band_index(hz).map(|i| BANDS[i].name)
}

fn freq_fields(radio: &Radio) -> String {
    match radio.freq_hz {
        Some(hz) => format!("freq={hz} band={}", band_name(hz).unwrap_or("none")),
        None => "freq=0 band=none".into(),
    }
}

fn on_off(arg: Option<&str>) -> Option<bool> {
    match arg?.to_ascii_uppercase().as_str() {
        "ON" | "1" | "TRUE" => Some(true),
        "OFF" | "0" | "FALSE" => Some(false),
        _ => None,
    }
}

/// Answer one line. `radio` may be changed (FREQ <hz>).
pub fn handle(line: &str, shared: &SharedRef, radio: &mut Radio, session: &mut Session) -> String {
    let mut words = line.split_whitespace();
    let verb = words.next().unwrap_or("").to_ascii_uppercase();
    let args: Vec<&str> = words.collect();
    let cmd = match verb.as_str() {
        "STATUS" => return status_line(shared, radio),
        "HELP" => {
            return "HELP STATUS | WATCH ON|OFF | TUNE | BYPASS ON|OFF | AUTO ON|OFF | SET ind cap sw | RESET | WAKE | FREQ [hz] | BAND | CALLSIGN [call] | QUIT".into()
        }
        "QUIT" | "EXIT" => return "BYE".into(),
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
                None => match radio.freq_hz {
                    Some(hz) => format!("FREQ {hz} band={}", band_name(hz).unwrap_or("none")),
                    None => "FREQ none".into(),
                },
                Some(v) => match v.parse::<u64>() {
                    Ok(hz) if (100_000..=500_000_000).contains(&hz) => {
                        radio.freq_hz = Some(hz);
                        format!("OK band={}", band_name(hz).unwrap_or("none"))
                    }
                    _ => "ERR use FREQ <hz>, for example FREQ 14074000".into(),
                },
            }
        }
        "BAND" => {
            return format!("BAND {}", radio.freq_hz.and_then(band_name).unwrap_or("none"));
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
            freq_fields(radio),
        ),
        _ => format!("STATUS module=1 tuner=0 {} tx={tx}", freq_fields(radio)),
    }
}
