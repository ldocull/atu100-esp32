//! Shared live state, kept current by a polling thread.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::api::{Client, Firmware, PicJob, Status, Wifi};

pub const POLL: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct Live {
    /// Address being polled. Empty: not connected.
    pub host: String,
    /// The module answered the last poll.
    pub connected: bool,
    pub error: Option<String>,
    pub status: Option<Status>,
    pub firmware: Option<Firmware>,
    pub wifi: Option<Wifi>,
    pub pic_job: Option<PicJob>,
    /// Message while a search is running.
    pub searching: Option<String>,
    pub log: VecDeque<String>,
    pub bridge_clients: usize,
    pub bridge_error: Option<String>,
    /// Counts status updates, so bridge clients can tell when there is news.
    pub seq: u64,
    started: Option<Instant>,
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

    pub fn client(&self) -> Option<Client> {
        (!self.host.is_empty()).then(|| Client::new(&self.host, Duration::from_millis(1500)))
    }

    /// The tuner (PIC) is talking to the module right now.
    pub fn tuner_online(&self) -> bool {
        self.connected && self.status.as_ref().is_some_and(|s| s.online)
    }
}

/// Poll the module forever: status 4 times a second, the rest less often.
pub fn spawn_poller(live: LiveRef, ctx: egui::Context) {
    std::thread::spawn(move || {
        let mut n: u64 = 0;
        let mut client: Option<(String, Client)> = None;
        loop {
            n += 1;
            let host = live.lock().unwrap().host.clone();
            if host.is_empty() {
                client = None;
                std::thread::sleep(POLL);
                continue;
            }
            if client.as_ref().is_none_or(|(h, _)| *h != host) {
                client = Some((host.clone(), Client::new(&host, Duration::from_millis(1500))));
                n = 0;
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

            {
                let mut l = live.lock().unwrap();
                if l.host != host {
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
                if let Some(Ok(w)) = wifi {
                    l.wifi = Some(w);
                }
            }
            ctx.request_repaint();
            std::thread::sleep(POLL);
        }
    });
}
