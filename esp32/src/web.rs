//! HTTP server: status page, JSON status, commands, the PIC programmer,
//! the stored PIC firmware (automatic update), updates of the ESP32's own
//! firmware and Wi-Fi setup.

use anyhow::Result;
use esp_idf_svc::http::server::{Configuration, EspHttpConnection, EspHttpServer, Request};
use esp_idf_svc::http::Method;
use esp_idf_svc::io::Write;
use esp_idf_svc::nvs::EspDefaultNvsPartition;

use crate::hex::{self, Image};
use crate::icsp::Options;
use crate::link::{flags, Command};
use crate::{memory_io, ota, store, wifi, PicJob, SharedRef};

/// Largest hex upload accepted (a full PIC16F1938 image is about 90 kB).
const MAX_HEX: usize = 160 * 1024;
/// Largest Wi-Fi form accepted.
const MAX_FORM: usize = 512;

type Req<'r, 'c> = Request<&'r mut EspHttpConnection<'c>>;

fn reply(req: Req, code: u16, ctype: &str, body: &str) -> Result<()> {
    req.into_response(code, None, &[("Content-Type", ctype)])?.write_all(body.as_bytes())?;
    Ok(())
}

pub fn reply_json(req: Req, code: u16, body: &str) -> Result<()> {
    reply(req, code, "application/json", body)
}

