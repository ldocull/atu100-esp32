//! Connects the tuning memory (memory.rs) to the tuner, to flash (NVS
//! namespace "tunemem", one blob per band) and to the web API:
//!
//! - `POST /api/freq?hz=14074000`: the radio's frequency. Send it when it
//!   changes, and again every few seconds.
//! - `POST /api/freq?band=20m`: only the band is known (a band button).
//! - `GET /api/memory`: everything saved.
//! - `GET /api/memory.csv`: the same as a file for a spreadsheet.
//! - `POST /api/memory`: save the relays as they are for the present band
//!   or frequency.
//! - `DELETE /api/memory?band=20m`, or `?band=all`: forget.

use std::fmt::Write;
use std::time::Duration;

use anyhow::Result;
use esp_idf_svc::http::server::EspHttpServer;
use esp_idf_svc::http::Method;
use esp_idf_svc::io::Write as _;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use log::{info, warn};

use crate::link::{flags, Command, Status};
use crate::memory::{band_by_name, Memory, Sample, Tuned, MAX_PER_BAND};
use crate::tune_memory::{Setting, BANDS};
use crate::web::{error_json, json_escape, query_param, reply_json};
use crate::{Shared, SharedRef};

const NVS_NS: &str = "tunemem";
/// 1 W in 0.1 W units: the PIC reports no SWR below this.
const RF_MIN: i16 = 10;

fn nvs(part: &EspDefaultNvsPartition) -> Result<EspNvs<NvsDefault>> {
    Ok(EspNvs::new(part.clone(), NVS_NS, true)?)
}

/// Read what earlier runs saved.
pub fn load(part: &EspDefaultNvsPartition) -> Memory {
    let mut mem = Memory::default();
    let n = match nvs(part) {
        Ok(n) => n,
        Err(e) => {
            warn!("tuning memory: {e}");
            return mem;
        }
    };
    let mut buf = [0u8; 1 + 12 * MAX_PER_BAND];
    for (b, band) in BANDS.iter().enumerate() {
        match n.get_blob(band.name, &mut buf) {
            Ok(Some(bytes)) => {
                if mem.load(b, bytes) {
                    info!("tuning memory: {} saved on {}", mem.points(b).len(), band.name);
                } else {
                    warn!("tuning memory: {} is unreadable, ignored", band.name);
                }
            }
            Ok(None) => {}
            Err(e) => warn!("tuning memory: {}: {e}", band.name),
        }
    }
    mem
}

/// Write changed bands to flash. Called once a second from the main loop.
pub fn flush(shared: &SharedRef, part: &EspDefaultNvsPartition) {
    let dirty = shared.lock().unwrap().mem.take_dirty();
    for (b, bytes) in dirty {
        if let Err(e) = nvs(part).and_then(|mut n| Ok(n.set_blob(BANDS[b].name, &bytes)?)) {
            warn!("tuning memory: could not save {}: {e}", BANDS[b].name);
            shared.lock().unwrap().mem.mark_dirty(b);
        }
    }
}

fn setting(st: &Status) -> Setting {
    Setting { ind: st.ind & 0x7F, cap: st.cap & 0x7F, c_out: st.has(flags::SW) }
}

/// Show the memory a new status frame, and send the tuner what it recalls.
/// Called from the link task without the lock held.
pub fn on_status(shared: &SharedRef, st: &Status, now: Duration) {
    let sample = Sample {
        quiet: !st.busy(),
        rf: st.has(flags::P_HIGH) && st.power_raw > 0 || st.power_raw >= RF_MIN,
        hold: st.flags & (flags::BYPASS | flags::TEST | flags::TUNING | flags::OVERLOAD) != 0,
        setting: setting(st),
        swr: st.swr_raw.max(0) as u16,
    };
    let job = {
        let mut s = shared.lock().unwrap();
        let idle = s.outbox.pending().is_none() && !s.pic_busy();
        s.mem.sample(&sample, idle, now)
    };
    let Some(job) = job else { return };
    let recall = job.solve(); // may take a moment: not under the lock
    let mut s = shared.lock().unwrap();
    // A command from the web page may have come in meanwhile: that one wins.
    if s.outbox.pending().is_some() || s.pic_busy() {
        return;
    }
    if let Some(x) = s.mem.recalled(&job, recall, sample.setting) {
        info!("tuning memory: {} -> {x:?}", s.mem.note);
        s.outbox.push(Command::SetLcNoRf { ind: x.ind, cap: x.cap, sw: x.c_out });
    }
}

