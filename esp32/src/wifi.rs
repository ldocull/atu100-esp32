//! Wi-Fi: saved credentials, the setup access point, and the text the
//! tuner's display shows about it.
//!
//! Credentials saved from the setup page (NVS namespace "wifi") win over
//! the ones built in from cfg.toml. With none, or when the network cannot
//! be joined, the ESP32 opens the access point "ATU-100" (no password) at
//! http://192.168.71.1/ so a phone can enter the network details. While
//! that access point is up it keeps trying the saved network, and restarts
//! in normal mode once it gets through.

use std::net::Ipv4Addr;
use std::time::Duration;

use anyhow::{anyhow, Result};
use esp_idf_svc::handle::RawHandle;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use esp_idf_svc::wifi::{
    AccessPointConfiguration, AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi,
};
use log::{info, warn};

use crate::CONFIG;

pub const SETUP_SSID: &str = "ATU-100";
pub const SETUP_IP: &str = "192.168.71.1";
const NVS_NS: &str = "wifi";

#[derive(Clone, Debug, Default)]
pub struct WifiInfo {
    /// "connecting", "client" or "setup"
    pub mode: &'static str,
    /// network joined (client) or being tried (setup)
    pub ssid: String,
    pub ip: Option<Ipv4Addr>,
    /// credentials came from the setup page rather than cfg.toml
    pub saved: bool,
}

pub struct Creds {
    pub ssid: String,
    pub psk: String,
    pub saved: bool,
}

fn nvs(part: &EspDefaultNvsPartition) -> Result<EspNvs<NvsDefault>> {
    Ok(EspNvs::new(part.clone(), NVS_NS, true)?)
}

pub fn load_creds(part: &EspDefaultNvsPartition) -> Option<Creds> {
    if let Ok(n) = nvs(part) {
        let mut b1 = [0u8; 64];
        let mut b2 = [0u8; 80];
        if let (Ok(Some(ssid)), Ok(psk)) = (n.get_str("ssid", &mut b1), n.get_str("psk", &mut b2)) {
            if !ssid.is_empty() {
                return Some(Creds { ssid: ssid.into(), psk: psk.unwrap_or("").into(), saved: true });
            }
        }
    }
    (!CONFIG.wifi_ssid.is_empty())
        .then(|| Creds { ssid: CONFIG.wifi_ssid.into(), psk: CONFIG.wifi_psk.into(), saved: false })
}

pub fn save_creds(part: &EspDefaultNvsPartition, ssid: &str, psk: &str) -> Result<()> {
    if ssid.is_empty() || ssid.len() > 32 {
        anyhow::bail!("the network name must be 1-32 characters");
    }
    if !psk.is_empty() && !(8..=63).contains(&psk.len()) {
        anyhow::bail!("the password must be 8-63 characters (or empty for an open network)");
    }
    let mut n = nvs(part)?;
    n.set_str("ssid", ssid)?;
    n.set_str("psk", psk)?;
    Ok(())
}

pub fn forget_creds(part: &EspDefaultNvsPartition) -> Result<()> {
    let mut n = nvs(part)?;
    n.remove("ssid")?;
    n.remove("psk")?;
    Ok(())
}

fn client_cfg(c: &Creds) -> Result<ClientConfiguration> {
    Ok(ClientConfiguration {
        ssid: c.ssid.as_str().try_into().map_err(|_| anyhow!("SSID too long"))?,
        password: c.psk.as_str().try_into().map_err(|_| anyhow!("password too long"))?,
        auth_method: if c.psk.is_empty() { AuthMethod::None } else { AuthMethod::WPA2Personal },
        ..Default::default()
    })
}

fn ap_cfg() -> AccessPointConfiguration {
    AccessPointConfiguration {
        ssid: SETUP_SSID.try_into().unwrap(),
        auth_method: AuthMethod::None,
        channel: 6,
        ..Default::default()
    }
}

const JOIN_TRIES: u32 = 8;
const JOIN_WAIT: Duration = Duration::from_secs(5);

