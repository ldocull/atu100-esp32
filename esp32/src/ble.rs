//! Bluetooth LE link, built only with `--features bluetooth`.
//!
//! The tuner looks like a Xiegu GPA100 to gpa100_server: a BLE peripheral
//! with service 0xFFE0 and one characteristic 0xFFE1 (write, write without
//! response, notify). The server connects to it as the central, exactly as
//! it does to the amp, and keeps a second, separate link for the amp. CI-V
//! frequency and TX-state frames come in on it (civ.rs); the tuner's own
//! text commands share it (lines.rs). One client at a time, like the amp,
//! but the newest wins: advertising stays on while connected, and a new
//! connection replaces the old one, so a client that saw the link drop can
//! come straight back without waiting for the tuner to notice.
//!
//! Wi-Fi keeps running alongside; the two share the radio.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use enumset::enum_set;
use esp_idf_svc::bt::ble::gap::{AdvConfiguration, BleGapEvent, EspBleGap};
use esp_idf_svc::bt::ble::gatt::server::{ConnectionId, EspGatts, GattsEvent, TransferId};
use esp_idf_svc::bt::ble::gatt::{
    AutoResponse, GattCharacteristic, GattDescriptor, GattId, GattInterface, GattResponse, GattServiceId,
    GattStatus, Handle, Permission, Property,
};
use esp_idf_svc::bt::{BdAddr, Ble, BtDriver, BtUuid};
use esp_idf_svc::hal::modem::BluetoothModem;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs};
use esp_idf_svc::sys::{EspError, ESP_FAIL};
use log::{info, warn};

use crate::civ::{self, Frame, Item, Rx};
use crate::lines::{self, Radio, Session};
use crate::SharedRef;

/// The tuner advertises as "ATU-100" or "ATU-100 <callsign>", with the
/// FFE0 service UUID beside it. The GPA100 advertises FFE0 with no name,
/// so the name (always starting "ATU") tells the two apart; the band-button
/// page and gpa100_server rely on that prefix.
pub const NAME_PREFIX: &str = "ATU-100";
/// Flags (3) + 16-bit UUID (4) + name header (2) + "ATU-100 " (8) + call
/// stays well inside the 31-byte advertisement.
pub const MAX_CALLSIGN: usize = 10;
const NVS_NS: &str = "ble";
const NVS_CALL: &str = "call";
pub const SERVICE_UUID: u16 = 0xFFE0;
/// The same UUID on the Bluetooth base (0000FFE0-0000-1000-8000-00805F9B34FB).
/// ESP-IDF takes advertised service UUIDs only as 128-bit values (a 2-byte
/// one is ESP_ERR_INVALID_ARG) and sends ones on the base as 16-bit.
const SERVICE_UUID_ADV: u128 = 0x0000_FFE0_0000_1000_8000_0080_5F9B_34FB;
pub const CHAR_UUID: u16 = 0xFFE1;
const CCCD_UUID: u16 = 0x2902;
const APP_ID: u16 = 0;
/// ATT payload before the client asks for a bigger MTU.
const DEFAULT_MTU: u16 = 23;
const MAX_WRITE: u16 = 244;
/// How often a watching client is checked for a changed STATUS line.
const WATCH_PERIOD: Duration = Duration::from_millis(250);
/// How often the tuner asks for the frequency, as the amp does. The band
/// memory learns only while the frequency keeps being reported, and
/// gpa100_server pushes it only when it changes.
const POLL_PERIOD: Duration = Duration::from_secs(3);
/// Connection parameters asked of the client after it connects: 15-30 ms
/// interval, no latency, 6 s supervision timeout. A long timeout rides out
/// the gaps when Wi-Fi has the shared radio; Windows may pick its own.
const CONN_MIN_MS: u32 = 15;
const CONN_MAX_MS: u32 = 30;
const CONN_TIMEOUT_MS: u32 = 6000;

type Driver = BtDriver<'static, Ble>;
type Gap = EspBleGap<'static, Ble, Arc<Driver>>;
type Gatts = EspGatts<'static, Ble, Arc<Driver>>;

struct Conn {
    id: ConnectionId,
    addr: BdAddr,
    since: Instant,
    subscribed: bool,
    mtu: u16,
    /// The client has sent CI-V (gpa100_server does; phone apps and the
    /// Windows app don't), so it answers frequency polls.
    civ: bool,
    rx: Rx,
    session: Session,
}

