//! Bluetooth LE link to the module, for its Bluetooth build
//! (esp32/src/ble.rs): service 0xFFE0, characteristic 0xFFE1, advertised as
//! "ATU-100" or "ATU-100 <callsign>". The same text lines as the TCP bridge
//! go over it (esp32/src/lines.rs): this app sends commands and `WATCH ON`,
//! and the module sends a STATUS line whenever something changes.
//!
//! Wi-Fi stays the way to set the module up and update it; Bluetooth carries
//! operation (status, Tune, Bypass, manual L/C, band and frequency). Tabs
//! that need the web API say so while connected over Bluetooth.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use btleplug::api::bleuuid::uuid_from_u16;
use btleplug::api::{Central, CentralEvent, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use eframe::egui;
use futures::StreamExt;
use tokio::sync::mpsc;
use tokio::time::{interval, sleep, timeout, Instant};
use uuid::Uuid;

use crate::api::Status;
use crate::live::LiveRef;

pub const SERVICE_UUID: Uuid = uuid_from_u16(0xFFE0);
pub const CHAR_UUID: Uuid = uuid_from_u16(0xFFE1);
/// Every name the tuner advertises starts with this; the GPA100 advertises
/// the same service with no name, so the name tells the two apart.
pub const NAME_PREFIX: &str = "ATU";

const SCAN_TIME: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(5);
/// After a link that was up drops, try again this soon, first with the
/// device already known (no scan): the tuner advertises again at once.
const QUICK_RETRY: Duration = Duration::from_millis(500);
/// Ask for STATUS this often too, in case a WATCH line was lost.
const REFRESH: Duration = Duration::from_secs(5);
/// Safe write size before any MTU exchange (23 - 3).
const CHUNK: usize = 20;

/// Sends text lines to the module over the open link.
#[derive(Clone)]
pub struct Tx(mpsc::UnboundedSender<String>);

impl Tx {
    pub fn line(&self, line: impl Into<String>) -> Result<(), String> {
        self.0.send(line.into()).map_err(|_| "Bluetooth link closed".to_string())
    }
}

#[derive(Default)]
pub struct Ble {
    generation: Arc<AtomicU64>,
}

impl Ble {
    /// Stop any link and, if `enabled`, look for the tuner and keep a link to
    /// it. `name`: the exact name to look for, or empty for the first "ATU…".
    pub fn apply(&self, live: &LiveRef, ctx: &egui::Context, enabled: bool, name: &str) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut l = live.lock().unwrap();
            l.ble = None;
            l.via_ble = enabled;
            if enabled {
                l.connected = false;
                l.status = None;
                l.error = Some("looking for the tuner over Bluetooth…".into());
            }
        }
        if !enabled {
            return;
        }
        let (generation, live, ctx, name) = (self.generation.clone(), live.clone(), ctx.clone(), name.trim().to_string());
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    live.lock().unwrap().log(format!("Bluetooth: {e}"));
                    return;
                }
            };
            let current = move || generation.load(Ordering::SeqCst) == gen;
            rt.block_on(async {
                let central = match first_adapter().await {
                    Ok(c) => c,
                    Err(e) => {
                        let mut l = live.lock().unwrap();
                        l.log(format!("Bluetooth: {e}"));
                        l.error = Some(e);
                        return;
                    }
                };
                let mut known: Option<(Peripheral, String)> = None;
                while current() {
                    let (r, was_up) = session(&central, &name, &mut known, &live, &ctx, &current).await;
                    let e = match r {
                        Ok(()) => "link closed".to_string(),
                        Err(e) => e,
                    };
                    if !current() {
                        break;
                    }
                    {
                        let mut l = live.lock().unwrap();
                        if l.connected || l.error.as_deref() != Some(e.as_str()) {
                            l.log(format!("Bluetooth: {e}"));
                        }
                        l.ble = None;
                        l.connected = false;
                        l.status = None; // nothing known until the next STATUS
                        l.error = Some(e);
                        l.seq += 1;
                    }
                    ctx.request_repaint();
                    sleep(if was_up { QUICK_RETRY } else { RETRY }).await;
                }
            });
        });
    }
}

async fn first_adapter() -> Result<Adapter, String> {
    let manager = Manager::new().await.map_err(|e| format!("Bluetooth is unavailable: {e}"))?;
    manager
        .adapters()
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .next()
        .ok_or_else(|| "no Bluetooth adapter found".to_string())
}

fn matches(found: Option<&str>, wanted: &str) -> bool {
    match found {
        Some(n) if wanted.is_empty() => n.starts_with(NAME_PREFIX),
        Some(n) => n.eq_ignore_ascii_case(wanted),
        None => false,
    }
}

