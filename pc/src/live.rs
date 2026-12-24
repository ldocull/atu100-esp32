//! Shared live state, kept current by a polling thread.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::api::{self, Client, Cmd, EspFirmware, Firmware, PicJob, Point, Status, Wifi};
use crate::ble;

pub const POLL: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct Live {
    /// Address being polled. Empty: not connected.
    pub host: String,
    /// Connected (or connecting) over Bluetooth instead of Wi-Fi: no polling.
    pub via_ble: bool,
    /// The open Bluetooth link.
    pub ble: Option<ble::Tx>,
    /// Name of the tuner the Bluetooth link found.
    pub ble_name: String,
    /// The module answered the last poll.
    pub connected: bool,
    pub error: Option<String>,
    pub status: Option<Status>,
    pub firmware: Option<Firmware>,
    pub wifi: Option<Wifi>,
    pub pic_job: Option<PicJob>,
    /// The module's own firmware; an error if it is too old to say.
    pub esp: Option<Result<EspFirmware, String>>,
    pub esp_job: Option<EspJob>,
    /// The radio's frequency from rigctld, or why there is none. None: not following.
    pub radio: Option<Result<u64, String>>,
    /// Saved settings, read when the list is open.
    pub points: Vec<Point>,
    /// Message while a search is running.
    pub searching: Option<String>,
    pub log: VecDeque<String>,
    pub bridge_clients: usize,
    pub bridge_error: Option<String>,
    /// Counts status updates, so bridge clients can tell when there is news.
    pub seq: u64,
    started: Option<Instant>,
}

/// An update of the module's own firmware, as shown on its tab.
#[derive(Clone, Default)]
pub struct EspJob {
    pub msg: String,
    /// 0..1 while the file is being sent
    pub progress: Option<f32>,
    /// None while it runs, then whether it worked
    pub ok: Option<bool>,
}

pub type LiveRef = Arc<Mutex<Live>>;

impl Live {
    pub fn new() -> LiveRef {
        Arc::new(Mutex::new(Live { started: Some(Instant::now()), ..Default::default() }))
    }

    pub fn log(&mut self, msg: impl Into<String>) {
        let t = self.started.map(|s| s.elapsed().as_secs_f32()).unwrap_or(0.0);
        let m = msg.into();
        self.log.push_back(format!("[{:>7.1}s] {m}", t));
        while self.log.len() > 500 {
            self.log.pop_front();
        }
    }

    /// The web API, over Wi-Fi only.
    pub fn client(&self) -> Option<Client> {
        (!self.via_ble && !self.host.is_empty()).then(|| Client::new(&self.host, Duration::from_millis(1500)))
    }

    /// Whichever link is in use, for operating the tuner.
    pub fn link(&self) -> Option<Link> {
        if self.via_ble {
            self.ble.clone().map(Link::Ble)
        } else {
            self.client().map(Link::Wifi)
        }
    }

    /// The tuner (PIC) is talking to the module right now.
    pub fn tuner_online(&self) -> bool {
        self.connected && self.status.as_ref().is_some_and(|s| s.online)
    }
}

/// Operating the tuner over Wi-Fi (web API) or Bluetooth (text lines).
#[derive(Clone)]
pub enum Link {
    Wifi(Client),
    Ble(ble::Tx),
}

impl Link {
    pub fn send(&self, cmd: Cmd) -> api::Result<()> {
        match self {
            Link::Wifi(c) => c.send(cmd),
            Link::Ble(t) => t.line(cmd.line()),
        }
    }

    /// Where the radio is: `hz=14074000` or `band=20m`, as for
    /// `Client::report`. Returns the band, or "none".
    pub fn report(&self, what: &str) -> api::Result<String> {
        match self {
            Link::Wifi(c) => c.report(what),
            Link::Ble(t) => match what.split_once('=') {
                Some(("hz", hz)) => {
                    let hz: u32 = hz.parse().map_err(|_| format!("bad frequency {hz}"))?;
                    t.line(format!("FREQ {hz}"))?;
                    Ok(api::band_of(hz).to_string())
                }
                Some(("band", b)) => {
                    t.line(format!("BAND {b}"))?;
                    Ok(b.to_string())
                }
                _ => Err(format!("cannot report {what}")),
            },
        }
    }
}

/// Poll the module forever: status 4 times a second, the rest less often.
pub fn spawn_poller(live: LiveRef, ctx: egui::Context) {
    std::thread::spawn(move || {
        let mut n: u64 = 0;
        let mut client: Option<(String, Client)> = None;
        loop {
            n += 1;
            let (host, via_ble) = {
                let l = live.lock().unwrap();
                (l.host.clone(), l.via_ble)
            };
            // Over Bluetooth the module sends its status itself (ble.rs).
            if host.is_empty() || via_ble {
                client = None;
                std::thread::sleep(POLL);
                continue;
            }
            if client.as_ref().is_none_or(|(h, _)| *h != host) {
                client = Some((host.clone(), Client::new(&host, Duration::from_millis(1500))));
                n = 0;
            }
            // The module serves one request at a time, so don't ask while it
            // takes new firmware and restarts; esp_update.rs does the asking.
            if live.lock().unwrap().esp_job.as_ref().is_some_and(|j| j.ok.is_none()) {
                n = 0;
                std::thread::sleep(POLL);
                continue;
            }
            let c = &client.as_ref().unwrap().1;

            let status = c.status();
            let busy_job = live
                .lock()
                .unwrap()
                .pic_job
                .as_ref()
                .is_some_and(|j| j.state == "busy" || j.state == "queued");
            let firmware = (n % 8 == 0 || busy_job).then(|| c.firmware());
            let job = (n % 8 == 0 || busy_job).then(|| c.pic_job());
            let wifi = (n % 20 == 0).then(|| c.wifi());
            let esp = (n % 20 == 0 && status.is_ok()).then(|| c.esp_firmware());

            {
                let mut l = live.lock().unwrap();
                if l.host != host || l.via_ble {
                    continue; // changed while we were asking
                }
                match status {
                    Ok(s) => {
                        if !l.connected {
                            l.log(format!("connected to the module at {host}"));
                        }
                        let was_online = l.status.as_ref().is_some_and(|o| o.online);
                        if s.online != was_online {
                            l.log(if s.online { "tuner is talking" } else { "tuner not talking" });
                        }
                        l.connected = true;
                        l.error = None;
                        l.status = Some(s);
                        l.seq += 1;
                    }
                    Err(e) => {
                        if l.connected {
                            l.log(format!("lost the module: {e}"));
                        }
                        l.connected = false;
                        l.error = Some(e);
                        l.seq += 1;
                    }
                }
                if let Some(Ok(f)) = firmware {
                    l.firmware = Some(f);
                }
                if let Some(Ok(j)) = job {
                    let changed = l.pic_job.as_ref().is_none_or(|o| o.state != j.state || o.msg != j.msg);
                    if changed && !j.msg.is_empty() && j.state != "idle" {
                        l.log(format!("programmer: {} - {}", j.state, j.msg));
                    }
                    l.pic_job = Some(j);
                }
                if let Some(e) = esp {
                    l.esp = Some(e);
                }
                if let Some(Ok(w)) = wifi {
                    l.wifi = Some(w);
                }
            }
            ctx.request_repaint();
            std::thread::sleep(POLL);
        }
    });
}
