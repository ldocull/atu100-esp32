//! Follow the radio: reads its frequency from a running Hamlib rigctld (the
//! one GPA100 Server starts, or any other) and passes it to the module, which
//! then sets the saved L/C for it. Off by default.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::live::LiveRef;

/// rigctld serves one request at a time, so don't ask too often.
const POLL: Duration = Duration::from_millis(500);
/// A busy rigctld can take several seconds to answer.
const REPLY: Duration = Duration::from_secs(10);
/// Repeat an unchanged frequency this often: it tells the module that the
/// frequency is still right, so new matches may be saved.
const REPEAT: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Follow {
    generation: Arc<AtomicU64>,
}

impl Follow {
    /// Stop following and, if `enabled`, start again with this rigctld address.
    pub fn apply(&self, live: &LiveRef, enabled: bool, addr: &str) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        live.lock().unwrap().radio = enabled.then(|| Err("connecting to rigctld…".into()));
        if !enabled {
            return;
        }
        let (generation, live, addr) = (self.generation.clone(), live.clone(), addr.to_string());
        std::thread::spawn(move || {
            let current = || generation.load(Ordering::SeqCst) == gen;
            while current() {
                let e = run(&addr, &live, &current);
                if !current() {
                    return;
                }
                show(&live, &current, Err(e));
                std::thread::sleep(RETRY);
            }
        });
    }
}

fn show(live: &LiveRef, current: &dyn Fn() -> bool, r: Result<u64, String>) {
    let mut l = live.lock().unwrap();
    if !current() {
        return;
    }
    if let (Err(e), false) = (&r, l.radio == Some(r.clone())) {
        l.log(format!("radio: {e}"));
    }
    l.radio = Some(r);
}

/// Poll until something fails; returns what.
fn run(addr: &str, live: &LiveRef, current: &dyn Fn() -> bool) -> String {
    let conn = || -> std::io::Result<TcpStream> {
        let mut last = std::io::Error::other("address not found");
        for a in addr.to_socket_addrs()? {
            match TcpStream::connect_timeout(&a, Duration::from_secs(2)) {
                Ok(s) => {
                    s.set_read_timeout(Some(REPLY))?;
                    s.set_nodelay(true)?;
                    return Ok(s);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    };
    let mut out = match conn() {
        Ok(s) => s,
        Err(e) => return format!("no rigctld at {addr}: {e}"),
    };
    let mut reader = match out.try_clone() {
        Ok(s) => BufReader::new(s),
        Err(e) => return e.to_string(),
    };
    let mut sent: Option<(u64, String, Instant)> = None;
    let mut refused = String::new();
    while current() {
        let mut line = String::new();
        match out.write_all(b"f\n").and_then(|_| reader.read_line(&mut line)) {
            Ok(0) => return "rigctld closed the connection".into(),
            Ok(_) => {}
            Err(e) => return format!("rigctld does not answer: {e}"),
        }
        match parse_freq(&line) {
            Ok(hz) => {
                show(live, current, Ok(hz));
                let (client, host) = {
                    let l = live.lock().unwrap();
                    let to = if l.via_ble { format!("ble:{}", l.ble_name) } else { l.host.clone() };
                    (l.link().filter(|_| l.connected), to)
                };
                let due = sent.as_ref().is_none_or(|(h, to, at)| *h != hz || *to != host || at.elapsed() >= REPEAT);
                if let Some(c) = client.filter(|_| due && current()) {
                    let e = c.report(&format!("hz={hz}")).err().unwrap_or_default();
                    if !e.is_empty() && e != refused {
                        live.lock().unwrap().log(format!("frequency not taken by the module: {e}"));
                    }
                    refused = e;
                    sent = Some((hz, host, Instant::now()));
                }
            }
            Err(e) => show(live, current, Err(e)),
        }
        std::thread::sleep(POLL);
    }
    String::new()
}

/// One reply to rigctld's `f`: Hz, or `RPRT -<code>`.
fn parse_freq(line: &str) -> Result<u64, String> {
    let line = line.trim();
    match line.parse::<f64>() {
        Ok(hz) if (1e5..=5e8).contains(&hz) => Ok(hz.round() as u64),
        _ => Err(format!("rigctld cannot read the radio ({line})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    use std::sync::{mpsc, Mutex};

    #[test]
    fn replies() {
        assert_eq!(parse_freq("14074000\n"), Ok(14_074_000));
        assert_eq!(parse_freq("7105000.000000\n"), Ok(7_105_000));
        assert!(parse_freq("RPRT -5\n").is_err());
        assert!(parse_freq("0\n").is_err());
    }

    /// A pretend rigctld and a pretend module: a new frequency gets through,
    /// an unchanged one is not sent at every poll, and stopping stops.
    #[test]
    fn radio_to_module() {
        let rig = TcpListener::bind("127.0.0.1:0").unwrap();
        let rig_addr = rig.local_addr().unwrap().to_string();
        let hz = Arc::new(Mutex::new(7_105_000u64));
        let h = hz.clone();
        std::thread::spawn(move || {
            let mut s = rig.accept().unwrap().0;
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut l = String::new();
            while r.read_line(&mut l).is_ok_and(|n| n > 0) {
                assert_eq!(l, "f\n");
                l.clear();
                writeln!(s, "{}", h.lock().unwrap()).unwrap();
            }
        });
        let module = TcpListener::bind("127.0.0.1:0").unwrap();
        let live = crate::live::Live::new();
        {
            let mut l = live.lock().unwrap();
            l.host = module.local_addr().unwrap().to_string();
            l.connected = true;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for s in module.incoming() {
                let mut s = s.unwrap();
                let mut b = [0u8; 1024];
                let n = s.read(&mut b).unwrap();
                tx.send(String::from_utf8_lossy(&b[..n]).lines().next().unwrap().to_string()).unwrap();
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").unwrap();
            }
        });
        let f = Follow::default();
        f.apply(&live, true, &rig_addr);
        let next = || rx.recv_timeout(Duration::from_millis(1800));
        assert_eq!(next().unwrap(), "POST /api/freq?hz=7105000 HTTP/1.1");
        assert_eq!(live.lock().unwrap().radio, Some(Ok(7_105_000)));
        assert!(next().is_err(), "repeated too soon");
        *hz.lock().unwrap() = 14_100_000;
        assert_eq!(next().unwrap(), "POST /api/freq?hz=14100000 HTTP/1.1");
        f.apply(&live, false, "");
        assert_eq!(live.lock().unwrap().radio, None);
        assert!(rx.recv_timeout(Duration::from_secs(4)).is_err(), "still sending");
        assert_eq!(live.lock().unwrap().radio, None);
    }
}
