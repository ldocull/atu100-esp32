//! ATU-100 remote control on an ESP32-DevKitC-32E.
//!
//! - I2C slave at 0x42 on the tuner's display bus (GPIO21 SDA, GPIO22 SCL):
//!   receives status from the PIC16F1938 and hands it commands.
//! - Wi-Fi + web page at http://<ip>/ with JSON at /api/status and
//!   commands at POST /api/cmd?c=tune|reset|bypass|auto|wake|set...
//!
//! WIRING: the PIC is a 5 V part and drives the bus open-drain, so the bus
//! voltage is set by the pull-ups. ESP32 pins are NOT 5 V tolerant: pull
//! SDA/SCL up to 3.3 V, or use a level shifter (e.g. BSS138 module).

mod link;
mod web;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::handle::RawHandle;
use esp_idf_svc::hal::i2c::{I2cSlaveConfig, I2cSlaveDriver};
use esp_idf_svc::hal::prelude::*;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::wifi::{
    AccessPointConfiguration, AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi,
};
use log::{info, warn};

use link::{Outbox, Status};

#[toml_cfg::toml_config]
pub struct Config {
    #[default("")]
    wifi_ssid: &'static str,
    #[default("")]
    wifi_psk: &'static str,
    #[default("atu100")]
    hostname: &'static str,
}

/// State shared between the I2C task and the web server.
pub struct Shared {
    pub status: Option<Status>,
    pub last_rx: Option<Instant>,
    pub outbox: Outbox,
}

pub type SharedRef = Arc<Mutex<Shared>>;

fn main() -> Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let p = Peripherals::take()?;
    let sysloop = EspSystemEventLoop::take()?;
    let nvs = EspDefaultNvsPartition::take()?;

    let shared: SharedRef = Arc::new(Mutex::new(Shared {
        status: None,
        last_rx: None,
        outbox: Outbox::new(),
    }));

    // ---- I2C slave task
    let i2c_cfg = I2cSlaveConfig::new()
        .rx_buffer_length(256)
        .tx_buffer_length(64)
        .sda_enable_pullup(false)   // bus pull-ups are on the display module
        .scl_enable_pullup(false);
    let slave = I2cSlaveDriver::new(p.i2c0, p.pins.gpio21, p.pins.gpio22, link::I2C_ADDR, &i2c_cfg)?;
    {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("i2c-link".into())
            .stack_size(6 * 1024)
            .spawn(move || i2c_task(slave, shared))?;
    }

    // ---- Wi-Fi
    let mut wifi = BlockingWifi::wrap(EspWifi::new(p.modem, sysloop.clone(), Some(nvs))?, sysloop)?;
    let cfg = CONFIG;
    if cfg.wifi_ssid.is_empty() {
        wifi.set_configuration(&Configuration::AccessPoint(AccessPointConfiguration {
            ssid: "ATU-100".try_into().unwrap(),
            auth_method: AuthMethod::None,
            channel: 6,
            ..Default::default()
        }))?;
        wifi.start()?;
        wifi.wait_netif_up()?;
        info!("Access point 'ATU-100' up: http://192.168.71.1/");
    } else {
        wifi.set_configuration(&Configuration::Client(ClientConfiguration {
            ssid: cfg.wifi_ssid.try_into().map_err(|_| anyhow::anyhow!("SSID too long"))?,
            password: cfg.wifi_psk.try_into().map_err(|_| anyhow::anyhow!("password too long"))?,
            auth_method: if cfg.wifi_psk.is_empty() { AuthMethod::None } else { AuthMethod::WPA2Personal },
            ..Default::default()
        }))?;
        let host = std::ffi::CString::new(cfg.hostname)?;
        esp_idf_svc::sys::esp!(unsafe {
            esp_idf_svc::sys::esp_netif_set_hostname(wifi.wifi().sta_netif().handle(), host.as_ptr())
        })?;
        wifi.start()?;
        loop {
            match wifi.connect() {
                Ok(()) => break,
                Err(e) => {
                    warn!("Wi-Fi connect failed ({e}), retrying");
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        }
        wifi.wait_netif_up()?;
        let ip = wifi.wifi().sta_netif().get_ip_info()?.ip;
        info!("Wi-Fi connected: http://{ip}/");
    }

    // ---- Web server (must stay alive)
    let _server = web::start(shared.clone())?;

    // Keep main alive; reconnect Wi-Fi if it drops.
    loop {
        std::thread::sleep(Duration::from_secs(10));
        if !cfg.wifi_ssid.is_empty() && !wifi.is_connected().unwrap_or(false) {
            warn!("Wi-Fi lost, reconnecting");
            let _ = wifi.connect();
        }
    }
}

fn i2c_task(mut slave: I2cSlaveDriver<'static>, shared: SharedRef) {
    let mut buf: Vec<u8> = Vec::with_capacity(128);
    let mut chunk = [0u8; 32];

    // Offer an initial NOP frame so the PIC syncs its sequence number.
    let first = shared.lock().unwrap().outbox.frame();
    let _ = slave.write(&first, 10);

    loop {
        match slave.read(&mut chunk, 10) {
            Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
            _ => continue,
        }
        let Some(st) = link::take_latest_status(&mut buf) else { continue };

        let frame = {
            let mut s = shared.lock().unwrap();
            s.outbox.on_status(&st);
            s.status = Some(st);
            s.last_rx = Some(Instant::now());
            s.outbox.frame()
        };

        // Replace whatever is waiting in the TX FIFO with the current
        // command frame; the PIC reads it on its next pass.
        unsafe {
            esp_idf_svc::sys::i2c_reset_tx_fifo(0);
        }
        if let Err(e) = slave.write(&frame, 10) {
            warn!("I2C slave write failed: {e}");
        }
    }
}
