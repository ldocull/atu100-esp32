//! HTTP server: status page, JSON status, and command endpoint.

use std::time::Duration;

use anyhow::Result;
use esp_idf_svc::http::server::{Configuration, EspHttpServer};
use esp_idf_svc::http::Method;
use esp_idf_svc::io::Write;

use crate::hex::Image;
use crate::icsp::Options;
use crate::link::{flags, Command};
use crate::{PicJob, SharedRef};

/// Largest hex upload accepted (a full PIC16F1938 image is about 90 kB).
const MAX_HEX: usize = 160 * 1024;

/// The PIC is "online" if a status frame arrived within this time.
const ONLINE_TIMEOUT: Duration = Duration::from_secs(3);

pub fn start(shared: SharedRef) -> Result<EspHttpServer<'static>> {
    let mut server = EspHttpServer::new(&Configuration {
        stack_size: 8192,
        ..Default::default()
    })?;

    server.fn_handler("/", Method::Get, |req| -> Result<()> {
        req.into_response(200, None, &[("Content-Type", "text/html; charset=utf-8")])?
            .write_all(INDEX_HTML.as_bytes())?;
        Ok(())
    })?;

    {
        let shared = shared.clone();
        server.fn_handler("/api/status", Method::Get, move |req| -> Result<()> {
            let json = status_json(&shared);
            req.into_response(200, None, &[("Content-Type", "application/json")])?
                .write_all(json.as_bytes())?;
            Ok(())
        })?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/cmd", Method::Post, move |req| -> Result<()> {
            let uri = req.uri().to_string();
            match parse_cmd(&uri) {
                Some(cmd) => {
                    shared.lock().unwrap().outbox.push(cmd);
                    log::info!("queued {cmd:?}");
                    req.into_response(200, None, &[("Content-Type", "application/json")])?
                        .write_all(b"{\"ok\":true}")?;
                }
                None => {
                    req.into_response(400, None, &[("Content-Type", "application/json")])?
                        .write_all(b"{\"ok\":false,\"error\":\"unknown command\"}")?;
                }
            }
            Ok(())
        })?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/pic/status", Method::Get, move |req| -> Result<()> {
            let json = {
                let s = shared.lock().unwrap();
                format!(
                    "{{\"state\":\"{}\",\"msg\":\"{}\",\"progress\":{}}}",
                    s.pic.state,
                    json_escape(&s.pic.msg),
                    s.pic.progress
                )
            };
            req.into_response(200, None, &[("Content-Type", "application/json")])?
                .write_all(json.as_bytes())?;
            Ok(())
        })?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/pic/identify", Method::Post, move |req| -> Result<()> {
            let (code, body) = queue_job(&shared, PicJob::Identify);
            req.into_response(code, None, &[("Content-Type", "application/json")])?
                .write_all(body.as_bytes())?;
            Ok(())
        })?;
    }

    {
        let shared = shared.clone();
        server.fn_handler("/api/pic/program", Method::Post, move |mut req| -> Result<()> {
            let write_eeprom = query_param(req.uri(), "eeprom").is_some_and(|v| v == "1");
            let len: usize = req.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
            let (code, body) = if len == 0 || len > MAX_HEX {
                (413, error_json(&format!("send the .hex file as the request body (max {MAX_HEX} bytes)")))
            } else {
                let mut data = vec![0u8; len];
                let mut got = 0;
                while got < len {
                    let n = req.read(&mut data[got..])?;
                    if n == 0 {
                        break;
                    }
                    got += n;
                }
                match std::str::from_utf8(&data[..got]).map_err(|_| "file is not text".to_string()).and_then(Image::parse) {
                    Err(e) => (400, error_json(&format!("bad hex file: {e}"))),
                    Ok(img) => {
                        drop(data);
                        queue_job(&shared, PicJob::Program(Box::new(img), Options { write_eeprom }))
                    }
                }
            };
            req.into_response(code, None, &[("Content-Type", "application/json")])?
                .write_all(body.as_bytes())?;
            Ok(())
        })?;
    }

    Ok(server)
}