pub fn start(shared: SharedRef, nvs: EspDefaultNvsPartition, boot: std::time::Instant) -> Result<EspHttpServer<'static>> {
    let mut server = EspHttpServer::new(&Configuration {
        stack_size: 10240,
        max_uri_handlers: 24,
        ..Default::default()
    })?;

    server.fn_handler("/", Method::Get, |req| reply(req, 200, "text/html; charset=utf-8", INDEX_HTML))?;

    {
        let shared = shared.clone();
        server.fn_handler("/api/status", Method::Get, move |req| reply_json(req, 200, &status_json(&shared)))?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/cmd", Method::Post, move |req| -> Result<()> {
            let uri = req.uri().to_string();
            match parse_cmd(&uri) {
                // A command queued while the tuner is silent would run
                // whenever it next talks, possibly much later: refuse it.
                Some(_) if !shared.lock().unwrap().online() => {
                    reply_json(req, 409, &error_json("the tuner is not talking to the module"))
                }
                Some(cmd) => {
                    let mut s = shared.lock().unwrap();
                    if cmd == Command::Tune {
                        s.mem.arm(); // remember the result
                    }
                    s.outbox.push(cmd);
                    drop(s);
                    log::info!("queued {cmd:?}");
                    reply_json(req, 200, "{\"ok\":true}")
                }
                None => reply_json(req, 400, &error_json("unknown command")),
            }
        })?;
    }

    // ---- Band, frequency and saved tunes

    memory_io::register(&mut server, &shared, boot)?;

    // ---- PIC programmer

    {
        let shared = shared.clone();
        server.fn_handler("/api/pic/status", Method::Get, move |req| {
            let json = {
                let s = shared.lock().unwrap();
                format!(
                    "{{\"state\":\"{}\",\"msg\":\"{}\",\"progress\":{}}}",
                    s.pic.state,
                    json_escape(&s.pic.msg),
                    s.pic.progress
                )
            };
            reply_json(req, 200, &json)
        })?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/pic/identify", Method::Post, move |req| {
            let (code, body) = queue_job(&shared, PicJob::Identify);
            reply_json(req, code, &body)
        })?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/pic/program", Method::Post, move |mut req| {
            let write_eeprom = query_param(req.uri(), "eeprom").is_some_and(|v| v == "1");
            let (code, body) = match read_hex(&mut req) {
                Err((code, e)) => (code, error_json(&e)),
                Ok(mut img) => {
                    img.stamp(); // so the PIC reports which firmware it runs
                    queue_job(&shared, PicJob::Program(Box::new(img), Options { write_eeprom, ..Default::default() }))
                }
            };
            reply_json(req, code, &body)
        })?;
    }

    // ---- Stored firmware for automatic update

    {
        let shared = shared.clone();
        server.fn_handler("/api/pic/firmware", Method::Get, move |req| reply_json(req, 200, &firmware_json(&shared)))?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/pic/firmware", Method::Post, move |mut req| {
            let img = match read_hex(&mut req) {
                Ok(img) => img,
                Err((code, e)) => return reply_json(req, code, &error_json(&e)),
            };
            if let Err(e) = store::save(&img) {
                return reply_json(req, 500, &error_json(&format!("could not store the image: {e}")));
            }
            let (fp, words) = (img.fingerprint(), img.prog_end);
            drop(img);
            log::info!("stored PIC firmware {fp:014X}");
            {
                let mut s = shared.lock().unwrap();
                s.fw.stored = Some((fp, words));
                s.fw.attempted = false;
                s.fw.silent_checked = false;
                s.fw.announced = None;
                s.fw.note = if s.pic_fp() == Some(fp) {
                    "stored; the PIC already runs this firmware".into()
                } else {
                    "stored; the PIC will be updated when there is no RF".into()
                };
            }
            reply_json(req, 200, &firmware_json(&shared))
        })?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/pic/firmware", Method::Delete, move |req| {
            if let Err(e) = store::clear() {
                return reply_json(req, 500, &error_json(&e.to_string()));
            }
            {
                let mut s = shared.lock().unwrap();
                s.fw.stored = None;
                s.fw.announced = None;
                s.fw.note = "no firmware stored: automatic update off".into();
            }
            reply_json(req, 200, &firmware_json(&shared))
        })?;
    }

    // ---- The ESP32's own firmware

    server.fn_handler("/api/esp/firmware", Method::Get, |req| reply_json(req, 200, &esp_json()))?;

    {
        let shared = shared.clone();
        server.fn_handler("/api/esp/firmware", Method::Post, move |mut req| {
            if let Err((code, e)) = esp_claim(&req, &shared) {
                return reply_json(req, code, &error_json(&e));
            }
            match receive_firmware(&mut req) {
                Ok(b) => {
                    log::info!("ESP32 firmware {} built {} stored, restarting", b.version, b.built);
                    esp_restarting(&shared);
                    reply_json(req, 200, &format!("{{\"ok\":true,\"restart\":true,\"new\":{}}}", build_json(Some(&b))))
                }
                Err((code, e)) => {
                    log::warn!("ESP32 update: {e}");
                    shared.lock().unwrap().esp_update = false;
                    reply_json(req, code, &error_json(&e))
                }
            }
        })?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/esp/rollback", Method::Post, move |req| {
            if let Err((code, e)) = esp_claim(&req, &shared) {
                return reply_json(req, code, &error_json(&e));
            }
            match ota::go_back() {
                Ok(b) => {
                    log::info!("going back to ESP32 firmware {} built {}", b.version, b.built);
                    esp_restarting(&shared);
                    reply_json(req, 200, &format!("{{\"ok\":true,\"restart\":true,\"new\":{}}}", build_json(Some(&b))))
                }
                Err(e) => {
                    shared.lock().unwrap().esp_update = false;
                    reply_json(req, 409, &error_json(&e.to_string()))
                }
            }
        })?;
    }

    // ---- Wi-Fi

    {
        let shared = shared.clone();
        server.fn_handler("/api/wifi", Method::Get, move |req| {
            let json = {
                let s = shared.lock().unwrap();
                format!(
                    "{{\"mode\":\"{}\",\"ssid\":\"{}\",\"ip\":{},\"saved\":{},\"setup_ssid\":\"{}\"}}",
                    s.wifi.mode,
                    json_escape(&s.wifi.ssid),
                    s.wifi.ip.map(|i| format!("\"{i}\"")).unwrap_or_else(|| "null".into()),
                    s.wifi.saved,
                    wifi::SETUP_SSID
                )
            };
            reply_json(req, 200, &json)
        })?;
    }

    {
        let nvs = nvs.clone();
        server.fn_handler("/api/wifi", Method::Post, move |mut req| {
            let len: usize = req.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
            if len == 0 || len > MAX_FORM {
                return reply_json(req, 400, &error_json("send ssid and psk as a form"));
            }
            let mut body = vec![0u8; len];
            let mut got = 0;
            while got < len {
                let n = req.read(&mut body[got..])?;
                if n == 0 {
                    break;
                }
                got += n;
            }
            let body = String::from_utf8_lossy(&body[..got]).into_owned();
            let ssid = form_value(&body, "ssid").unwrap_or_default();
            let psk = form_value(&body, "psk").unwrap_or_default();
            match wifi::save_creds(&nvs, ssid.trim(), &psk) {
                Err(e) => reply_json(req, 400, &error_json(&e.to_string())),
                Ok(()) => {
                    log::info!("Wi-Fi network set to '{}', restarting", ssid.trim());
                    reply_json(req, 200, "{\"ok\":true,\"restart\":true}")?;
                    ota::confirm(); // someone reached this page: new firmware works
                    ota::restart_soon();
                    Ok(())
                }
            }
        })?;
    }

    {
        server.fn_handler("/api/wifi/forget", Method::Post, move |req| match wifi::forget_creds(&nvs) {
            Err(e) => reply_json(req, 500, &error_json(&e.to_string())),
            Ok(()) => {
                log::info!("saved Wi-Fi network forgotten, restarting");
                reply_json(req, 200, "{\"ok\":true,\"restart\":true}")?;
                ota::confirm();
                ota::restart_soon();
                Ok(())
            }
        })?;
    }

    Ok(server)
}

