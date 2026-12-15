//! ATU-100 remote control on the ESP32-WROOM-32E interface board
//! (kicad/ESP32_Interface).
//!
//! - I2C slave at 0x42 on the tuner's display bus (GPIO21 SDA, GPIO22 SCL,
//!   behind BSS138 level shifters): receives status from the PIC16F1938
//!   and hands it commands.
//! - The same two lines are the PIC's ICSPDAT/ICSPCLK: the ESP32 can
//!   reprogram the PIC (GPIO25 VPP_EN, GPIO26 MCLR_RST, GPIO27 OLED_ISO).
//! - Wi-Fi + web page at http://<ip>/ with JSON at /api/status, commands at
//!   POST /api/cmd?c=..., and PIC programming at /api/pic/*.

mod hex;
mod icsp;
mod link;
mod web;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::handle::RawHandle;
use esp_idf_svc::hal::gpio::{AnyIOPin, AnyOutputPin, IOPin, Output, OutputPin, PinDriver};
use esp_idf_svc::hal::i2c::{I2cSlaveConfig, I2cSlaveDriver, I2C0};
use esp_idf_svc::hal::prelude::*;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::wifi::{
    AccessPointConfiguration, AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi,
};
use log::{info, warn};

use icsp::{Control, Icsp};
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
    pub pic: PicState,
}

pub enum PicJob {
    Identify,
    Program(Box<hex::Image>, icsp::Options),
}

/// PIC programmer state, as shown at /api/pic/status.
pub struct PicState {
    pub job: Option<PicJob>,
    /// idle | queued | busy | ok | error
    pub state: &'static str,
    pub msg: String,
    pub progress: u8,
}

/// Everything on the PROG header, owned by the link task.
struct Bus {
    i2c: I2C0,
    sda: AnyIOPin,
    scl: AnyIOPin,
    ctl: Control,
    led: PinDriver<'static, AnyOutputPin, Output>,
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
        pic: PicState { job: None, state: "idle", msg: String::new(), progress: 0 },
    }));

    // ---- PROG header: control outputs first, in their safe state
    let mut ctl = Control {
        vpp_en: PinDriver::output(p.pins.gpio25.downgrade_output())?,
        mclr_rst: PinDriver::output(p.pins.gpio26.downgrade_output())?,
        oled_iso: PinDriver::output(p.pins.gpio27.downgrade_output())?,
    };
    ctl.idle();
    let mut led = PinDriver::output(p.pins.gpio2.downgrade_output())?;
    led.set_low()?;
    let bus = Bus { i2c: p.i2c0, sda: p.pins.gpio21.downgrade(), scl: p.pins.gpio22.downgrade(), ctl, led };
    {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("pic-link".into())
            .stack_size(8 * 1024)
            .spawn(move || link_task(bus, shared))?;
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

fn link_task(mut bus: Bus, shared: SharedRef) {
    loop {
        if let Err(e) = run_i2c(&mut bus, &shared) {
            warn!("I2C slave error: {e}");
            std::thread::sleep(Duration::from_secs(1));
        }
        let job = shared.lock().unwrap().pic.job.take();
        if let Some(job) = job {
            run_job(&mut bus, &shared, job);
        }
    }
}

/// Serve the PIC as an I2C slave until a programmer job is queued.
fn run_i2c(bus: &mut Bus, shared: &SharedRef) -> Result<()> {
    let i2c_cfg = I2cSlaveConfig::new()
        .rx_buffer_length(256)
        .tx_buffer_length(64)
        .sda_enable_pullup(false) // pull-ups are on the board
        .scl_enable_pullup(false);
    let mut slave = I2cSlaveDriver::new(&mut bus.i2c, &mut bus.sda, &mut bus.scl, link::I2C_ADDR, &i2c_cfg)?;
    let mut buf: Vec<u8> = Vec::with_capacity(128);
    let mut chunk = [0u8; 32];

    // Offer an initial NOP frame so the PIC syncs its sequence number.
    let first = shared.lock().unwrap().outbox.frame();
    let _ = slave.write(&first, 10);

    loop {
        if shared.lock().unwrap().pic.job.is_some() {
            return Ok(()); // dropping the driver frees the pins for ICSP
        }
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

fn set_pic(shared: &SharedRef, state: &'static str, msg: String, progress: u8) {
    let mut s = shared.lock().unwrap();
    s.pic.state = state;
    s.pic.msg = msg;
    s.pic.progress = progress;
}

fn run_job(bus: &mut Bus, shared: &SharedRef, job: PicJob) {
    set_pic(shared, "busy", "entering program mode".into(), 0);
    let _ = bus.led.set_high();
    let result = (|| -> Result<String> {
        let mut p = Icsp::enter(&mut bus.sda, &mut bus.scl, &mut bus.ctl)?;
        match job {
            PicJob::Identify => {
                let (id, cfg) = p.read_config_space();
                let what = if id & 0x3FE0 == icsp::DEVID_PIC16F1938 {
                    format!("PIC16F1938 rev {}", id & 0x1F)
                } else {
                    format!("unexpected device ID 0x{id:04X}")
                };
                Ok(format!("{what}, CONFIG1 0x{:04X}, CONFIG2 0x{:04X}", cfg[0], cfg[1]))
            }
            PicJob::Program(img, opt) => {
                let sh = shared.clone();
                let mut cb = move |m: &str, pc: u8| set_pic(&sh, "busy", m.into(), pc);
                p.program(&img, &opt, &mut cb)?;
                Ok(format!(
                    "programmed and verified{}",
                    if opt.write_eeprom { " (EEPROM written)" } else { " (EEPROM kept)" }
                ))
            }
        }
        // `p` drops here: Vpp off, PIC reset and released
    })();
    let _ = bus.led.set_low();
    {
        let mut s = shared.lock().unwrap();
        s.status = None; // the PIC was reset; wait for fresh status
        s.last_rx = None;
    }
    match result {
        Ok(msg) => {
            info!("PIC: {msg}");
            set_pic(shared, "ok", msg, 100);
        }
        Err(e) => {
            warn!("PIC programmer: {e}");
            set_pic(shared, "error", e.to_string(), 0);
        }
    }
}
