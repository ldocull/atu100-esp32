//! ATU-100 remote control on an ESP32-DevKitC-32E plugged into the interface board
//! (kicad/ESP32_Interface).
//!
//! - I2C slave at 0x42 on the tuner's display bus (GPIO21 SDA, GPIO22 SCL,
//!   behind BSS138 level shifters): receives status from the PIC16F1938
//!   and hands it commands, including text for the tuner's display.
//! - The same two lines are the PIC's ICSPDAT/ICSPCLK: the ESP32 can
//!   reprogram the PIC (GPIO25 VPP_EN, GPIO26 MCLR_RST, GPIO27 OLED_ISO).
//! - PIC firmware uploaded to /api/pic/firmware is kept in flash and
//!   programmed into the PIC automatically whenever the PIC's firmware
//!   fingerprint differs (and no RF is present).
//! - The ESP32's own firmware is updated over Wi-Fi too (ota.rs).
//! - Good tunes are remembered by band and frequency, and set again before
//!   transmitting (memory.rs).
//! - Wi-Fi with a setup access point; the IP address is shown on the
//!   tuner's display. Web page at http://<ip>/.
//! - Optional (`--features bluetooth`): a Bluetooth LE link that looks like
//!   a Xiegu GPA100 to gpa100_server, carrying the radio's frequency (CI-V)
//!   and the tuner's text commands. See ble.rs.

#[cfg(feature = "bluetooth")]
mod ble;
#[cfg(feature = "bluetooth")]
mod civ;
mod hex;
mod icsp;
#[cfg(feature = "bluetooth")]
mod lines;
mod link;
mod memory;
mod memory_io;
mod oled;
mod oled_core;
mod ota;
mod store;
mod tune_memory;
mod web;
mod wifi;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::gpio::{AnyIOPin, AnyOutputPin, IOPin, Output, OutputPin, PinDriver};
use esp_idf_svc::hal::i2c::{I2cSlaveConfig, I2cSlaveDriver, I2C0};
use esp_idf_svc::hal::prelude::*;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::wifi::{BlockingWifi, EspWifi};
use log::{info, warn};

use icsp::{Control, Icsp};
use link::{Outbox, Status};
use wifi::WifiInfo;

/// Build-time settings from cfg.toml, passed in by build.rs.
pub struct Config {
    wifi_ssid: &'static str,
    wifi_psk: &'static str,
    hostname: &'static str,
}

pub const CONFIG: Config = Config {
    wifi_ssid: env!("ATU_CFG_WIFI_SSID"),
    wifi_psk: env!("ATU_CFG_WIFI_PSK"),
    hostname: env!("ATU_CFG_HOSTNAME"),
};

/// The PIC is "online" if a status frame arrived within this time.
pub const ONLINE_TIMEOUT: Duration = Duration::from_secs(3);
/// From a status frame to loading the reply (see run_i2c).
const FRAME_SWAP_WAIT_US: u32 = 3_000;
/// No RF and no tune for this long before an automatic update.
const QUIET_BEFORE_FLASH: Duration = Duration::from_secs(5);
/// With no word from the PIC this long after boot, look at it over ICSP.
const SILENT_CHECK_AFTER: Duration = Duration::from_secs(12);
/// How long the "updating" message gets on the display before the PIC is reset.
const ANNOUNCE_TIME: Duration = Duration::from_secs(3);

/// State shared between the link task, the web server and main.
pub struct Shared {
    pub status: Option<Status>,
    pub last_rx: Option<Instant>,
    pub outbox: Outbox,
    pub pic: PicState,
    pub fw: FwState,
    pub wifi: WifiInfo,
    /// set by the link task when the PIC starts talking; main shows the IP
    pub link_up: bool,
    /// since when there has been no RF and no tune
    pub quiet_since: Option<Instant>,
    /// display type the PIC reported (EEPROM cell 1)
    pub disp_type: u8,
    /// new ESP32 firmware is arriving or waiting for the restart: leave the PIC alone
    pub esp_update: bool,
    /// saved tunes, and the band or frequency the radio is on
    pub mem: memory::Memory,
}