/// Checks that an ESP32 update may start now, and keeps the PIC programmer
/// off until it is over.
fn esp_claim(req: &Req, shared: &SharedRef) -> Result<(), (u16, String)> {
    // A web page from elsewhere cannot send this header without asking the
    // module first (CORS), so it cannot slip firmware in through a browser.
    if req.header("X-ATU-Update").is_none() {
        return Err((400, "send the header X-ATU-Update: 1".into()));
    }
    if ota::on_trial() {
        return Err((409, "new firmware has just started and is still being checked: try again in a minute".into()));
    }
    let mut s = shared.lock().unwrap();
    if s.esp_update {
        return Err((409, "the module is about to restart".into()));
    }
    if s.pic_busy() {
        return Err((409, "the PIC is being programmed: try again when it is done".into()));
    }
    if s.rf() {
        return Err((409, "stop transmitting first".into()));
    }
    s.esp_update = true;
    Ok(())
}

/// New firmware is in place: say so on the tuner's display and restart.
fn esp_restarting(shared: &SharedRef) {
    shared.lock().unwrap().outbox.push_text(&["Module", "restarting"], 10);
    ota::restart_soon();
}

/// Write an uploaded .bin file into the idle app slot, 4 kB at a time.
fn receive_firmware(req: &mut Req) -> Result<ota::Build, (u16, String)> {
    let len: usize = req.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let max = ota::max_size();
    if len < ota::HEAD_LEN || len > max {
        return Err((413, format!("send the .bin file as the request body (max {max} bytes)")));
    }
    let failed = |e: anyhow::Error| (500u16, format!("update failed: {e}"));
    let mut buf = vec![0u8; 4096];
    let mut left = len;
    let mut update = None;
    let mut build = None;
    while left > 0 {
        let want = left.min(buf.len());
        let mut got = 0;
        while got < want {
            let n = req.read(&mut buf[got..want]).map_err(|e| (400u16, format!("upload failed: {e:?}")))?;
            if n == 0 {
                return Err((400, "upload cut short".into()));
            }
            got += n;
        }
        if update.is_none() {
            // nothing is erased until the file is known to be the right kind
            build = Some(ota::identify(&buf[..want]).map_err(|e| (400u16, e))?);
            update = Some(ota::begin().map_err(failed)?);
        }
        update.as_mut().unwrap().write(&buf[..want]).map_err(failed)?;
        left -= want;
    }
    update.unwrap().finish().map_err(|e| (400u16, e.to_string()))?;
    Ok(build.unwrap())
}

fn build_json(b: Option<&ota::Build>) -> String {
    b.map(|b| format!("{{\"version\":\"{}\",\"built\":\"{}\"}}", json_escape(&b.version), json_escape(&b.built)))
        .unwrap_or_else(|| "null".into())
}