#[derive(Default)]
struct State {
    gatt_if: Option<GattInterface>,
    service: Option<Handle>,
    chr: Option<Handle>,
    cccd: Option<Handle>,
    conn: Option<Conn>,
    response: GattResponse,
}

/// What the Bluetooth link has learned from the radio side, for the web
/// page and, later, the tuning memory.
pub type RadioRef = Arc<Mutex<Radio>>;

/// Work handed from the Bluetooth stack's callback to the "ble" thread.
/// The callback runs on Bluedroid's BTC task, whose stack (3 KB by default)
/// is too small for formatting STATUS lines and the band memory, so it only
/// splits what arrived and queues it.
enum Job {
    Subscribed(ConnectionId),
    Civ(Vec<u8>),
    Line(ConnectionId, String),
}

struct Server {
    gap: Gap,
    gatts: Gatts,
    state: Mutex<State>,
    shared: SharedRef,
    radio: RadioRef,
    nvs: EspDefaultNvsPartition,
    callsign: Mutex<String>,
    boot: Instant,
    jobs: Mutex<Sender<Job>>,
    /// Why the last link ended and how long it lasted, for the next greeting.
    last_end: Mutex<Option<String>>,
}

/// Letters, digits, '/' and '-', up to MAX_CALLSIGN, upper-cased.
pub fn clean_callsign(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_uppercase();
    let ok = s.len() <= MAX_CALLSIGN && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '/' || c == '-');
    ok.then_some(s)
}

pub fn device_name(callsign: &str) -> String {
    if callsign.is_empty() {
        NAME_PREFIX.to_string()
    } else {
        format!("{NAME_PREFIX} {callsign}")
    }
}

/// Callsign saved over Bluetooth wins over the one built in from cfg.toml.
fn load_callsign(nvs: &EspDefaultNvsPartition) -> String {
    let mut buf = [0u8; 32];
    let saved = EspNvs::new(nvs.clone(), NVS_NS, true)
        .ok()
        .and_then(|n| n.get_str(NVS_CALL, &mut buf).ok().flatten().map(str::to_string));
    saved
        .or_else(|| clean_callsign(env!("ATU_CFG_CALLSIGN")))
        .unwrap_or_default()
}