pub enum PicJob {
    Identify,
    Program(Box<hex::Image>, icsp::Options),
    /// Compare the PIC with the stored image; program it if they differ.
    Auto,
}

/// PIC programmer state, as shown at /api/pic/status.
pub struct PicState {
    pub job: Option<PicJob>,
    /// idle | queued | busy | ok | error
    pub state: &'static str,
    pub msg: String,
    pub progress: u8,
}

/// Stored firmware and automatic update state.
#[derive(Default)]
pub struct FwState {
    /// fingerprint and size (words) of the image stored in flash
    pub stored: Option<(u64, usize)>,
    /// an automatic update ran (or was skipped) for this image since boot
    pub attempted: bool,
    /// the PIC was checked over ICSP because it does not talk
    pub silent_checked: bool,
    /// the "updating" message went to the display at this time
    pub announced: Option<Instant>,
    /// what the automatic updater is doing, for the web page
    pub note: String,
}

impl Shared {
    pub fn online(&self) -> bool {
        self.last_rx.is_some_and(|t| t.elapsed() < ONLINE_TIMEOUT)
    }

    /// RF present or a tune running, as far as the PIC tells us.
    pub fn rf(&self) -> bool {
        self.online() && self.status.is_some_and(|s| s.busy())
    }

    /// The PIC is being programmed, or is about to be.
    pub fn pic_busy(&self) -> bool {
        self.pic.job.is_some() || matches!(self.pic.state, "queued" | "busy")
    }

    /// Fingerprint of the firmware in the PIC, from its status frames.
    pub fn pic_fp(&self) -> Option<u64> {
        self.status.and_then(|s| s.user_id).map(hex::user_ids_to_fp)
    }

    /// Show the Wi-Fi state on the tuner's display.
    pub fn announce_wifi(&mut self, secs: u8) {
        if self.wifi.mode.is_empty() || self.wifi.mode == "connecting" {
            return;
        }
        let lines = wifi::display_lines(&self.wifi, self.disp_type);
        let refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
        self.outbox.push_text(&refs, secs);
    }
}

/// Everything on the PROG header, owned by the link task.
struct Bus {
    i2c: I2C0,
    sda: AnyIOPin,
    scl: AnyIOPin,
    ctl: Control,
    led: PinDriver<'static, AnyOutputPin, Output>,
}

// Name, version and build time in the image, where ota.rs reads them.
#[allow(unexpected_cfgs)]
mod app_desc {
    esp_idf_svc::sys::esp_app_desc!(true);
}

pub type SharedRef = Arc<Mutex<Shared>>;

