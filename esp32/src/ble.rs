//! Bluetooth LE link, built only with `--features bluetooth`.
//!
//! The tuner looks like a Xiegu GPA100 to gpa100_server: a BLE peripheral
//! with service 0xFFE0 and one characteristic 0xFFE1 (write, write without
//! response, notify). The server connects to it as the central, exactly as
//! it does to the amp, and keeps a second, separate link for the amp. CI-V
//! frequency and TX-state frames come in on it (civ.rs); the tuner's own
//! text commands share it (lines.rs). One client at a time, like the amp:
//! advertising stops while a client is connected and starts again after.
//!
//! Wi-Fi keeps running alongside; the two share the radio.

use std::sync::{Arc, Mutex};
use std::time::Duration;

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
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sys::{EspError, ESP_FAIL};
use log::{info, warn};

use crate::civ::{self, Frame, Item, Rx};
use crate::lines::{self, Radio, Session};
use crate::SharedRef;

/// Name the tuner advertises. gpa100_server lists it with the amps because
/// it offers the FFE0 service; the name tells the two apart.
pub const DEVICE_NAME: &str = "ATU-100";
pub const SERVICE_UUID: u16 = 0xFFE0;
pub const CHAR_UUID: u16 = 0xFFE1;
const CCCD_UUID: u16 = 0x2902;
const APP_ID: u16 = 0;
/// ATT payload before the client asks for a bigger MTU.
const DEFAULT_MTU: u16 = 23;
const MAX_WRITE: u16 = 244;
/// How often a watching client is checked for a changed STATUS line.
const WATCH_PERIOD: Duration = Duration::from_millis(250);

type Driver = BtDriver<'static, Ble>;
type Gap = EspBleGap<'static, Ble, Arc<Driver>>;
type Gatts = EspGatts<'static, Ble, Arc<Driver>>;

struct Conn {
    id: ConnectionId,
    addr: BdAddr,
    subscribed: bool,
    mtu: u16,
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

struct Server {
    gap: Gap,
    gatts: Gatts,
    state: Mutex<State>,
    shared: SharedRef,
    radio: RadioRef,
}

/// Start the BLE service. Keep the returned value alive.
pub fn start(modem: BluetoothModem, nvs: EspDefaultNvsPartition, shared: SharedRef) -> Result<RadioRef> {
    let bt = Arc::new(BtDriver::<Ble>::new(modem, Some(nvs))?);
    let radio: RadioRef = Arc::new(Mutex::new(Radio::default()));
    let server = Arc::new(Server {
        gap: EspBleGap::new(bt.clone())?,
        gatts: EspGatts::new(bt)?,
        state: Mutex::new(State::default()),
        shared,
        radio: radio.clone(),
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

    // WATCH ON: send the STATUS line whenever it changes. This thread also
    // keeps `server` (and the driver) alive for good.
    std::thread::Builder::new()
        .name("ble-watch".into())
        .stack_size(6 * 1024)
        .spawn(move || loop {
            std::thread::sleep(WATCH_PERIOD);
            server.watch_tick();
        })?;
    info!("Bluetooth LE: advertising as {DEVICE_NAME}");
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
        if let BleGapEvent::AdvertisingConfigured(_) = ev {
            self.gap.start_advertising()?;
        }
        Ok(())
    }

    fn on_gatts(&self, gatt_if: GattInterface, ev: GattsEvent) -> Result<(), EspError> {
        match ev {
            GattsEvent::ServiceRegistered { status, app_id } if app_id == APP_ID => {
                ok(status)?;
                self.state.lock().unwrap().gatt_if = Some(gatt_if);
                self.gap.set_device_name(DEVICE_NAME)?;
                self.gap.set_adv_conf(&AdvConfiguration {
                    include_name: true,
                    service_uuid: Some(BtUuid::uuid16(SERVICE_UUID)),
                    flag: 0x06, // general discoverable, BLE only
                    ..Default::default()
                })?;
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
            GattsEvent::PeerConnected { conn_id, addr, .. } => {
                info!("Bluetooth: {addr} connected");
                self.state.lock().unwrap().conn = Some(Conn {
                    id: conn_id,
                    addr,
                    subscribed: false,
                    mtu: DEFAULT_MTU,
                    rx: Rx::default(),
                    session: Session::default(),
                });
            }
            GattsEvent::PeerDisconnected { addr, .. } => {
                info!("Bluetooth: {addr} disconnected");
                let mut st = self.state.lock().unwrap();
                if st.conn.as_ref().is_some_and(|c| c.addr == addr) {
                    st.conn = None;
                }
                drop(st);
                // The radio's state is only as good as the link that told us.
                *self.radio.lock().unwrap() = Radio::default();
                self.gap.start_advertising()?;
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
                // Greet, then ask for the frequency as the amp does.
                let id = conn.id;
                drop(st);
                self.send_text(id, lines::GREETING);
                self.send(id, &civ::READ_FREQUENCY);
            }
            return GattStatus::Ok;
        }
        if Some(handle) != chr {
            return GattStatus::Error;
        }
        let items = conn.rx.push(value);
        let id = conn.id;
        drop(st);
        for item in items {
            match item {
                Item::Civ(frame) => self.on_civ(&frame),
                Item::Line(line) => self.on_line(id, &line),
            }
        }
        GattStatus::Ok
    }

    fn on_civ(&self, frame: &[u8]) {
        let mut radio = self.radio.lock().unwrap();
        match civ::parse(frame) {
            Frame::Frequency(hz) => {
                if radio.freq_hz != Some(hz) {
                    info!("Bluetooth: frequency {hz} Hz ({})", lines::band_name(hz).unwrap_or("out of band"));
                }
                radio.freq_hz = Some(hz);
            }
            Frame::TxState(tx) => radio.tx = tx,
            Frame::Other => {}
        }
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
        let mut radio = *self.radio.lock().unwrap();
        let reply = lines::handle(line, &self.shared, &mut radio, &mut session);
        *self.radio.lock().unwrap() = radio;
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