/// Start the BLE service. Keep the returned value alive.
pub fn start(modem: BluetoothModem, nvs: EspDefaultNvsPartition, shared: SharedRef, boot: Instant) -> Result<RadioRef> {
    let bt = Arc::new(BtDriver::<Ble>::new(modem, Some(nvs.clone()))?);
    let radio: RadioRef = Arc::new(Mutex::new(Radio::default()));
    let callsign = load_callsign(&nvs);
    let (jobs, queue) = channel::<Job>();
    let server = Arc::new(Server {
        gap: EspBleGap::new(bt.clone())?,
        gatts: EspGatts::new(bt)?,
        state: Mutex::new(State::default()),
        shared,
        radio: radio.clone(),
        nvs,
        callsign: Mutex::new(callsign),
        boot,
        jobs: Mutex::new(jobs),
        last_end: Mutex::new(None),
    });

    {
        let s = server.clone();
        server.gap.subscribe(move |ev| log_err(s.on_gap(ev)))?;
    }
    {
        let s = server.clone();
        server.gatts.subscribe(move |(gatt_if, ev)| log_err(s.on_gatts(gatt_if, ev)))?;
    }
    server.gatts.register_app(APP_ID)?;

    // Answers what arrives (Job), and for WATCH ON sends the STATUS line
    // whenever it changes. This thread also keeps `server` (and the driver)
    // alive for good.
    std::thread::Builder::new()
        .name("ble".into())
        .stack_size(10 * 1024)
        .spawn(move || {
            let mut last_poll = Instant::now();
            let mut last_watch = Instant::now();
            loop {
                match queue.recv_timeout(WATCH_PERIOD) {
                    Ok(job) => server.run_job(job),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                if last_watch.elapsed() >= WATCH_PERIOD {
                    last_watch = Instant::now();
                    server.watch_tick();
                }
                if last_poll.elapsed() >= POLL_PERIOD {
                    last_poll = Instant::now();
                    server.poll_freq();
                }
            }
        })?;
    info!("Bluetooth LE: starting; {}", lines::heap_line());
    Ok(radio)
}

fn log_err(r: Result<(), EspError>) {
    if let Err(e) = r {
        warn!("Bluetooth: {e}");
    }
}

fn fail() -> EspError {
    EspError::from_infallible::<ESP_FAIL>()
}

impl Server {
    fn on_gap(&self, ev: BleGapEvent) -> Result<(), EspError> {
        // Advertising stays on while a client is connected, so a client whose
        // side saw the link drop can come straight back (see PeerConnected).
        if let BleGapEvent::AdvertisingConfigured(_) = ev {
            self.gap.start_advertising()?;
        }
        Ok(())
    }

    /// Set the GAP name and advertisement; advertising (re)starts once the
    /// stack confirms it (see on_gap).
    fn advertise(&self) -> Result<(), EspError> {
        let name = device_name(&self.callsign.lock().unwrap());
        info!("Bluetooth LE: advertising as \"{name}\"");
        self.gap.set_device_name(&name)?;
        self.gap.set_adv_conf(&AdvConfiguration {
            include_name: true,
            service_uuid: Some(BtUuid::uuid128(SERVICE_UUID_ADV)),
            flag: 0x06, // general discoverable, BLE only
            ..Default::default()
        })
    }

    /// CALLSIGN [call|NONE]
    fn callsign_cmd(&self, arg: Option<&str>) -> String {
        let Some(arg) = arg else {
            let c = self.callsign.lock().unwrap();
            return format!("CALLSIGN {}", if c.is_empty() { "none" } else { c.as_str() });
        };
        let call = if arg.eq_ignore_ascii_case("NONE") { Some(String::new()) } else { clean_callsign(arg) };
        let Some(call) = call else {
            return format!("ERR use CALLSIGN <up to {MAX_CALLSIGN} letters, digits, / or -> or CALLSIGN NONE");
        };
        let saved = EspNvs::new(self.nvs.clone(), NVS_NS, true).and_then(|mut n| n.set_str(NVS_CALL, &call));
        if let Err(e) = saved {
            return format!("ERR not saved: {e}");
        }
        *self.callsign.lock().unwrap() = call.clone();
        if let Err(e) = self.advertise() {
            warn!("Bluetooth: {e}");
        }
        format!("OK name={}", device_name(&call))
    }

    fn on_gatts(&self, gatt_if: GattInterface, ev: GattsEvent) -> Result<(), EspError> {
        match ev {
            GattsEvent::ServiceRegistered { status, app_id } if app_id == APP_ID => {
                ok(status)?;
                self.state.lock().unwrap().gatt_if = Some(gatt_if);
                // The service goes up even if advertising can't be set.
                log_err(self.advertise());
                self.gatts.create_service(
                    gatt_if,
                    &GattServiceId { id: GattId { uuid: BtUuid::uuid16(SERVICE_UUID), inst_id: 0 }, is_primary: true },
                    4, // service, characteristic + value, CCCD
                )?;
            }
            GattsEvent::ServiceCreated { status, service_handle, .. } => {
                ok(status)?;
                self.state.lock().unwrap().service = Some(service_handle);
                self.gatts.start_service(service_handle)?;
                self.gatts.add_characteristic(
                    service_handle,
                    &GattCharacteristic {
                        uuid: BtUuid::uuid16(CHAR_UUID),
                        permissions: enum_set!(Permission::Read | Permission::Write),
                        properties: enum_set!(Property::Read | Property::Write | Property::WriteNoResponse | Property::Notify),
                        max_len: MAX_WRITE as usize,
                        auto_rsp: AutoResponse::ByApp,
                    },
                    &[],
                )?;
            }
            GattsEvent::CharacteristicAdded { status, attr_handle, service_handle, char_uuid } => {
                ok(status)?;
                if char_uuid == BtUuid::uuid16(CHAR_UUID) {
                    self.state.lock().unwrap().chr = Some(attr_handle);
                    self.gatts.add_descriptor(
                        service_handle,
                        &GattDescriptor {
                            uuid: BtUuid::uuid16(CCCD_UUID),
                            permissions: enum_set!(Permission::Read | Permission::Write),
                        },
                    )?;
                }
            }
            GattsEvent::DescriptorAdded { status, attr_handle, descr_uuid, .. } => {
                ok(status)?;
                if descr_uuid == BtUuid::uuid16(CCCD_UUID) {
                    self.state.lock().unwrap().cccd = Some(attr_handle);
                }
            }
            GattsEvent::PeerConnected { conn_id, addr, conn_params, .. } => {
                info!(
                    "Bluetooth: {addr} connected, interval {} ms, timeout {} ms",
                    conn_params.interval_ms, conn_params.timeout_ms
                );
                log_err(self.gap.set_conn_params_conf(addr, CONN_MIN_MS, CONN_MAX_MS, 0, CONN_TIMEOUT_MS));
                let mut st = self.state.lock().unwrap();
                // One client at a time: the newest wins. When a client's side
                // has given up on a link (it saw it drop), the tuner may not
                // know yet; it would otherwise sit out the supervision timeout
                // before the client could connect again.
                if let Some(old) = st.conn.take() {
                    let end = format!("replaced by a new connection after {} s", old.since.elapsed().as_secs());
                    info!("Bluetooth: {} {end}", old.addr);
                    *self.last_end.lock().unwrap() = Some(end);
                    unsafe { esp_idf_svc::sys::esp_ble_gatts_close(gatt_if, old.id) };
                }
                st.conn = Some(Conn {
                    id: conn_id,
                    addr,
                    since: Instant::now(),
                    subscribed: false,
                    mtu: DEFAULT_MTU,
                    civ: false,
                    rx: Rx::default(),
                    session: Session::default(),
                });
                drop(st);
                // Connecting stops advertising; start it again.
                log_err(self.gap.start_advertising());
            }
            GattsEvent::PeerDisconnected { conn_id, addr, reason } => {
                let mut st = self.state.lock().unwrap();
                // By id: a client that came back has the same address.
                if let Some(c) = st.conn.take_if(|c| c.id == conn_id) {
                    let end = format!("{reason:?} after {} s", c.since.elapsed().as_secs());
                    info!("Bluetooth: {addr} disconnected: {end}");
                    *self.last_end.lock().unwrap() = Some(end);
                    drop(st);
                    // The radio's state is only as good as the link that told us.
                    *self.radio.lock().unwrap() = Radio::default();
                } else {
                    info!("Bluetooth: {addr} old link closed ({reason:?})");
                }
                log_err(self.gap.start_advertising());
            }
            GattsEvent::Mtu { conn_id, mtu } => {
                if let Some(c) = self.state.lock().unwrap().conn.as_mut().filter(|c| c.id == conn_id) {
                    c.mtu = mtu;
                }
            }
            GattsEvent::Read { conn_id, trans_id, handle, need_rsp, .. } => {
                if need_rsp {
                    self.read_response(gatt_if, conn_id, trans_id, handle)?;
                }
            }
            GattsEvent::Write { conn_id, trans_id, handle, offset, need_rsp, is_prep, value, .. } => {
                let status = self.on_write(conn_id, handle, offset, is_prep, value);
                if need_rsp {
                    self.gatts.send_response(gatt_if, conn_id, trans_id, status, None)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Reads of the characteristic or its CCCD.
    fn read_response(
        &self,
        gatt_if: GattInterface,
        conn_id: ConnectionId,
        trans_id: TransferId,
        handle: Handle,
    ) -> Result<(), EspError> {
        let mut st = self.state.lock().unwrap();
        let value: [u8; 2] = if Some(handle) == st.cccd {
            [st.conn.as_ref().is_some_and(|c| c.subscribed) as u8, 0]
        } else {
            [0, 0]
        };
        let len = if Some(handle) == st.cccd { 2 } else { 0 };
        st.response.attr_handle(handle).auth_req(0).offset(0).value(&value[..len]).map_err(|_| fail())?;
        self.gatts.send_response(gatt_if, conn_id, trans_id, GattStatus::Ok, Some(&st.response))
    }

    fn on_write(&self, conn_id: ConnectionId, handle: Handle, offset: u16, is_prep: bool, value: &[u8]) -> GattStatus {
        if is_prep || offset != 0 {
            return GattStatus::ReqNotSupported; // long writes: not used by the server
        }
        let mut st = self.state.lock().unwrap();
        let (cccd, chr) = (st.cccd, st.chr);
        let Some(conn) = st.conn.as_mut().filter(|c| c.id == conn_id) else {
            return GattStatus::Error;
        };
        if Some(handle) == cccd {
            let was = conn.subscribed;
            conn.subscribed = value.first().is_some_and(|v| v & 0x01 != 0);
            if conn.subscribed && !was {
                let id = conn.id;
                drop(st);
                self.queue(Job::Subscribed(id));
            }
            return GattStatus::Ok;
        }
        if Some(handle) != chr {
            return GattStatus::Error;
        }
        let items = conn.rx.push(value);
        conn.civ |= items.iter().any(|i| matches!(i, Item::Civ(_)));
        let id = conn.id;
        drop(st);
        for item in items {
            self.queue(match item {
                Item::Civ(frame) => Job::Civ(frame),
                Item::Line(line) => Job::Line(id, line),
            });
        }
        GattStatus::Ok
    }

    fn queue(&self, job: Job) {
        let _ = self.jobs.lock().unwrap().send(job);
    }

    /// On the "ble" thread.
    fn run_job(&self, job: Job) {
        match job {
            Job::Subscribed(id) => {
                // Greet, then ask for the frequency as the amp does.
                let end = self.last_end.lock().unwrap().clone();
                self.send_text(id, &lines::greeting(self.boot.elapsed(), end.as_deref()));
                self.send(id, &civ::READ_FREQUENCY);
            }
            Job::Civ(frame) => self.on_civ(&frame),
            Job::Line(id, line) => self.on_line(id, &line),
        }
    }

    fn on_civ(&self, frame: &[u8]) {
        match civ::parse(frame) {
            Frame::Frequency(hz) => lines::report_freq(&self.shared, hz, self.boot.elapsed()),
            Frame::TxState(tx) => self.radio.lock().unwrap().tx = tx,
            Frame::Other => {}
        }
    }

    /// Ask the connected client for the frequency (`FE FE A4 E0 03 FD`),
    /// only if it speaks CI-V: one poll goes out on subscribing, and a
    /// client that answers it keeps getting them.
    fn poll_freq(&self) {
        let id = match self.state.lock().unwrap().conn.as_ref() {
            Some(c) if c.subscribed && c.civ => c.id,
            _ => return,
        };
        self.send(id, &civ::READ_FREQUENCY);
    }

    fn on_line(&self, id: ConnectionId, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let mut session = {
            let mut st = self.state.lock().unwrap();
            match st.conn.as_mut().filter(|c| c.id == id) {
                Some(c) => std::mem::take(&mut c.session),
                None => return,
            }
        };
        let mut words = line.split_whitespace();
        let reply = if words.next().is_some_and(|v| v.eq_ignore_ascii_case("CALLSIGN")) {
            self.callsign_cmd(words.next())
        } else {
            let radio = *self.radio.lock().unwrap();
            lines::handle(line, &self.shared, &radio, &mut session, self.boot.elapsed())
        };
        if reply.starts_with("STATUS") {
            session.last_sent = reply.clone();
        }
        if let Some(c) = self.state.lock().unwrap().conn.as_mut().filter(|c| c.id == id) {
            c.session = session;
        }
        self.send_text(id, &reply);
    }

    fn watch_tick(&self) {
        let id = {
            let st = self.state.lock().unwrap();
            match st.conn.as_ref() {
                Some(c) if c.subscribed && c.session.watch => c.id,
                _ => return,
            }
        };
        let radio = *self.radio.lock().unwrap();
        let line = lines::status_line(&self.shared, &radio);
        {
            let mut st = self.state.lock().unwrap();
            let Some(c) = st.conn.as_mut().filter(|c| c.id == id) else { return };
            if c.session.last_sent == line {
                return;
            }
            c.session.last_sent = line.clone();
        }
        self.send_text(id, &line);
    }

    fn send_text(&self, id: ConnectionId, line: &str) {
        let mut b = Vec::with_capacity(line.len() + 2);
        b.extend_from_slice(line.as_bytes());
        b.extend_from_slice(b"\r\n");
        self.send(id, &b);
    }

    /// Notify the client, in pieces that fit its MTU.
    fn send(&self, id: ConnectionId, data: &[u8]) {
        let (gatt_if, chr, chunk) = {
            let st = self.state.lock().unwrap();
            match (st.gatt_if, st.chr, st.conn.as_ref()) {
                (Some(g), Some(h), Some(c)) if c.id == id && c.subscribed => (g, h, (c.mtu.max(DEFAULT_MTU) - 3) as usize),
                _ => return,
            }
        };
        for part in data.chunks(chunk) {
            if let Err(e) = self.gatts.notify(gatt_if, id, chr, part) {
                warn!("Bluetooth notify failed: {e}");
                return;
            }
        }
    }
}

fn ok(status: GattStatus) -> Result<(), EspError> {
    if matches!(status, GattStatus::Ok) {
        Ok(())
    } else {
        warn!("Bluetooth: GATT status {status:?}");
        Err(fail())
    }
}
