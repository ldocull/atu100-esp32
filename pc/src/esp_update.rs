//! Updating the module's own firmware: send it, then watch the module restart
//! until it has kept the new firmware or gone back to the old.

use std::time::{Duration, Instant};

use eframe::egui;

use crate::api::{Build, Client, Result};
use crate::live::{EspJob, LiveRef};

pub enum Job {
    /// a .bin file
    Install(Vec<u8>),
    GoBack,
}

/// The module gives new firmware up after 3 minutes and may wait for RF to
/// stop first; allow for that and two restarts.
const WATCH: Duration = Duration::from_secs(330);

/// `host` is the address `client` talks to. Every message starts with it: the
/// address box may say something else by now, and there may be two tuners.
pub fn start(live: LiveRef, host: String, client: Client, job: Job, ctx: egui::Context) {
    live.lock().unwrap().esp_job = Some(EspJob { msg: format!("{host}: starting"), ..Default::default() });
    std::thread::spawn(move || {
        let show = |msg: String, progress: Option<f32>| {
            let msg = format!("{host}: {msg}");
            let mut l = live.lock().unwrap();
            if l.esp_job.as_ref().is_none_or(|j| j.msg != msg) {
                l.log(format!("module firmware: {msg}"));
            }
            l.esp_job = Some(EspJob { msg, progress, ok: None });
            drop(l);
            ctx.request_repaint();
        };
        let r = run(&client, job, &show, Duration::from_secs(2));
        let ok = r.is_ok();
        let msg = format!("{host}: {}", r.unwrap_or_else(|e| e));
        let esp = client.esp_firmware();
        let mut l = live.lock().unwrap();
        l.log(format!("module firmware: {msg}"));
        l.esp_job = Some(EspJob { msg, progress: None, ok: Some(ok) });
        if esp.is_ok() {
            l.esp = Some(esp);
        }
        drop(l);
        ctx.request_repaint();
    });
}

/// Does the whole update. Returns what to tell the user.
pub fn run(client: &Client, job: Job, show: &dyn Fn(String, Option<f32>), every: Duration) -> Result<String> {
    let old = client.esp_firmware()?.running;
    let want = match job {
        Job::Install(bin) => {
            let total = bin.len().max(1) as f32;
            client.update_esp(&bin, |sent| {
                let p = sent as f32 / total;
                // Windows takes the last part of the file before the module has it
                show(if p < 1.0 { "sending" } else { "sent; the module is checking it" }.into(), (p < 1.0).then_some(p));
            })
        }
        Job::GoBack => client.esp_go_back(),
    }
    .map_err(|e| format!("not updated: {e}"))?;
    show(format!("installed {want}; restarting"), None);
    watch(client, old, want, show, every)
}

fn watch(client: &Client, old: Option<Build>, want: Build, show: &dyn Fn(String, Option<f32>), every: Duration) -> Result<String> {
    let same = old.as_ref() == Some(&want);
    let t = Instant::now();
    let mut gone = false;
    while t.elapsed() < WATCH {
        std::thread::sleep(every);
        let Ok(f) = client.esp_firmware() else {
            gone = true;
            continue;
        };
        if f.running.as_ref() == Some(&want) && (gone || !same) {
            if !f.trial {
                return Ok(format!("done: running {want}"));
            }
            show("the new firmware is running and being checked; leave the module on".into(), None);
        } else if f.failed.as_ref() == Some(&want) {
            let now = f.running.map(|b| b.to_string()).unwrap_or_default();
            return Err(format!("the new firmware did not work, so the module went back to {now}"));
        }
    }
    Err("the module has not answered since the restart. Its address may have changed: look at the tuner's display, or press Find.".into())
}
