//! TCP bridge: lets other programs (loggers, scripts, contest software)
//! use the tuner through this app with a simple line protocol.
//!
//! Connect to 127.0.0.1:4590 (port set in the app). Commands, one per line,
//! not case sensitive; every reply is one line:
//!
//! ```text
//! STATUS               -> STATUS module=1 tuner=1 swr=1.25 power=12.3 l_uh=1.20 c_pf=100
//!                                ind=5 cap=12 sw=1 auto=1 bypass=0 tuning=0 overload=0
//!                                freq=14074000 band=20m
//! WATCH ON | WATCH OFF -> OK; while on, a STATUS line is sent whenever it changes
//! TUNE                 -> OK            start a tune (key the radio for it)
//! BYPASS ON | OFF      -> OK
//! AUTO ON | OFF        -> OK
//! SET <ind> <cap> <sw> -> OK            ind/cap 0-127, sw 0/1
//! RESET                -> OK            L and C to zero
//! FREQ <hz>            -> OK band=20m   the radio's frequency: recalls the saved L/C.
//!                                Send it on every change, and repeat it every few seconds
//! FREQ                 -> FREQ 14074000 band=20m   (FREQ none before one arrives)
//! BAND <name>          -> OK band=20m   only the band is known
//! BAND                 -> BAND 20m      (BAND none outside the ham bands)
//! WAKE                 -> OK            turn the tuner's display on
//! HELP                 -> HELP <command list>
//! QUIT                 -> BYE
//! ```
//!
//! Errors are `ERR <message>`. When the module or tuner is unreachable,
//! STATUS still answers, with module=0 or tuner=0 and no readings.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::api::Cmd;
use crate::live::LiveRef;

pub struct Bridge {
    generation: Arc<AtomicU64>,
}

impl Bridge {
    pub fn new() -> Self {
        Bridge { generation: Arc::new(AtomicU64::new(0)) }
    }

    /// Stop any running listener and, if `enabled`, start one on `port`.
    pub fn apply(&self, live: &LiveRef, enabled: bool, port: u16, lan: bool) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if !enabled {
            let mut l = live.lock().unwrap();
            l.bridge_error = None;
            l.log("bridge stopped");
            return;
        }
        let ip = if lan { [0, 0, 0, 0] } else { [127, 0, 0, 1] };
        let addr = SocketAddr::from((ip, port));
        let listener = match TcpListener::bind(addr) {
            Ok(l) => l,
            Err(e) => {
                let mut l = live.lock().unwrap();
                l.bridge_error = Some(format!("cannot listen on port {port}: {e}"));
                l.log(format!("bridge: cannot listen on port {port}: {e}"));
                return;
            }
        };
        let _ = listener.set_nonblocking(true);
        {
            let mut l = live.lock().unwrap();
            l.bridge_error = None;
            l.log(format!("bridge listening on {addr}"));
        }
        let (generation, live) = (self.generation.clone(), live.clone());
        std::thread::spawn(move || {
            while generation.load(Ordering::SeqCst) == gen {
                match listener.accept() {
                    Ok((stream, peer)) => {
                        let (generation, live) = (generation.clone(), live.clone());
                        std::thread::spawn(move || serve(stream, peer, live, generation, gen));
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
                    Err(_) => std::thread::sleep(Duration::from_millis(500)),
                }
            }
        });
    }
}

fn serve(stream: TcpStream, peer: SocketAddr, live: LiveRef, generation: Arc<AtomicU64>, gen: u64) {
    {
        let mut l = live.lock().unwrap();
        l.bridge_clients += 1;
        l.log(format!("bridge: {peer} connected"));
    }
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let mut out = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut watch = false;
    let mut last_sent = String::new();

    let _ = writeln!(out, "ATU-100 bridge ready. Type HELP.");
    'conn: while generation.load(Ordering::SeqCst) == gen {
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                if !line.ends_with('\n') {
                    continue; // partial line; keep reading
                }
                let cmd = line.trim().to_string();
                line.clear();
                if cmd.is_empty() {
                    continue;
                }
                let reply = handle(&cmd, &live, &mut watch);
                if writeln!(out, "{reply}").is_err() {
                    break;
                }
                if reply == "BYE" {
                    break 'conn;
                }
                if reply.starts_with("STATUS") {
                    last_sent = reply;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        if watch {
            let s = status_line(&live);
            if s != last_sent {
                if writeln!(out, "{s}").is_err() {
                    break;
                }
                last_sent = s;
            }
        }
    }
    let mut l = live.lock().unwrap();
    l.bridge_clients = l.bridge_clients.saturating_sub(1);
    l.log(format!("bridge: {peer} disconnected"));
}

fn on_off(arg: Option<&str>) -> Option<bool> {
    match arg?.to_ascii_uppercase().as_str() {
        "ON" | "1" | "TRUE" => Some(true),
        "OFF" | "0" | "FALSE" => Some(false),
        _ => None,
    }
}

