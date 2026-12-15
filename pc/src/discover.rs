//! Finding the module on the network.
//!
//! The ESP32 doesn't announce itself (no mDNS), so this tries, in order:
//! the last address that worked, the name "atu100" (many home routers
//! register DHCP host names in their DNS), the setup access point address,
//! then every address on this PC's own /24 networks.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::api::Client;

pub const SETUP_AP_IP: &str = "192.168.71.1";

/// True if `host` answers like the ATU-100 module.
pub fn is_module(host: &str, timeout: Duration) -> bool {
    Client::new(host, timeout)
        .wifi()
        .is_ok_and(|w| w.setup_ssid == "ATU-100")
}

/// This PC's IPv4 addresses on its default route and on the setup AP's network.
fn local_ipv4() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    // "Connecting" a UDP socket sends nothing; it only picks the route.
    for probe in ["192.0.2.1:9", "192.168.71.1:9"] {
        if let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
            if s.connect(probe).is_ok() {
                if let Ok(std::net::SocketAddr::V4(a)) = s.local_addr() {
                    let ip = *a.ip();
                    if !ip.is_unspecified() && !ip.is_loopback() && !out.contains(&ip) {
                        out.push(ip);
                    }
                }
            }
        }
    }
    out
}

/// Search for the module; `progress` gets short messages for the UI.
pub fn find(last: &str, progress: impl Fn(String) + Send + Sync + 'static) -> Option<String> {
    let quick = Duration::from_millis(800);
    let mut first: Vec<String> = Vec::new();
    if !last.trim().is_empty() {
        first.push(last.trim().to_string());
    }
    first.extend(["atu100".to_string(), SETUP_AP_IP.to_string()]);
    for h in &first {
        progress(format!("trying {h}…"));
        if is_module(h, quick) {
            return Some(h.clone());
        }
    }

    let mut hosts: Vec<String> = Vec::new();
    for ip in local_ipv4() {
        let [a, b, c, me] = ip.octets();
        hosts.extend((1..=254u8).filter(|&d| d != me).map(|d| IpAddr::from([a, b, c, d]).to_string()));
    }
    if hosts.is_empty() {
        progress("no network found on this PC".into());
        return None;
    }
    progress(format!("scanning {} addresses…", hosts.len()));

    let hosts = Arc::new(Mutex::new(hosts));
    let found: Arc<Mutex<Option<String>>> = Arc::default();
    let stop = Arc::new(AtomicBool::new(false));
    let workers: Vec<_> = (0..48)
        .map(|_| {
            let (hosts, found, stop) = (hosts.clone(), found.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let Some(h) = hosts.lock().unwrap().pop() else { break };
                    if is_module(&h, Duration::from_millis(500)) {
                        *found.lock().unwrap() = Some(h);
                        stop.store(true, Ordering::Relaxed);
                    }
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    let r = found.lock().unwrap().clone();
    r
}