/// Starts one association and waits up to `limit` for it to complete.
fn try_join(wifi: &mut BlockingWifi<EspWifi<'static>>, limit: Duration) -> Result<bool> {
    wifi.wifi_mut().connect()?;
    let t = std::time::Instant::now();
    while t.elapsed() < limit {
        if wifi.is_connected()? {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(false)
}

/// Bring Wi-Fi up. Returns the mode it ended in.
pub fn start(wifi: &mut BlockingWifi<EspWifi<'static>>, creds: Option<&Creds>) -> Result<WifiInfo> {
    let Some(c) = creds else {
        return start_setup(wifi, None);
    };
    wifi.set_configuration(&Configuration::Client(client_cfg(c)?))?;
    let host = std::ffi::CString::new(CONFIG.hostname)?;
    esp_idf_svc::sys::esp!(unsafe {
        esp_idf_svc::sys::esp_netif_set_hostname(wifi.wifi().sta_netif().handle(), host.as_ptr())
    })?;
    wifi.start()?;
    // Short tries with quick retries rather than one long blocking connect:
    // after a reset the router may still hold the old (PMF-protected)
    // association and refuse the first try "temporarily" with a comeback
    // time of about 0.4 s. ESP-IDF gives up on that at once, and a blocking
    // connect would then sit out its whole 15 s timeout.
    for attempt in 1..=JOIN_TRIES {
        match try_join(wifi, JOIN_WAIT) {
            Ok(true) => {
                wifi.wait_netif_up()?;
                let ip = wifi.wifi().sta_netif().get_ip_info()?.ip;
                info!("Wi-Fi connected to '{}' (try {attempt}): http://{ip}/", c.ssid);
                return Ok(WifiInfo { mode: "client", ssid: c.ssid.clone(), ip: Some(ip), saved: c.saved });
            }
            Ok(false) => warn!("Wi-Fi join to '{}' not done in {}s, try {attempt}/{JOIN_TRIES}", c.ssid, JOIN_WAIT.as_secs()),
            Err(e) => warn!("Wi-Fi join to '{}' failed ({e}), try {attempt}/{JOIN_TRIES}", c.ssid),
        }
        let _ = wifi.wifi_mut().disconnect();
        std::thread::sleep(Duration::from_secs(1));
    }
    wifi.stop()?;
    start_setup(wifi, Some(c))
}

/// Access point for setup; with `c`, also keep trying that network.
fn start_setup(wifi: &mut BlockingWifi<EspWifi<'static>>, c: Option<&Creds>) -> Result<WifiInfo> {
    let conf = match c {
        Some(c) => Configuration::Mixed(client_cfg(c)?, ap_cfg()),
        None => Configuration::AccessPoint(ap_cfg()),
    };
    wifi.set_configuration(&conf)?;
    wifi.start()?;
    wifi.wifi().ap_netif().get_ip_info()?; // AP interface is up once this answers
    info!("Setup access point '{SETUP_SSID}' up: http://{SETUP_IP}/");
    Ok(WifiInfo {
        mode: "setup",
        ssid: c.map(|c| c.ssid.clone()).unwrap_or_default(),
        ip: SETUP_IP.parse().ok(),
        saved: c.is_some_and(|c| c.saved),
    })
}

/// Text for the tuner's display. `disp_type` 4/5 (128x64) shows 4 lines
/// of 10 characters; the others 2 lines of 16.
pub fn display_lines(info: &WifiInfo, disp_type: u8) -> Vec<String> {
    let ip = info.ip.map(|ip| ip.to_string()).unwrap_or_default();
    let big = matches!(disp_type, 4 | 5);
    match (info.mode, big) {
        ("setup", false) => vec![format!("WiFi {SETUP_SSID}"), SETUP_IP.into()],
        ("setup", true) => vec!["WiFi setup".into(), SETUP_SSID.into(), "192.168.".into(), "71.1".into()],
        (_, false) => vec![format!("WiFi {}", info.ssid), ip],
        (_, true) => {
            let (a, b) = split_ip(&ip);
            vec!["WiFi IP".into(), a, b]
        }
    }
}

/// "192.168.100.200" -> ("192.168.", "100.200") so each part fits 10 characters.
fn split_ip(ip: &str) -> (String, String) {
    if ip.len() <= 10 {
        return (ip.into(), String::new());
    }
    let cut = ip.match_indices('.').nth(1).map(|(i, _)| i + 1).unwrap_or(ip.len());
    (ip[..cut].into(), ip[cut..].into())
}