fn queue_job(shared: &SharedRef, job: PicJob) -> (u16, String) {
    let mut s = shared.lock().unwrap();
    if s.pic.job.is_some() || s.pic.state == "busy" {
        return (409, error_json("the programmer is busy"));
    }
    s.pic.job = Some(job);
    s.pic.state = "queued";
    s.pic.msg = "waiting for the bus".into();
    s.pic.progress = 0;
    (202, "{\"ok\":true}".into())
}

fn error_json(msg: &str) -> String {
    format!("{{\"ok\":false,\"error\":\"{}\"}}", json_escape(msg))
}

fn json_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '"' => vec!['\\', '"'],
            '\\' => vec!['\\', '\\'],
            c if (c as u32) < 0x20 => vec![' '],
            c => vec![c],
        })
        .collect()
}

fn query_param<'a>(uri: &'a str, key: &str) -> Option<&'a str> {
    let q = uri.split_once('?')?.1;
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == key).then_some(v)
    })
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
    let online = s.last_rx.map(|t| t.elapsed() < ONLINE_TIMEOUT).unwrap_or(false);
    let pending = s.outbox.pending().map(|c| format!("\"{c:?}\"")).unwrap_or_else(|| "null".into());
    match s.status {
        None => format!("{{\"online\":false,\"pending\":{pending}}}"),
        Some(st) => format!(
            concat!(
                "{{\"online\":{},\"pending\":{},\"power_w\":{:.1},\"swr\":{:.2},",
                "\"l_uh\":{:.2},\"c_pf\":{},\"ind\":{},\"cap\":{},\"sw\":{},",
                "\"auto\":{},\"bypass\":{},\"tuning\":{},\"overload\":{},",
                "\"test\":{},\"display\":{}}}"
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
 button.off{background:#444} button.warn{background:#a52}
 #st{font-size:.85rem;color:#aaa} .bad{color:#f66!important}
 details{margin-top:1rem} .mono{font-family:monospace;font-size:.85rem} input[type=range]{width:100%}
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
<details><summary>Manual L / C</summary>
 <p>L relays <output id="iv">0</output><input type="range" id="ind" min="0" max="127"></p>
 <p>C relays <output id="cv">0</output><input type="range" id="cap" min="0" max="127"></p>
 <p><label><input type="checkbox" id="sw"> C on output side</label></p>
 <button onclick="cmd('set','&ind='+ind.value+'&cap='+cap.value+'&sw='+(sw.checked?1:0))">Set</button>
</details>
<details><summary>PIC firmware</summary>
 <p><input type="file" id="hexf" accept=".hex"></p>
 <p><label><input type="checkbox" id="eep"> Also write EEPROM (replaces saved settings)</label></p>
 <div class="row">
  <button class="off" onclick="pic('identify')">Read chip ID</button>
  <button class="warn" onclick="program()">Program PIC</button>
 </div>
 <p id="pst" class="mono">–</p>
</details>
<script>
let S={};
const $=id=>document.getElementById(id);
ind.oninput=()=>iv.value=ind.value; cap.oninput=()=>cv.value=cap.value;
async function cmd(c,extra=''){await fetch('/api/cmd?c='+c+extra,{method:'POST'});poll();}
async function poll(){
 try{
  S=await (await fetch('/api/status')).json();
  const st=$('st');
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
 pic('program?eeprom='+(eep.checked?1:0),await f.text());
}
let pt=null;
async function picpoll(){
 const j=await (await fetch('/api/pic/status')).json();
 $('pst').className=j.state=='error'?'bad':'';
 $('pst').textContent=j.state+(j.msg?': '+j.msg:'')+(j.state=='busy'?' ('+j.progress+'%)':'');
 clearTimeout(pt); if(j.state=='busy'||j.state=='queued')pt=setTimeout(picpoll,500);
}
poll();setInterval(poll,1000);picpoll();
</script></body></html>
"##;