fn handle(line: &str, live: &LiveRef, watch: &mut bool) -> String {
    let mut words = line.split_whitespace();
    let verb = words.next().unwrap_or("").to_ascii_uppercase();
    let args: Vec<&str> = words.collect();
    let cmd = match verb.as_str() {
        "STATUS" => return status_line(live),
        "HELP" => return "HELP STATUS | WATCH ON|OFF | TUNE | BYPASS ON|OFF | AUTO ON|OFF | SET ind cap sw | RESET | WAKE | FREQ [hz] | BAND [name] | QUIT".into(),
        "QUIT" | "EXIT" => return "BYE".into(),
        "WATCH" => {
            return match on_off(args.first().copied()) {
                Some(on) => {
                    *watch = on;
                    "OK".into()
                }
                None => "ERR use WATCH ON or WATCH OFF".into(),
            }
        }
        "FREQ" | "BAND" => return freq_or_band(&verb, args.first().copied(), live),
        "TUNE" => Cmd::Tune,
        "RESET" => Cmd::Reset,
        "WAKE" => Cmd::Wake,
        "BYPASS" => match on_off(args.first().copied()) {
            Some(on) => Cmd::Bypass(on),
            None => return "ERR use BYPASS ON or BYPASS OFF".into(),
        },
        "AUTO" => match on_off(args.first().copied()) {
            Some(on) => Cmd::Auto(on),
            None => return "ERR use AUTO ON or AUTO OFF".into(),
        },
        "SET" => {
            let n = |i: usize| args.get(i).and_then(|v| v.parse::<u8>().ok());
            match (n(0), n(1), n(2)) {
                (Some(ind), Some(cap), Some(sw)) if ind <= 127 && cap <= 127 && sw <= 1 => {
                    Cmd::SetLc { ind, cap, sw: sw == 1 }
                }
                _ => return "ERR use SET <ind 0-127> <cap 0-127> <sw 0|1>".into(),
            }
        }
        _ => return format!("ERR unknown command {verb}; type HELP"),
    };
    let client = {
        let l = live.lock().unwrap();
        if !l.connected {
            return "ERR module not connected".into();
        }
        // The module would hold the command until the tuner talks again,
        // which could be much later; refuse it instead.
        if !l.tuner_online() {
            return "ERR tuner not talking to the module".into();
        }
        l.client()
    };
    match client.map(|c| c.send(cmd)) {
        Some(Ok(())) => {
            live.lock().unwrap().log(format!("bridge: {line}"));
            "OK".into()
        }
        Some(Err(e)) => format!("ERR {e}"),
        None => "ERR module not connected".into(),
    }
}

/// FREQ and BAND. These work with the tuner silent too: the module keeps
/// the setting until the tuner talks and there is no RF.
fn freq_or_band(verb: &str, arg: Option<&str>, live: &LiveRef) -> String {
    let (client, st) = {
        let l = live.lock().unwrap();
        if !l.connected {
            return "ERR module not connected".into();
        }
        (l.client(), l.status.clone().unwrap_or_default())
    };
    let Some(arg) = arg else {
        let band = st.band.as_deref().unwrap_or("none");
        return match (verb, st.freq.unwrap_or(0)) {
            ("BAND", _) => format!("BAND {band}"),
            (_, 0) => "FREQ none".into(),
            (_, hz) => format!("FREQ {hz} band={band}"),
        };
    };
    let what = if verb == "BAND" {
        match crate::api::BANDS.iter().find(|b| b.eq_ignore_ascii_case(arg)) {
            Some(b) => format!("band={b}"),
            None => return "ERR use BAND <160m..6m>, for example BAND 20m".into(),
        }
    } else {
        match arg.parse::<u32>() {
            Ok(hz) if (100_000..=500_000_000).contains(&hz) => format!("hz={hz}"),
            _ => return "ERR use FREQ <hz>, for example FREQ 14074000".into(),
        }
    };
    match client.map(|c| c.report(&what)) {
        Some(Ok(band)) => {
            // so a FREQ or BAND right after this doesn't answer from the last poll
            if let Some(st) = &mut live.lock().unwrap().status {
                st.freq = Some(if verb == "FREQ" { arg.parse().unwrap_or(0) } else { 0 });
                st.band = (band != "none").then(|| band.clone());
            }
            format!("OK band={band}")
        }
        Some(Err(e)) => format!("ERR {e}"),
        None => "ERR module not connected".into(),
    }
}

/// One STATUS line from the latest poll.
pub fn status_line(live: &LiveRef) -> String {
    let l = live.lock().unwrap();
    let b = |v: Option<bool>| if v.unwrap_or(false) { 1 } else { 0 };
    match (&l.status, l.connected) {
        (Some(s), true) if s.online && s.has_tuner_data() => format!(
            "STATUS module=1 tuner=1 swr={:.2} power={:.1} l_uh={:.2} c_pf={} ind={} cap={} sw={} auto={} bypass={} tuning={} overload={} freq={} band={}",
            s.swr.unwrap_or(0.0),
            s.power_w.unwrap_or(0.0),
            s.l_uh.unwrap_or(0.0),
            s.c_pf.unwrap_or(0),
            s.ind.unwrap_or(0),
            s.cap.unwrap_or(0),
            s.sw.unwrap_or(0),
            b(s.auto),
            b(s.bypass),
            b(s.tuning),
            b(s.overload),
            s.freq.unwrap_or(0),
            s.band.as_deref().unwrap_or("none"),
        ),
        (_, true) => "STATUS module=1 tuner=0".into(),
        _ => "STATUS module=0 tuner=0".into(),
    }
}