fn main() -> Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();
    ota::start_guard();

    let p = Peripherals::take()?;
    let sysloop = EspSystemEventLoop::take()?;
    let nvs = EspDefaultNvsPartition::take()?;

    let mut fw = FwState::default();
    match store::load() {
        Ok(Some(img)) => {
            fw.stored = Some((img.fingerprint(), img.prog_end));
            info!("stored PIC firmware {:014X}", img.fingerprint());
        }
        Ok(None) => info!("no PIC firmware stored"),
        Err(e) => warn!("stored PIC firmware: {e}"),
    }

    let boot = Instant::now();
    let shared: SharedRef = Arc::new(Mutex::new(Shared {
        status: None,
        last_rx: None,
        outbox: Outbox::new(),
        pic: PicState { job: None, state: "idle", msg: String::new(), progress: 0 },
        fw,
        wifi: WifiInfo { mode: "connecting", ..Default::default() },
        link_up: false,
        quiet_since: None,
        disp_type: 2,
        esp_update: false,
        mem: memory_io::load(&nvs),
    }));
    ota::set_shared(shared.clone());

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
            .stack_size(12 * 1024)
            .spawn(move || link_task(bus, shared, boot))?;
    }

    // ---- Wi-Fi
    #[cfg(not(feature = "bluetooth"))]
    let wifi_modem = p.modem;
    #[cfg(feature = "bluetooth")]
    let (wifi_modem, bt_modem) = p.modem.split();
    // Bluetooth (optional build) starts first: away from any network, joining
    // Wi-Fi takes most of a minute before giving up, and Bluetooth is what
    // is used then.
    #[cfg(feature = "bluetooth")]
    let _radio = match ble::start(bt_modem, nvs.clone(), shared.clone(), boot) {
        Ok(r) => Some(r),
        Err(e) => {
            warn!("Bluetooth did not start: {e}");
            None
        }
    };
    let mut wifi = BlockingWifi::wrap(EspWifi::new(wifi_modem, sysloop.clone(), Some(nvs.clone()))?, sysloop)?;
    let creds = wifi::load_creds(&nvs);
    let info = wifi::start(&mut wifi, creds.as_ref())?;
    {
        let mut s = shared.lock().unwrap();
        s.wifi = info;
        s.announce_wifi(15);
    }

    // ---- Web server (must stay alive)
    let _server = web::start(shared.clone(), nvs.clone(), boot)?;

    // ---- Keep Wi-Fi up, and keep the display informed
    let mut last_try = Instant::now();
    let mut last_setup_msg = Instant::now();
    let mut healthy_since: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        memory_io::flush(&shared, &nvs);
        if ota::on_trial() {
            // Keep new firmware once it can be reached the way it is set up
            // to be. The setup access point standing in for a network that
            // could not be joined does not count.
            let reachable = {
                let s = shared.lock().unwrap();
                match s.wifi.mode {
                    "client" => wifi.is_connected().unwrap_or(false),
                    "setup" => s.wifi.ssid.is_empty(),
                    _ => false,
                }
            };
            if !reachable {
                healthy_since = None;
            } else if healthy_since.get_or_insert_with(Instant::now).elapsed() >= ota::HEALTHY_FOR {
                ota::confirm();
            }
        }
        let mode = shared.lock().unwrap().wifi.mode;
        match mode {
            "client" => {
                if !wifi.is_connected().unwrap_or(false) && last_try.elapsed() > Duration::from_secs(10) {
                    last_try = Instant::now();
                    warn!("Wi-Fi lost, reconnecting");
                    if wifi.connect().is_ok() && wifi.wait_netif_up().is_ok() {
                        let ip = wifi.wifi().sta_netif().get_ip_info().ok().map(|i| i.ip);
                        let mut s = shared.lock().unwrap();
                        if ip.is_some() && ip != s.wifi.ip {
                            s.wifi.ip = ip;
                            s.announce_wifi(15);
                        }
                    }
                }
            }
            "setup" => {
                // keep trying the configured network; restart cleanly once it answers
                let has_net = !shared.lock().unwrap().wifi.ssid.is_empty();
                if has_net && last_try.elapsed() > Duration::from_secs(30) {
                    last_try = Instant::now();
                    if wifi.connect().is_ok() {
                        info!("network reachable again: restarting in normal mode");
                        ota::confirm(); // a restart would end the trial, and Wi-Fi works
                        std::thread::sleep(Duration::from_millis(500));
                        esp_idf_svc::hal::reset::restart();
                    }
                }
                if last_setup_msg.elapsed() > Duration::from_secs(60) {
                    last_setup_msg = Instant::now();
                    shared.lock().unwrap().announce_wifi(20);
                }
            }
            _ => {}
        }
        let mut s = shared.lock().unwrap();
        if s.link_up {
            s.link_up = false;
            s.announce_wifi(15);
        }
    }
}

