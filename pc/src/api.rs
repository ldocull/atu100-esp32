//! Client for the ESP32 module's web API (esp32/src/web.rs).

use std::time::Duration;

use serde::Deserialize;

/// Live tuner status from GET /api/status. Only `online`, `pending` and
/// `disp_type` are present while the tuner (PIC) is not talking.
#[derive(Deserialize, Clone, Debug, Default)]
#[allow(dead_code)] // mirrors the API; not every field is shown yet
pub struct Status {
    pub online: bool,
    pub pending: Option<String>,
    pub power_w: Option<f32>,
    pub swr: Option<f32>,
    pub l_uh: Option<f32>,
    pub c_pf: Option<u32>,
    pub ind: Option<u8>,
    pub cap: Option<u8>,
    pub sw: Option<u8>,
    pub auto: Option<bool>,
    pub bypass: Option<bool>,
    pub tuning: Option<bool>,
    pub overload: Option<bool>,
    pub test: Option<bool>,
    pub display: Option<bool>,
    pub disp_type: Option<u8>,
    pub pic_fp: Option<String>,
    /// Hz; 0 when only the band is known
    pub freq: Option<u32>,
    pub band: Option<String>,
    /// what the module's tuning memory did last; absent in older firmware
    pub band_note: Option<String>,
    #[serde(default)]
    pub saved_bands: Vec<String>,
}

impl Status {
    /// True when the tuner has reported at least once since the module booted.
    pub fn has_tuner_data(&self) -> bool {
        self.swr.is_some()
    }
}

/// The bands the module knows (esp32/src/tune_memory.rs).
pub const BANDS: [&str; 11] = ["160m", "80m", "60m", "40m", "30m", "20m", "17m", "15m", "12m", "10m", "6m"];
/// Their edges in Hz, in the same order.
const EDGES: [(u32, u32); 11] = [
    (1_800_000, 2_000_000),
    (3_500_000, 4_000_000),
    (5_250_000, 5_450_000),
    (7_000_000, 7_300_000),
    (10_100_000, 10_150_000),
    (14_000_000, 14_350_000),
    (18_068_000, 18_168_000),
    (21_000_000, 21_450_000),
    (24_890_000, 24_990_000),
    (28_000_000, 29_700_000),
    (50_000_000, 54_000_000),
];

/// The band a frequency is in, or "none".
pub fn band_of(hz: u32) -> &'static str {
    EDGES.iter().position(|(lo, hi)| (*lo..=*hi).contains(&hz)).map_or("none", |i| BANDS[i])
}

/// One saved setting, from GET /api/memory.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct Point {
    pub band: String,
    /// Hz; 0 when saved for the band
    pub freq: u32,
    pub ind: u8,
    pub cap: u8,
    pub sw: u8,
    /// 0 when not measured
    pub swr: f32,
}

#[derive(Deserialize)]
struct Memory {
    points: Vec<Point>,
}

/// GET /api/pic/firmware
#[derive(Deserialize, Clone, Debug, Default)]
#[allow(dead_code)]
pub struct Firmware {
    pub stored: Option<String>,
    #[serde(default)]
    pub words: u32,
    pub pic: Option<String>,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub up_to_date: bool,
    #[serde(default)]
    pub note: String,
}

/// One build of the module's own firmware.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Build {
    pub version: String,
    /// UTC
    pub built: String,
}

impl std::fmt::Display for Build {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} built {} UTC", self.version, self.built)
    }
}

impl Build {
    /// Reads the app descriptor at the start of an ESP32 .bin file, with the
    /// same checks as the module (esp32/src/ota.rs).
    pub fn from_image(bin: &[u8]) -> Option<Build> {
        let d = bin.get(32..32 + 256)?;
        let text = |at: usize, len: usize| {
            d[at..at + len].iter().take_while(|&&b| b != 0).map(|&b| b as char).collect::<String>()
        };
        (bin[0] == 0xE9 && d[..4] == 0xABCD_5432u32.to_le_bytes() && text(48, 32) == "atu100-esp32")
            .then(|| Build { version: text(16, 32), built: format!("{} {}", text(96, 16), text(80, 16)) })
    }
}

/// GET /api/esp/firmware: the module's own firmware.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct EspFirmware {
    pub running: Option<Build>,
    /// just updated, and not yet sure to be kept
    pub trial: bool,
    /// the module can go back by itself when an update does not start
    pub fallback: bool,
    pub previous: Option<Build>,
    /// an update that was tried and given up
    pub failed: Option<Build>,
}

/// GET /api/wifi
#[derive(Deserialize, Clone, Debug, Default)]
pub struct Wifi {
    pub mode: String,
    pub ssid: String,
    pub ip: Option<String>,
    pub saved: bool,
    pub setup_ssid: String,
}