fn esp_json() -> String {
    let i = ota::info();
    format!(
        "{{\"ok\":true,\"running\":{},\"slot\":\"{}\",\"trial\":{},\"fallback\":{},\"previous\":{},\"failed\":{}}}",
        build_json(i.running.as_ref()),
        json_escape(&i.slot),
        i.trial,
        i.fallback,
        build_json(i.previous.as_ref()),
        build_json(i.failed.as_ref()),
    )
}

/// Parse an uploaded .hex file line by line, 1 kB at a time.
fn read_hex(req: &mut Req) -> Result<Image, (u16, String)> {
    let len: usize = req.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len == 0 || len > MAX_HEX {
        return Err((413, format!("send the .hex file as the request body (max {MAX_HEX} bytes)")));
    }
    let bad = |e: String| (400u16, format!("bad hex file: {e}"));
    let mut parser = hex::Parser::new().map_err(|e| (503u16, e))?;
    let mut chunk = [0u8; 1024];
    let mut line: Vec<u8> = Vec::with_capacity(96);
    let mut got = 0;
    let mut done = false;
    while got < len {
        let n = req.read(&mut chunk).map_err(|e| (400u16, format!("upload failed: {e:?}")))?;
        if n == 0 {
            break;
        }
        got += n;
        for &b in &chunk[..n] {
            if b == b'\n' {
                if !done {
                    let s = std::str::from_utf8(&line).map_err(|_| bad("file is not text".into()))?;
                    done = parser.line(s).map_err(bad)?;
                }
                line.clear();
            } else if line.len() < 600 {
                line.push(b);
            } else {
                return Err(bad("line too long".into()));
            }
        }
    }
    if !done && !line.is_empty() {
        let s = std::str::from_utf8(&line).map_err(|_| bad("file is not text".into()))?;
        parser.line(s).map_err(bad)?;
    }
    parser.finish().map_err(bad)
}

fn queue_job(shared: &SharedRef, job: PicJob) -> (u16, String) {
    let mut s = shared.lock().unwrap();
    if s.pic.job.is_some() || s.pic.state == "busy" {
        return (409, error_json("the programmer is busy"));
    }
    if s.esp_update {
        return (409, error_json("the module is updating its own firmware"));
    }
    s.pic.job = Some(job);
    s.pic.state = "queued";
    s.pic.msg = "waiting for the bus".into();
    s.pic.progress = 0;
    (202, "{\"ok\":true}".into())
}

fn fp_json(fp: Option<u64>) -> String {
    fp.map(|f| format!("\"{f:014X}\"")).unwrap_or_else(|| "null".into())
}

fn firmware_json(shared: &SharedRef) -> String {
    let s = shared.lock().unwrap();
    let stored = s.fw.stored.map(|(fp, _)| fp);
    let pic = if s.online() { s.pic_fp() } else { None };
    format!(
        "{{\"ok\":true,\"stored\":{},\"words\":{},\"pic\":{},\"online\":{},\"up_to_date\":{},\"note\":\"{}\"}}",
        fp_json(stored),
        s.fw.stored.map(|(_, w)| w).unwrap_or(0),
        fp_json(pic),
        s.online(),
        stored.is_some() && stored == pic,
        json_escape(&s.fw.note)
    )
}

pub fn error_json(msg: &str) -> String {
    format!("{{\"ok\":false,\"error\":\"{}\"}}", json_escape(msg))
}

pub fn json_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '"' => vec!['\\', '"'],
            '\\' => vec!['\\', '\\'],
            c if (c as u32) < 0x20 => vec![' '],
            c => vec![c],
        })
        .collect()
}

pub fn query_param<'a>(uri: &'a str, key: &str) -> Option<&'a str> {
    let q = uri.split_once('?')?.1;
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == key).then_some(v)
    })
}

/// Value of `key` in an application/x-www-form-urlencoded body, decoded.
fn form_value(body: &str, key: &str) -> Option<String> {
    body.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (url_decode(k) == key).then(|| url_decode(v))
    })
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_cmd(uri: &str) -> Option<Command> {
    let on = || query_param(uri, "on").map(|v| v == "1" || v == "true");
    match query_param(uri, "c")? {
        "tune" => Some(Command::Tune),
        "reset" => Some(Command::Reset),
        "wake" => Some(Command::Wake),
        "bypass" => Some(Command::Bypass(on()?)),
        "auto" => Some(Command::Auto(on()?)),
        "set" => Some(Command::SetLc {
            ind: query_param(uri, "ind")?.parse().ok()?,
            cap: query_param(uri, "cap")?.parse().ok()?,
            sw: query_param(uri, "sw")? == "1",
        }),
        _ => None,
    }
}