fn link_task(mut bus: Bus, shared: SharedRef, boot: Instant) {
    loop {
        if let Err(e) = run_i2c(&mut bus, &shared, boot) {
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
fn run_i2c(bus: &mut Bus, shared: &SharedRef, boot: Instant) -> Result<()> {
    let i2c_cfg = I2cSlaveConfig::new()
        .rx_buffer_length(256)
        .tx_buffer_length(64)
        .sda_enable_pullup(false) // pull-ups are on the board
        .scl_enable_pullup(false);
    let mut slave = I2cSlaveDriver::new(&mut bus.i2c, &mut bus.sda, &mut bus.scl, link::I2C_ADDR, &i2c_cfg)?;
    let mut buf: Vec<u8> = Vec::with_capacity(128);
    let mut chunk = [0u8; link::STATUS_LEN_V2];
    let mut last_check = Instant::now();

    // Offer an initial frame so the PIC syncs its sequence number.
    let first = shared.lock().unwrap().outbox.frame();
    let _ = slave.write(&first, 10);

    loop {
        let led_on = {
            let s = shared.lock().unwrap();
            heartbeat(boot.elapsed(), s.wifi.mode == "client" && s.wifi.ip.is_some(), s.online())
        };
        let _ = if led_on { bus.led.set_high() } else { bus.led.set_low() };

        if last_check.elapsed() > Duration::from_millis(500) {
            last_check = Instant::now();
            let mut s = shared.lock().unwrap();
            s.outbox.expire(); // also while the PIC is silent
            if let Some(job) = auto_update_check(&mut s, boot) {
                s.pic.job = Some(job);
                s.pic.state = "queued";
                s.pic.msg = "automatic update".into();
            }
        }
        if shared.lock().unwrap().pic.job.is_some() {
            return Ok(()); // dropping the driver frees the pins for ICSP
        }
        match slave.read(&mut chunk, 5) {
            Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
            _ => continue,
        }
        let Some(st) = link::take_latest_status(&mut buf) else { continue };

        {
            let mut s = shared.lock().unwrap();
            if !s.online() {
                s.link_up = true; // PIC (re)started talking
            }
            if st.busy() {
                s.quiet_since = None;
            } else if s.quiet_since.is_none() {
                s.quiet_since = Some(Instant::now());
            }
            if let Some(t) = st.disp_type {
                s.disp_type = t;
            }
            s.outbox.on_status(&st);
            s.outbox.expire();
            s.status = Some(st);
            s.last_rx = Some(Instant::now());
        }
        memory_io::on_status(shared, &st, boot.elapsed());
        let frame = shared.lock().unwrap().outbox.frame();

        // Replace whatever is waiting in the TX FIFO with the current
        // command frame, but not while the PIC reads it: a swap mid-read
        // garbles the frame. The first PIC firmware reads within 2 ms of its
        // status (and gets the frame loaded on the pass before); later ones
        // pause 8 ms first and get this one.
        icsp::wait_us(FRAME_SWAP_WAIT_US);
        unsafe {
            esp_idf_svc::sys::i2c_reset_tx_fifo(0);
        }
        if let Err(e) = slave.write(&frame, 10) {
            warn!("I2C slave write failed: {e}");
        }
    }
}

/// Status LED (GPIO2, D4 "STATUS" on the interface board) pattern:
/// - one short blink a second: Wi-Fi joined, tuner talking
/// - two short blinks every 2 s: Wi-Fi joined, tuner not talking
/// - fast even blinking (4 per second): no Wi-Fi network (setup access point, or still connecting)
/// - steady on: programming the PIC (set in run_job)
fn heartbeat(t: Duration, wifi_ok: bool, tuner: bool) -> bool {
    let ms = t.as_millis() as u64;
    match (wifi_ok, tuner) {
        (true, true) => ms % 1000 < 80,
        (true, false) => {
            let p = ms % 2000;
            p < 80 || (200..280).contains(&p)
        }
        (false, _) => ms % 250 < 125,
    }
}

/// Decide whether to start an automatic update (or an ICSP look at a
/// silent PIC). Called twice a second from the link task.
fn auto_update_check(s: &mut Shared, boot: Instant) -> Option<PicJob> {
    // While new ESP32 firmware is on trial the module may restart at any time.
    if s.pic_busy() || s.esp_update || ota::on_trial() {
        return None;
    }
    if !s.online() {
        // Never heard from the PIC: blank, old firmware without the link,
        // or crashed. Look at it once over ICSP.
        if s.last_rx.is_none() && !s.fw.silent_checked && boot.elapsed() > SILENT_CHECK_AFTER {
            s.fw.silent_checked = true;
            s.fw.note = "PIC not talking: checking it over ICSP".into();
            return Some(PicJob::Auto);
        }
        return None;
    }
    let (fp, _) = s.fw.stored?;
    if s.fw.attempted {
        return None;
    }
    if s.pic_fp() == Some(fp) {
        s.fw.attempted = true;
        s.fw.note = "PIC firmware matches the stored image".into();
        return None;
    }
    if !s.quiet_since.is_some_and(|t| t.elapsed() >= QUIET_BEFORE_FLASH) {
        s.fw.announced = None;
        s.fw.note = "update waiting: no RF and no tune for 5 s first".into();
        return None;
    }
    match s.fw.announced {
        None => {
            s.fw.announced = Some(Instant::now());
            s.fw.note = "updating the PIC".into();
            let big = matches!(s.disp_type, 4 | 5);
            let lines: &[&str] = if big { &["PIC update", "Do not", "transmit"] } else { &["PIC update", "Do not transmit"] };
            s.outbox.push_text(lines, 60);
            None
        }
        Some(t) if t.elapsed() >= ANNOUNCE_TIME || s.outbox.is_empty() => Some(PicJob::Auto),
        Some(_) => None,
    }
}

fn set_pic(shared: &SharedRef, state: &'static str, msg: String, progress: u8) {
    let mut s = shared.lock().unwrap();
    s.pic.state = state;
    s.pic.msg = msg;
    s.pic.progress = progress;
}

/// What to do once program mode has been left.
enum After {
    Nothing,
    /// blank PIC and nothing stored: draw a hint on the OLED ourselves
    DrawBlankHint(oled::DisplaySettings),
}

fn run_job(bus: &mut Bus, shared: &SharedRef, job: PicJob) {
    let auto = matches!(job, PicJob::Auto);
    set_pic(shared, "busy", "entering program mode".into(), 0);
    let _ = bus.led.set_high();
    let mut after = After::Nothing;
    let result = (|| -> Result<String> {
        let display = if matches!(job, PicJob::Identify) { Default::default() } else { find_display(bus)? };
        let mut p = Icsp::enter(&mut bus.sda, &mut bus.scl, &mut bus.ctl)?;
        match job {
            PicJob::Identify => {
                let (id, cfg) = p.read_config_space();
                let what = if id & 0x3FE0 == icsp::DEVID_PIC16F1938 {
                    format!("PIC16F1938 rev {}", id & 0x1F)
                } else {
                    format!("unexpected device ID 0x{id:04X}")
                };
                let uid = p.read_user_ids();
                Ok(format!(
                    "{what}, CONFIG1 0x{:04X}, CONFIG2 0x{:04X}, firmware {:014X}",
                    cfg[0],
                    cfg[1],
                    hex::user_ids_to_fp(uid)
                ))
            }
            PicJob::Program(img, mut opt) => {
                opt.display = display;
                let sh = shared.clone();
                let mut cb = move |m: &str, pc: u8| set_pic(&sh, "busy", m.into(), pc);
                let settings = p.program(&img, &opt, &mut cb)?;
                Ok(format!("programmed and verified ({})", settings_note(settings)))
            }
            PicJob::Auto => {
                p.check_device()?;
                let uid = p.read_user_ids();
                let blank = uid.iter().all(|&w| w == hex::BLANK) && p.read_prog(1)[0] == hex::BLANK;
                let eeprom = p.read_eeprom(16);
                shared.lock().unwrap().fw.attempted = true;
                let stored = store::load()?;
                let Some(mut img) = stored else {
                    if blank {
                        if let Some(d) = oled::DisplaySettings::from_eeprom(&eeprom) {
                            after = After::DrawBlankHint(d);
                        }
                        return Ok("the PIC is blank and no firmware is stored: upload one".into());
                    }
                    return Ok("no firmware stored to compare with".into());
                };
                if !blank && hex::user_ids_to_fp(uid) == img.fingerprint() {
                    return Ok("PIC firmware already matches the stored image".into());
                }
                img.stamp();
                let opt = icsp::Options { write_eeprom: false, display };
                let sh = shared.clone();
                let mut cb = move |m: &str, pc: u8| set_pic(&sh, "busy", m.into(), pc);
                let settings = p.program(&img, &opt, &mut cb)?;
                Ok(format!("automatic update to {:014X} done ({})", img.fingerprint(), settings_note(settings)))
            }
        }
        // `p` drops here: Vpp off, PIC reset and released
    })();
    let _ = bus.led.set_low();
    {
        let mut s = shared.lock().unwrap();
        s.status = None; // the PIC was reset; wait for fresh status
        s.last_rx = None;
        s.quiet_since = None;
        s.fw.announced = None;
        s.outbox.clear();
    }
    if let After::DrawBlankHint(d) = after {
        draw_blank_hint(bus, shared, d);
    }
    match result {
        Ok(msg) => {
            info!("PIC: {msg}");
            if auto {
                shared.lock().unwrap().fw.note = msg.clone();
            }
            set_pic(shared, "ok", msg, 100);
        }
        Err(e) => {
            warn!("PIC programmer: {e}");
            if auto {
                shared.lock().unwrap().fw.note = format!("automatic update failed: {e}");
            }
            set_pic(shared, "error", e.to_string(), 0);
        }
    }
}

fn settings_note(s: icsp::Settings) -> &'static str {
    match s {
        icsp::Settings::Kept => "EEPROM kept",
        icsp::Settings::Filled => "EEPROM was empty: defaults written",
        icsp::Settings::Replaced => "EEPROM written",
        icsp::Settings::Missing => "EEPROM is empty and the file has no defaults",
    }
}

/// Which display is on the bus. Holds the PIC in reset meanwhile, because it
/// drives the same two wires.
fn find_display(bus: &mut Bus) -> Result<[u8; 2]> {
    bus.ctl.mclr_rst.set_high()?;
    std::thread::sleep(Duration::from_millis(20));
    let found = oled::find(&mut bus.i2c, &mut bus.sda, &mut bus.scl);
    bus.ctl.mclr_rst.set_low()?;
    found
}

/// Blank PIC: hold it in reset and draw where to upload firmware.
fn draw_blank_hint(bus: &mut Bus, shared: &SharedRef, d: oled::DisplaySettings) {
    let ip = shared.lock().unwrap().wifi.ip.map(|i| i.to_string()).unwrap_or_else(|| wifi::SETUP_IP.into());
    let mode = shared.lock().unwrap().wifi.mode;
    let url = format!("http://{ip}/");
    let mut lines = vec!["PIC is blank.", "Upload its .hex at"];
    lines.push(&url);
    if mode == "setup" {
        lines.push("(WiFi: ATU-100)");
    }
    let _ = bus.ctl.mclr_rst.set_high();
    std::thread::sleep(Duration::from_millis(5));
    if let Err(e) = oled::draw(&mut bus.i2c, &mut bus.sda, &mut bus.scl, d, &lines) {
        warn!("OLED: {e}");
    }
    let _ = bus.ctl.mclr_rst.set_low();
}