/// Fields for /api/status: where the radio is, and what the memory did.
pub fn status_fields(s: &Shared) -> String {
    let t = s.mem.tuned();
    let saved: Vec<String> =
        BANDS.iter().enumerate().filter(|(b, _)| !s.mem.points(*b).is_empty()).map(|(_, x)| format!("\"{}\"", x.name)).collect();
    format!(
        "\"freq\":{},\"band\":{},\"band_note\":\"{}\",\"saved_bands\":[{}]",
        t.map_or(0, Tuned::hz),
        t.and_then(Tuned::band).map_or("null".into(), |b| format!("\"{}\"", BANDS[b].name)),
        json_escape(&s.mem.note),
        saved.join(",")
    )
}

fn memory_json(s: &Shared) -> String {
    let mut out = format!("{{\"ok\":true,{},\"points\":[", status_fields(s));
    let mut sep = "";
    for (b, band) in BANDS.iter().enumerate() {
        for p in s.mem.points(b) {
            let x = p.setting;
            let _ = write!(
                out,
                "{sep}{{\"band\":\"{}\",\"freq\":{},\"ind\":{},\"cap\":{},\"sw\":{},\"swr\":{:.2}}}",
                band.name,
                p.hz,
                x.ind,
                x.cap,
                x.c_out as u8,
                p.swr as f32 / 100.0
            );
            sep = ",";
        }
    }
    out.push_str("]}");
    out
}

fn parse_tuned(uri: &str) -> Option<Tuned> {
    if let Some(b) = query_param(uri, "band") {
        return band_by_name(b).map(Tuned::Band);
    }
    let hz: u32 = query_param(uri, "hz")?.parse().ok()?;
    (100_000..=500_000_000).contains(&hz).then_some(Tuned::Freq(hz))
}

pub fn register(server: &mut EspHttpServer<'static>, shared: &SharedRef, boot: std::time::Instant) -> Result<()> {
    {
        let shared = shared.clone();
        server.fn_handler("/api/freq", Method::Post, move |req| -> Result<()> {
            let Some(t) = parse_tuned(req.uri()) else {
                return reply_json(req, 400, &error_json("use hz=14074000 or band=20m"));
            };
            let body = {
                let mut s = shared.lock().unwrap();
                s.mem.report(t, boot.elapsed());
                format!("{{\"ok\":true,{}}}", status_fields(&s))
            };
            reply_json(req, 200, &body)
        })?;
    }
    {
        let shared = shared.clone();
        server.fn_handler("/api/memory", Method::Get, move |req| {
            let body = memory_json(&shared.lock().unwrap());
            reply_json(req, 200, &body)
        })?;
    }
    {
        let shared = shared.clone();
        server.fn_handler("/api/memory.csv", Method::Get, move |req| -> Result<()> {
            let body = shared.lock().unwrap().mem.csv();
            let headers = [
                ("Content-Type", "text/csv; charset=utf-8"),
                ("Content-Disposition", "attachment; filename=\"atu100-tunes.csv\""),
                ("Cache-Control", "no-store"),
            ];
            req.into_response(200, None, &headers)?.write_all(body.as_bytes())?;
            Ok(())
        })?;
    }
    {
        let shared = shared.clone();
        server.fn_handler("/api/memory", Method::Post, move |req| {
            let r = {
                let mut s = shared.lock().unwrap();
                match s.status.filter(|_| s.online()) {
                    None => Err("the tuner is not talking to the module"),
                    Some(st) if st.has(flags::BYPASS) => Err("the tuner is in bypass"),
                    Some(st) if st.has(flags::TUNING) => Err("a tune is running"),
                    Some(st) if s.mem.save(setting(&st), st.swr_raw.max(0) as u16) => Ok(memory_json(&s)),
                    Some(_) => Err("choose a band first"),
                }
            };
            match r {
                Ok(body) => reply_json(req, 200, &body),
                Err(e) => reply_json(req, 409, &error_json(e)),
            }
        })?;
    }
    {
        let shared = shared.clone();
        server.fn_handler("/api/memory", Method::Delete, move |req| {
            let band = match query_param(req.uri(), "band") {
                Some("all") => None,
                Some(b) if band_by_name(b).is_some() => band_by_name(b),
                _ => return reply_json(req, 400, &error_json("use band=20m or band=all")),
            };
            let body = {
                let mut s = shared.lock().unwrap();
                s.mem.forget(band);
                memory_json(&s)
            };
            reply_json(req, 200, &body)
        })?;
    }
    Ok(())
}