fn status_json(shared: &SharedRef) -> String {
    let s = shared.lock().unwrap();
    let online = s.online();
    let pending = s.outbox.pending().map(|c| format!("\"{c:?}\"")).unwrap_or_else(|| "null".into());
    match s.status {
        None => format!("{{\"online\":false,\"pending\":{pending},\"disp_type\":{},{}}}", s.disp_type, memory_io::status_fields(&s)),
        Some(st) => format!(
            concat!(
                "{{\"online\":{},\"pending\":{},\"power_w\":{:.1},\"swr\":{:.2},",
                "\"l_uh\":{:.2},\"c_pf\":{},\"ind\":{},\"cap\":{},\"sw\":{},",
                "\"auto\":{},\"bypass\":{},\"tuning\":{},\"overload\":{},",
                "\"test\":{},\"display\":{},\"disp_type\":{},\"pic_fp\":{},{}}}"
            ),
            online,
            pending,
            st.power_w(),
            st.swr(),
            st.l_nh as f32 / 1000.0,
            st.c_pf,
            st.ind,
            st.cap,
            st.has(flags::SW) as u8,
            st.has(flags::AUTO),
            st.has(flags::BYPASS),
            st.has(flags::TUNING),
            st.has(flags::OVERLOAD),
            st.has(flags::TEST),
            st.has(flags::DISPLAY_ON),
            s.disp_type,
            fp_json(s.pic_fp()),
            memory_io::status_fields(&s),
        ),
    }
}