/// GET /api/pic/status: the ICSP programmer job.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct PicJob {
    pub state: String,
    pub msg: String,
    pub progress: u8,
}

#[derive(Deserialize)]
struct Reply {
    ok: Option<bool>,
    error: Option<String>,
}

/// A command for the tuner, sent with POST /api/cmd.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Tune,
    Reset,
    Wake,
    Bypass(bool),
    Auto(bool),
    SetLc { ind: u8, cap: u8, sw: bool },
}

impl Cmd {
    /// The same command as a text line (bridge and Bluetooth).
    pub fn line(self) -> String {
        let b = |on: bool| if on { "ON" } else { "OFF" };
        match self {
            Cmd::Tune => "TUNE".into(),
            Cmd::Reset => "RESET".into(),
            Cmd::Wake => "WAKE".into(),
            Cmd::Bypass(on) => format!("BYPASS {}", b(on)),
            Cmd::Auto(on) => format!("AUTO {}", b(on)),
            Cmd::SetLc { ind, cap, sw } => format!("SET {} {} {}", ind.min(127), cap.min(127), sw as u8),
        }
    }

    fn query(self) -> String {
        let b = |on: bool| if on { 1 } else { 0 };
        match self {
            Cmd::Tune => "c=tune".into(),
            Cmd::Reset => "c=reset".into(),
            Cmd::Wake => "c=wake".into(),
            Cmd::Bypass(on) => format!("c=bypass&on={}", b(on)),
            Cmd::Auto(on) => format!("c=auto&on={}", b(on)),
            Cmd::SetLc { ind, cap, sw } => format!("c=set&ind={}&cap={}&sw={}", ind.min(127), cap.min(127), b(sw)),
        }
    }
}

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    base: String,
}