/// Scan for the tuner and return it with its name.
async fn find(central: &Adapter, name: &str) -> Result<(Peripheral, String), String> {
    central.start_scan(ScanFilter { services: vec![SERVICE_UUID] }).await.map_err(|e| e.to_string())?;
    let deadline = Instant::now() + SCAN_TIME;
    let found = loop {
        let mut hit = None;
        for p in central.peripherals().await.map_err(|e| e.to_string())? {
            if let Ok(Some(props)) = p.properties().await {
                if matches(props.local_name.as_deref(), name) {
                    hit = Some((p, props.local_name.unwrap_or_default()));
                    break;
                }
            }
        }
        if let Some(h) = hit {
            break Ok(h);
        }
        if Instant::now() >= deadline {
            let what = if name.is_empty() { "an ATU-100".to_string() } else { format!("\"{name}\"") };
            break Err(format!("{what} not found over Bluetooth (is it on, running the Bluetooth build, and free of other connections?)"));
        }
        sleep(Duration::from_millis(500)).await;
    };
    let _ = central.stop_scan().await;
    found
}

async fn write(p: &Peripheral, ch: &Characteristic, data: &[u8]) -> Result<(), String> {
    let kind = if ch.properties.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE) {
        WriteType::WithoutResponse
    } else {
        WriteType::WithResponse
    };
    for part in data.chunks(CHUNK) {
        p.write(ch, part, kind).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn send_line(p: &Peripheral, ch: &Characteristic, line: &str) -> Result<(), String> {
    write(p, ch, format!("{line}\n").as_bytes()).await
}

async fn connect(p: &Peripheral, wait: Duration) -> Result<(), String> {
    timeout(wait, p.connect())
        .await
        .map_err(|_| "Bluetooth connect timed out".to_string())?
        .map_err(|e| e.to_string())
}

/// One connection, until it drops or the link is turned off. Reconnects to
/// `known` (the tuner found last time) before scanning again. Also returns
/// whether the link was up, which makes the next try a quick one.
async fn session(
    central: &Adapter,
    name: &str,
    known: &mut Option<(Peripheral, String)>,
    live: &LiveRef,
    ctx: &egui::Context,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> (Result<(), String>, bool) {
    let quick = match known.take() {
        Some((p, n)) if connect(&p, Duration::from_secs(5)).await.is_ok() => Some((p, n)),
        _ => None,
    };
    let (p, found_name) = match quick {
        Some(k) => k,
        None => {
            let found = match find(central, name).await {
                Ok(f) => f,
                Err(e) => return (Err(e), false),
            };
            if let Err(e) = connect(&found.0, Duration::from_secs(15)).await {
                return (Err(e), false);
            }
            found
        }
    };
    let result = run(central, &p, &found_name, live, ctx, current).await;
    let was_up = live.lock().unwrap().ble.is_some() || result.as_ref().is_err_and(|e| e.starts_with("link lost"));
    let _ = p.disconnect().await;
    *known = Some((p, found_name));
    (result, was_up)
}

async fn run(
    central: &Adapter,
    p: &Peripheral,
    found_name: &str,
    live: &LiveRef,
    ctx: &egui::Context,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<(), String> {
    p.discover_services().await.map_err(|e| e.to_string())?;
    let ch = p
        .characteristics()
        .into_iter()
        .find(|c| c.uuid == CHAR_UUID && c.service_uuid == SERVICE_UUID)
        .ok_or_else(|| format!("{found_name}: FFE0/FFE1 service not found"))?;
    p.subscribe(&ch).await.map_err(|e| e.to_string())?;
    let mut notes = p.notifications().await.map_err(|e| e.to_string())?;
    let mut events = central.events().await.map_err(|e| e.to_string())?;

    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    {
        let mut l = live.lock().unwrap();
        l.log(format!("connected to {found_name} over Bluetooth"));
        l.ble = Some(Tx(tx));
        l.ble_name = found_name.to_string();
        l.error = None;
    }
    send_line(p, &ch, "WATCH ON").await?;
    send_line(p, &ch, "STATUS").await?;

    let mut rx_text = Vec::<u8>::new();
    let mut in_civ = false;
    let mut refresh = interval(REFRESH);
    let mut health = interval(Duration::from_secs(1));
    // Seconds in a row that Windows said "not connected"; one can be a blip.
    let mut not_connected = 0;
    let since = Instant::now();
    let lost = |why: &str| Err(format!("link lost after {} s ({why})", since.elapsed().as_secs()));
    loop {
        tokio::select! {
            n = notes.next() => {
                let Some(n) = n else { return lost("notifications stopped") };
                if n.uuid != CHAR_UUID {
                    continue;
                }
                // Text lines; skip the module's CI-V frequency polls (FE ... FD),
                // which are for gpa100_server. Follow the radio sends FREQ instead.
                for &b in &n.value {
                    if in_civ {
                        in_civ = b != 0xFD;
                    } else if b == 0xFE {
                        in_civ = true;
                    } else if b == b'\n' || b == b'\r' {
                        if !rx_text.is_empty() {
                            let line = String::from_utf8_lossy(&rx_text).trim().to_string();
                            rx_text.clear();
                            on_line(&line, live);
                            ctx.request_repaint();
                        }
                    } else if rx_text.len() < 512 {
                        rx_text.push(b);
                    }
                }
            }
            line = rx.recv() => {
                let Some(line) = line else { return Ok(()) };
                send_line(p, &ch, &line).await?;
            }
            _ = refresh.tick() => send_line(p, &ch, "STATUS").await?,
            ev = events.next() => {
                if let Some(CentralEvent::DeviceDisconnected(id)) = ev {
                    if id == p.id() {
                        return lost("Windows reported a disconnect");
                    }
                }
            }
            _ = health.tick() => {
                if !current() {
                    return Ok(());
                }
                if p.is_connected().await.unwrap_or(false) {
                    not_connected = 0;
                } else {
                    not_connected += 1;
                    if not_connected >= 3 {
                        return lost("not connected for 3 s");
                    }
                }
            }
        }
    }
}

fn on_line(line: &str, live: &LiveRef) {
    let mut l = live.lock().unwrap();
    if let Some(st) = parse_status(line) {
        let was_online = l.status.as_ref().is_some_and(|o| o.online);
        if st.online != was_online {
            l.log(if st.online { "tuner is talking" } else { "tuner not talking" });
        }
        l.connected = true;
        l.error = None;
        l.status = Some(st);
        l.seq += 1;
    } else if let Some(e) = line.strip_prefix("ERR ") {
        l.log(format!("module: {e}"));
    } else if line != "OK" && !line.starts_with("OK ") {
        l.log(format!("module: {line}"));
    }
}

/// A STATUS line from the module (esp32/src/lines.rs) as the web API's
/// status, so the rest of the app needs no Bluetooth case.
pub fn parse_status(line: &str) -> Option<Status> {
    let rest = line.strip_prefix("STATUS ")?;
    let mut st = Status::default();
    let mut tuner = false;
    // The Bluetooth build has the band memory; band_note marks that.
    st.band_note = Some(String::new());
    for kv in rest.split_whitespace() {
        let Some((k, v)) = kv.split_once('=') else { continue };
        let flag = || Some(v == "1");
        match k {
            "tuner" => tuner = v == "1",
            "swr" => st.swr = v.parse().ok(),
            "power" => st.power_w = v.parse().ok(),
            "l_uh" => st.l_uh = v.parse().ok(),
            "c_pf" => st.c_pf = v.parse().ok(),
            "ind" => st.ind = v.parse().ok(),
            "cap" => st.cap = v.parse().ok(),
            "sw" => st.sw = v.parse().ok(),
            "auto" => st.auto = flag(),
            "bypass" => st.bypass = flag(),
            "tuning" => st.tuning = flag(),
            "overload" => st.overload = flag(),
            "freq" => st.freq = v.parse().ok(),
            "band" => st.band = (v != "none").then(|| v.to_string()),
            "saved" => st.saved_bands = v.split(',').filter(|b| !b.is_empty() && *b != "none").map(str::to_string).collect(),
            _ => {}
        }
    }
    st.online = tuner;
    Some(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_lines() {
        let s = parse_status(
            "STATUS module=1 tuner=1 swr=1.25 power=12.3 l_uh=1.20 c_pf=100 ind=5 cap=12 sw=1 auto=1 bypass=0 tuning=0 overload=0 freq=14074000 band=20m saved=40m,20m tx=0",
        )
        .unwrap();
        assert!(s.online && s.has_tuner_data());
        assert_eq!(s.swr, Some(1.25));
        assert_eq!(s.ind, Some(5));
        assert_eq!(s.auto, Some(true));
        assert_eq!(s.bypass, Some(false));
        assert_eq!(s.freq, Some(14_074_000));
        assert_eq!(s.band.as_deref(), Some("20m"));
        assert_eq!(s.saved_bands, vec!["40m", "20m"]);

        let s = parse_status("STATUS module=1 tuner=0 freq=0 band=none saved=none tx=0").unwrap();
        assert!(!s.online && !s.has_tuner_data());
        assert_eq!(s.band, None);
        assert!(s.saved_bands.is_empty());
        assert!(parse_status("OK").is_none());
    }

    #[test]
    fn names() {
        assert!(matches(Some("ATU-100 WR9R"), ""));
        assert!(matches(Some("ATU-100 WR9R"), "atu-100 wr9r"));
        assert!(!matches(Some("ATU-100"), "ATU-100 WR9R"));
        assert!(!matches(None, "")); // the GPA100 advertises no name
    }
}