const INDEX_HTML: &str = r##"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>ATU-100</title>
<style>
 body{font-family:system-ui,sans-serif;max-width:28rem;margin:1rem auto;padding:0 1rem;background:#111;color:#eee}
 h1{font-size:1.3rem;margin:.2rem 0 1rem}
 .grid{display:grid;grid-template-columns:1fr 1fr;gap:.5rem}
 .tile{background:#222;border-radius:.5rem;padding:.6rem .8rem}
 .tile b{display:block;font-size:1.6rem;font-variant-numeric:tabular-nums}
 .tile span{font-size:.8rem;color:#aaa}
 .row{display:flex;gap:.5rem;margin:.8rem 0;flex-wrap:wrap}
 button{flex:1;padding:.7rem;font-size:1rem;border:0;border-radius:.5rem;background:#2a5;color:#fff}
 button:disabled{opacity:.4} button.off{background:#444} button.warn{background:#a52}
 #st{font-size:.85rem;color:#aaa} .bad{color:#f66!important}
 details{margin-top:1rem} summary{cursor:pointer} .mono{font-family:monospace;font-size:.85rem}
 input[type=range]{width:100%} input[type=text],input[type=password]{width:100%;box-sizing:border-box;padding:.5rem;font-size:1rem}
 .bands{display:grid;grid-template-columns:repeat(4,1fr);gap:.4rem} .bands button{padding:.6rem 0;background:#444} .bands button.saved{background:#364} .bands button.on{background:#2a5}
 table{border-collapse:collapse;font-size:.75rem;font-variant-numeric:tabular-nums} th,td{padding:.25rem .5rem .25rem 0;text-align:left;border-bottom:1px solid #333} th{color:#aaa} a{color:#6cf}
 h3{font-size:1rem;margin:1rem 0 .3rem} .note{font-size:.85rem;color:#aaa}
</style></head><body>
<h1>ATU-100 <span id="st">connecting…</span></h1>
<div class="grid">
 <div class="tile"><span>Power</span><b id="pw">–</b></div>
 <div class="tile"><span>SWR</span><b id="swr">–</b></div>
 <div class="tile"><span>L</span><b id="l">–</b></div>
 <div class="tile"><span>C</span><b id="c">–</b></div>
</div>
<div class="row">
 <button onclick="cmd('tune')">Tune</button>
 <button class="warn" onclick="cmd('reset')">Reset</button>
</div>
<div class="row">
 <button id="byp" onclick="cmd('bypass','&on='+(S.bypass?0:1))">Bypass</button>
 <button id="aut" onclick="cmd('auto','&on='+(S.auto?0:1))">Auto</button>
</div>
<h3>Band</h3>
<div class="bands" id="bands"></div>
<p class="note" id="bnote">Pick the band the radio is on. The last good match there is set again before you transmit, and new ones are saved.</p>
<details id="memd"><summary>Saved settings</summary>
 <div style="overflow-x:auto"><table id="mems"></table></div>
 <p class="note" id="memn"></p>
 <p><a href="/api/memory.csv" download="atu100-tunes.csv">Save as a CSV file (opens in Excel)</a></p>
 <div class="row">
  <button onclick="mem('POST')">Save L/C now</button>
  <button class="off" id="mfb" onclick="memforget(S.band)">Forget band</button>
  <button class="off" onclick="memforget('all')">Forget all</button>
 </div>
</details>
<details><summary>Manual L / C</summary>
 <p>L relays <output id="iv">0</output><input type="range" id="ind" min="0" max="127"></p>
 <p>C relays <output id="cv">0</output><input type="range" id="cap" min="0" max="127"></p>
 <p><label><input type="checkbox" id="sw"> C on output side</label></p>
 <button onclick="cmd('set','&ind='+ind.value+'&cap='+cap.value+'&sw='+(sw.checked?1:0))">Set</button>
</details>
<details id="fwd"><summary>PIC firmware</summary>
 <p class="mono" id="fws">–</p>
 <p><input type="file" id="hexf" accept=".hex"></p>
 <h3>Automatic update</h3>
 <p class="note">The stored file is programmed into the PIC whenever the PIC runs different firmware, after 5 s with no RF. The tuner's display shows "PIC update" first. Settings in EEPROM are kept, or set to defaults if there are none.</p>
 <div class="row">
  <button onclick="store()">Store for auto-update</button>
  <button class="off" onclick="unstore()">Remove stored</button>
 </div>
 <h3>Program now</h3>
 <p><label><input type="checkbox" id="eep"> Also write EEPROM (replaces saved settings)</label></p>
 <div class="row">
  <button class="off" onclick="pic('identify')">Read chip ID</button>
  <button class="warn" onclick="program()">Program PIC</button>
 </div>
 <p id="pst" class="mono">–</p>
</details>
<details id="esd"><summary>Module firmware (ESP32)</summary>
 <p class="mono" id="ess">–</p>
 <p><input type="file" id="binf" accept=".bin"></p>
 <div class="row">
  <button id="esu" onclick="espup()">Update module</button>
  <button id="esb" class="off" onclick="espback()">Go back to previous</button>
 </div>
 <p id="esp" class="mono"></p>
 <p class="note">Pick atu100-esp32.bin from the build. The module restarts with it, and keeps it only if it gets back on Wi-Fi; otherwise it returns to the firmware it runs now. Don't switch it off for a minute after the restart.</p>
</details>
<details id="wfd"><summary>Wi-Fi</summary>
 <p class="mono" id="wfs">–</p>
 <form id="wff" onsubmit="return savewifi()">
  <p><input type="text" name="ssid" id="ssid" placeholder="Network name" maxlength="32" autocomplete="off"></p>
  <p><input type="password" name="psk" id="psk" placeholder="Password (empty for an open network)" maxlength="63"></p>
  <div class="row"><button type="submit">Save and restart</button><button type="button" class="off" onclick="forget()">Forget saved</button></div>
 </form>
 <p class="note">If the network cannot be joined, the tuner opens the access point "ATU-100" (no password): join it and browse to http://192.168.71.1/.</p>
</details>
<script>
let S={};
const $=id=>document.getElementById(id);
ind.oninput=()=>iv.value=ind.value; cap.oninput=()=>cv.value=cap.value;
async function cmd(c,extra=''){await fetch('/api/cmd?c='+c+extra,{method:'POST'});poll();}
for(const b of ['160m','80m','60m','40m','30m','20m','17m','15m','12m','10m','6m']){
 const e=document.createElement('button'); e.textContent=b; e.id='b'+b;
 e.onclick=async()=>{await fetch('/api/freq?band='+b,{method:'POST'});poll();}; $('bands').append(e);
}
function bandshow(){
 for(const e of $('bands').children)e.className=e.textContent==S.band?'on':S.saved_bands.includes(e.textContent)?'saved':'';
 if(S.band_note)$('bnote').textContent=(S.freq?(S.freq/1e6).toFixed(3)+' MHz, ':'')+S.band_note;
 $('mfb').disabled=!S.band; $('mfb').textContent=S.band?'Forget '+S.band:'Forget band';
}
async function mem(method,q=''){
 const j=await (await fetch('/api/memory'+q,{method})).json(); if(!j.ok){alert(j.error);return;}
 // the same table as the file, so the two always agree
 const rows=(await (await fetch('/api/memory.csv')).text()).trim().split('\r\n').map(r=>r.split(','));
 $('mems').replaceChildren(...rows.map((r,i)=>{
  const tr=document.createElement('tr');
  tr.append(...r.map(x=>{const c=document.createElement(i?'td':'th');c.textContent=x;return c;})); return tr;
 }));
 $('memn').textContent=rows.length>1?'':'Nothing saved yet.';
 if(method!='GET')poll();
}
function memforget(b){if(confirm('Forget what is saved for '+(b=='all'?'all bands':b)+'?'))mem('DELETE','?band='+b);}
$('memd').ontoggle=()=>{if($('memd').open)mem('GET');};
async function poll(){
 try{
  S=await (await fetch('/api/status')).json();
  const st=$('st'); bandshow();
  if(!S.online){st.textContent='tuner offline';st.className='bad';return;}
  st.className='';
  st.textContent=S.tuning?'tuning…':S.test?'test mode':S.overload?'OVERLOAD':(S.pending?'sending '+S.pending:'online');
  $('pw').textContent=S.power_w.toFixed(1)+' W';
  $('swr').textContent=S.swr>0?S.swr.toFixed(2):'–';
  $('l').textContent=S.l_uh.toFixed(2)+' µH';
  $('c').textContent=S.c_pf+' pF';
  $('byp').className=S.bypass?'':'off';
  $('aut').className=S.auto?'':'off';
 }catch(e){$('st').textContent='no connection';$('st').className='bad';}
}
async function pic(what,body){
 const r=await fetch('/api/pic/'+what,{method:'POST',body});
 const j=await r.json(); if(!j.ok){$('pst').textContent=j.error;$('pst').className='bad';return;}
 picpoll();
}
async function program(){
 const f=hexf.files[0]; if(!f){alert('Choose the .hex file first');return;}
 if(!confirm('Erase and reprogram the PIC with '+f.name+'?'+(eep.checked?'\nThe EEPROM (saved settings) will be overwritten.':'')))return;
 pic('program?eeprom='+(eep.checked?1:0),f);
}
let pt=null;
async function picpoll(){
 const j=await (await fetch('/api/pic/status')).json();
 $('pst').className=j.state=='error'?'bad':'';
 $('pst').textContent=j.state+(j.msg?': '+j.msg:'')+(j.state=='busy'?' ('+j.progress+'%)':'');
 clearTimeout(pt); if(j.state=='busy'||j.state=='queued')pt=setTimeout(picpoll,500);
 fwshow(await (await fetch('/api/pic/firmware')).json());
}
function fwshow(j){
 const e=$('fws');
 if(!j.ok){e.textContent=j.error;e.className='mono bad';return;}
 e.className='mono';
 e.textContent='stored: '+(j.stored||'none')+'\nPIC: '+(j.pic||(j.online?'unknown (old firmware)':'offline'))+
  (j.stored&&j.pic?(j.up_to_date?'  (up to date)':'  (update pending)'):'')+(j.note?'\n'+j.note:'');
 e.style.whiteSpace='pre-line';
}
async function store(){
 const f=hexf.files[0]; if(!f){alert('Choose the .hex file first');return;}
 $('fws').textContent='uploading…';
 fwshow(await (await fetch('/api/pic/firmware',{method:'POST',body:f})).json());
}
async function unstore(){
 if(!confirm('Remove the stored firmware? Automatic updates stop.'))return;
 fwshow(await (await fetch('/api/pic/firmware',{method:'DELETE'})).json());
}
async function wifishow(){
 const j=await (await fetch('/api/wifi')).json();
 $('wfs').textContent=(j.mode=='setup'?'setup access point '+j.setup_ssid+(j.ssid?', still trying '+j.ssid:''):
  j.mode=='client'?'connected to '+j.ssid:j.mode)+(j.ip?' — '+j.ip:'')+(j.saved?' (saved here)':' (built in)');
 if(j.mode=='setup')$('wfd').open=true;
}
async function savewifi(){
 const body=new URLSearchParams(new FormData($('wff')));
 const j=await (await fetch('/api/wifi',{method:'POST',body})).json();
 $('wfs').textContent=j.ok?'saved: the tuner restarts and joins '+$('ssid').value+'. Its new address is shown on the tuner\'s display.':j.error;
 return false;
}
async function forget(){
 if(!confirm('Forget the saved network and restart?'))return;
 const j=await (await fetch('/api/wifi/forget',{method:'POST'})).json();
 $('wfs').textContent=j.ok?'forgotten: restarting':j.error;
}
const bn=b=>b?b.version+' built '+b.built+' UTC':'none';
let E=null,upd=false;
async function espget(ms){return (await fetch('/api/esp/firmware',{signal:AbortSignal.timeout(ms||4000)})).json();}
function espshow(j){
 E=j; const e=$('ess'); e.style.whiteSpace='pre-line';
 e.textContent='running: '+bn(j.running)+'\nprevious: '+bn(j.previous)+
  (j.failed?'\ndid not start: '+bn(j.failed):'')+(j.trial?'\nnew firmware, being checked…':'')+
  (j.fallback?'':'\nno fallback: flash the module once over USB');
 $('esb').disabled=!j.previous||j.trial; $('esu').disabled=j.trial;
}
function espmsg(t,bad){$('esp').textContent=t;$('esp').className='mono'+(bad?' bad':'');}
function espsend(url,body){
 return new Promise((ok,no)=>{
  const x=new XMLHttpRequest(); x.open('POST',url); x.setRequestHeader('X-ATU-Update','1');
  x.upload.onprogress=e=>espmsg(e.loaded<e.total?'uploading… '+Math.round(100*e.loaded/e.total)+'%':'sent; the module is checking it…');
  x.onload=()=>{try{const j=JSON.parse(x.responseText);j.ok?ok(j):no(j.error);}catch(e){no('unexpected reply');}};
  x.onerror=()=>no('the connection was lost'); x.send(body);
 });
}
async function espdo(url,body){
 upd=true; $('esu').disabled=$('esb').disabled=true;
 try{
  const old=E.running, want=(await espsend(url,body)).new;
  const is=(a,b)=>a&&b&&a.version==b.version&&a.built==b.built;
  espmsg('installed: restarting…');
  const t0=Date.now(); let seen=false;
  while(Date.now()-t0<330000){
   await new Promise(r=>setTimeout(r,2000));
   let j; try{j=await espget(3000);}catch(e){seen=true;continue;}
   if(is(j.running,want)&&(seen||!is(old,want))){
    espshow(j);
    if(!j.trial){espmsg('done: running '+bn(j.running));return;}
    espmsg('new firmware is running, being checked…');
   }else if(is(j.failed,want)){espshow(j);espmsg('the new firmware did not work: back on '+bn(j.running),true);return;}
  }
  espmsg('no answer yet. Its address may have changed: see the tuner\'s display.',true);
 }catch(e){espmsg('not updated: '+e,true);}
 finally{upd=false;espget().then(espshow).catch(()=>{});}
}
function espup(){
 const f=binf.files[0]; if(!f){alert('Choose atu100-esp32.bin first');return;}
 if(confirm('Update the module with '+f.name+'?'))espdo('/api/esp/firmware',f);
}
function espback(){if(confirm('Go back to '+bn(E.previous)+'?'))espdo('/api/esp/rollback',null);}
poll();setInterval(()=>{if(!upd)poll();},1000);picpoll();wifishow();espget().then(espshow).catch(()=>{});
</script></body></html>
"##;