impl Client {
    /// `host` is an IP address or name, optionally with a port.
    pub fn new(host: &str, timeout: Duration) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(timeout))
            .timeout_global(Some(timeout * 4))
            .http_status_as_error(false)
            .build()
            .into();
        let host = host.trim().trim_start_matches("http://").trim_end_matches('/');
        Client { agent, base: format!("http://{host}") }
    }

    /// Longer timeout, for uploads.
    fn slow(&self) -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(3)))
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .build()
            .into()
    }

    fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T> {
        let mut r = self.agent.get(format!("{}{path}", self.base)).call().map_err(net_err)?;
        let text = r.body_mut().read_to_string().map_err(net_err)?;
        if !r.status().is_success() {
            return Err(reply_error(&text, r.status().as_u16()));
        }
        serde_json::from_str(&text).map_err(|e| format!("unexpected reply from {path}: {e}"))
    }

    fn finish(r: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<String> {
        let mut r = r.map_err(net_err)?;
        let text = r.body_mut().read_to_string().map_err(net_err)?;
        if !r.status().is_success() {
            return Err(reply_error(&text, r.status().as_u16()));
        }
        if let Ok(Reply { ok: Some(false), error }) = serde_json::from_str::<Reply>(&text) {
            return Err(error.unwrap_or_else(|| "the module refused the request".into()));
        }
        Ok(text)
    }

    pub fn status(&self) -> Result<Status> {
        self.get_json("/api/status")
    }

    pub fn firmware(&self) -> Result<Firmware> {
        self.get_json("/api/pic/firmware")
    }

    pub fn esp_firmware(&self) -> Result<EspFirmware> {
        self.get_json("/api/esp/firmware")
    }

    /// Send new firmware for the module itself. `progress` gets the number
    /// of bytes sent. Returns the build it restarts with.
    pub fn update_esp(&self, bin: &[u8], progress: impl FnMut(usize)) -> Result<Build> {
        struct Counting<'a, F>(&'a [u8], usize, F);
        impl<F: FnMut(usize)> std::io::Read for Counting<'_, F> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let max = buf.len().min(4096);
                let n = std::io::Read::read(&mut self.0, &mut buf[..max])?;
                self.1 += n;
                (self.2)(self.1);
                Ok(n)
            }
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(3)))
            .timeout_global(Some(Duration::from_secs(300)))
            .http_status_as_error(false)
            .build()
            .into();
        let mut body = Counting(bin, 0, progress);
        let r = agent
            .post(format!("{}/api/esp/firmware", self.base))
            .header("Content-Type", "application/octet-stream")
            .header("Content-Length", bin.len().to_string())
            .header("X-ATU-Update", "1")
            .send(ureq::SendBody::from_reader(&mut body));
        Self::new_build(r)
    }

    /// Restart the module with the firmware it ran before.
    pub fn esp_go_back(&self) -> Result<Build> {
        let url = format!("{}/api/esp/rollback", self.base);
        Self::new_build(self.agent.post(url).header("X-ATU-Update", "1").send_empty())
    }

    fn new_build(r: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Build> {
        #[derive(Deserialize)]
        struct New {
            new: Build,
        }
        serde_json::from_str::<New>(&Self::finish(r)?).map(|n| n.new).map_err(|e| e.to_string())
    }

    pub fn wifi(&self) -> Result<Wifi> {
        self.get_json("/api/wifi")
    }

    pub fn pic_job(&self) -> Result<PicJob> {
        self.get_json("/api/pic/status")
    }

    pub fn send(&self, cmd: Cmd) -> Result<()> {
        let url = format!("{}/api/cmd?{}", self.base, cmd.query());
        Self::finish(self.agent.post(url).send_empty()).map(|_| ())
    }

    /// Tell the module where the radio is: `hz=14074000` or `band=20m`.
    /// Returns the band, or "none" outside the bands.
    pub fn report(&self, what: &str) -> Result<String> {
        let url = format!("{}/api/freq?{what}", self.base);
        let text = Self::finish(self.agent.post(url).send_empty()).map_err(too_old)?;
        let s: ReportReply = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        Ok(s.band.unwrap_or_else(|| "none".into()))
    }

    /// Everything the tuning memory holds.
    pub fn memory(&self) -> Result<Vec<Point>> {
        self.get_json::<Memory>("/api/memory").map(|m| m.points)
    }

    /// Save the present L/C for the present band or frequency.
    pub fn save_point(&self) -> Result<Vec<Point>> {
        let url = format!("{}/api/memory", self.base);
        Self::points(Self::finish(self.agent.post(url).send_empty())?)
    }

    /// Forget one band, or "all".
    pub fn forget_points(&self, band: &str) -> Result<Vec<Point>> {
        let url = format!("{}/api/memory?band={band}", self.base);
        Self::points(Self::finish(self.agent.delete(url).call())?)
    }

    fn points(text: String) -> Result<Vec<Point>> {
        serde_json::from_str::<Memory>(&text).map(|m| m.points).map_err(|e| e.to_string())
    }

    /// Keep a .hex file in the module for automatic update.
    pub fn store_firmware(&self, hex: &[u8]) -> Result<Firmware> {
        let url = format!("{}/api/pic/firmware", self.base);
        let text = Self::finish(self.slow().post(url).header("Content-Type", "text/plain").send(hex))?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    pub fn remove_firmware(&self) -> Result<Firmware> {
        let url = format!("{}/api/pic/firmware", self.base);
        let text = Self::finish(self.agent.delete(url).call())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    /// Program the PIC once with this .hex file (starts a job; poll pic_job).
    pub fn program(&self, hex: &[u8], write_eeprom: bool) -> Result<()> {
        let url = format!("{}/api/pic/program?eeprom={}", self.base, write_eeprom as u8);
        Self::finish(self.slow().post(url).header("Content-Type", "text/plain").send(hex)).map(|_| ())
    }

    /// Read the PIC's chip ID over ICSP (starts a job; poll pic_job).
    pub fn identify(&self) -> Result<()> {
        let url = format!("{}/api/pic/identify", self.base);
        Self::finish(self.agent.post(url).send_empty()).map(|_| ())
    }

    /// Save a Wi-Fi network in the module; it restarts about 1 s later.
    pub fn set_wifi(&self, ssid: &str, psk: &str) -> Result<()> {
        let url = format!("{}/api/wifi", self.base);
        Self::finish(self.agent.post(url).send_form([("ssid", ssid), ("psk", psk)])).map(|_| ())
    }

    /// Forget the saved network; the module restarts.
    pub fn forget_wifi(&self) -> Result<()> {
        let url = format!("{}/api/wifi/forget", self.base);
        Self::finish(self.agent.post(url).send_empty()).map(|_| ())
    }
}

#[derive(Deserialize)]
struct ReportReply {
    band: Option<String>,
}

fn too_old(e: String) -> String {
    if e == "HTTP 404" || e == "HTTP 405" {
        "the module's firmware is too old for this: update it first".into()
    } else {
        e
    }
}

fn net_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "no answer (timed out)".into(),
        ureq::Error::Io(e) => format!("network error: {e}"),
        ureq::Error::ConnectionFailed | ureq::Error::HostNotFound => "cannot reach the module".into(),
        e => e.to_string(),
    }
}

fn reply_error(text: &str, code: u16) -> String {
    serde_json::from_str::<Reply>(text)
        .ok()
        .and_then(|r| r.error)
        .unwrap_or_else(|| format!("HTTP {code}"))
}
