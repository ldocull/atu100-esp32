//! Updates of the ESP32's own firmware over Wi-Fi.
//!
//! There are two app slots (partitions.csv). An upload goes into the one that
//! is not running, so the running firmware stays behind as the fallback:
//!
//! 1. The image is checked while it arrives (`install`); it is made the boot
//!    slot only when it is complete and its checksum is right.
//! 2. After the restart the bootloader runs it on trial. If it resets before
//!    it is confirmed (a crash, a watchdog, a power cut), the bootloader goes
//!    back to the previous slot by itself.
//! 3. `main` confirms it (`confirm`) once Wi-Fi and the web server have been
//!    up for a while, so firmware that is kept can always be updated again.
//!    With no confirmation in `TRIAL_LIMIT`, `start_guard`'s thread restarts
//!    the module, which has the same effect as a crash.
//!
//! The trial needs CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE in the bootloader
//! too, so espflash.toml flashes the bootloader from this build rather than
//! espflash's own.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use esp_idf_svc::sys;
use log::{info, warn};

use crate::SharedRef;

/// How long Wi-Fi has to stay up before new firmware is kept.
pub const HEALTHY_FOR: Duration = Duration::from_secs(20);
/// New firmware that is not confirmed by then is given up. Joining the
/// network may take most of a minute (see wifi.rs).
const TRIAL_LIMIT: Duration = Duration::from_secs(180);
/// Longest wait for the PIC programmer or RF to finish before a restart.
const RESTART_WAIT: Duration = Duration::from_secs(600);

/// Project name in the app descriptor (the package name). Firmware from
/// before Wi-Fi updates says "libespidf", so it is refused too: it could
/// not be updated over Wi-Fi again.
const PROJECT: &str = env!("CARGO_PKG_NAME");
/// Where the app descriptor sits in an image: after the image header (24
/// bytes) and the first segment's header (8).
const DESC_OFFSET: usize = 32;
/// Bytes needed from the start of an image to identify it.
pub const HEAD_LEN: usize = DESC_OFFSET + core::mem::size_of::<sys::esp_app_desc_t>();

static ON_TRIAL: AtomicBool = AtomicBool::new(false);
/// The bootloader left a new image unmarked: it cannot fall back.
static NO_FALLBACK: AtomicBool = AtomicBool::new(false);
static SHARED: OnceLock<SharedRef> = OnceLock::new();

type Part = *const sys::esp_partition_t;

/// Version and build time of an image.
#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    pub version: String,
    /// UTC, to the second: tells two builds of one version apart
    pub built: String,
}

fn text(field: &[core::ffi::c_char]) -> String {
    field.iter().take_while(|&&c| c != 0).map(|&c| c as u8 as char).filter(|c| (' '..='~').contains(c)).collect()
}

fn build_of(d: &sys::esp_app_desc_t) -> Option<Build> {
    (d.magic_word == sys::ESP_APP_DESC_MAGIC_WORD && text(&d.project_name) == PROJECT)
        .then(|| Build { version: text(&d.version), built: format!("{} {}", text(&d.date), text(&d.time)) })
}

fn build_in(part: Part) -> Option<Build> {
    if part.is_null() {
        return None;
    }
    let mut d = sys::esp_app_desc_t::default();
    sys::esp!(unsafe { sys::esp_ota_get_partition_description(part, &mut d) }).ok()?;
    build_of(&d)
}

fn label(part: Part) -> String {
    if part.is_null() {
        return "?".into();
    }
    text(unsafe { &(*part).label })
}

fn running() -> Part {
    unsafe { sys::esp_ota_get_running_partition() }
}

fn other() -> Part {
    unsafe { sys::esp_ota_get_next_update_partition(core::ptr::null()) }
}

fn state(part: Part) -> Option<sys::esp_ota_img_states_t> {
    let mut st = 0;
    sys::esp!(unsafe { sys::esp_ota_get_state_partition(part, &mut st) }).ok()?;
    Some(st)
}

pub struct Info {
    pub running: Option<Build>,
    pub slot: String,
    /// running on trial, not kept yet
    pub trial: bool,
    /// false: the bootloader is too old to fall back (needs a USB flash)
    pub fallback: bool,
    /// firmware in the other slot that `go_back` can start
    pub previous: Option<Build>,
    /// firmware in the other slot that was tried and did not start
    pub failed: Option<Build>,
}

pub fn info() -> Info {
    let o = other();
    let failed = !o.is_null() && unsafe { sys::esp_ota_get_last_invalid_partition() } == o;
    let b = build_in(o);
    let (previous, failed) = if failed { (None, b) } else { (b, None) };
    Info {
        running: build_in(running()),
        slot: label(running()),
        trial: on_trial(),
        fallback: !NO_FALLBACK.load(Ordering::Relaxed),
        previous,
        failed,
    }
}

pub fn on_trial() -> bool {
    ON_TRIAL.load(Ordering::Relaxed)
}

/// Call first thing at start. If this firmware is new and on trial, starts
/// the thread that gives it up when `confirm` is not called in time.
pub fn start_guard() {
    let r = running();
    let b = build_in(r).map(|b| format!("{} built {}", b.version, b.built)).unwrap_or_default();
    info!("firmware {b} running from app slot {}", label(r));
    match state(r) {
        Some(sys::esp_ota_img_states_t_ESP_OTA_IMG_PENDING_VERIFY) => {
            info!("new firmware on trial for up to {} s", TRIAL_LIMIT.as_secs());
            ON_TRIAL.store(true, Ordering::Relaxed);
            let t = std::thread::Builder::new().name("ota-guard".into()).stack_size(4096).spawn(|| {
                std::thread::sleep(TRIAL_LIMIT);
                if on_trial() {
                    warn!("new firmware did not get Wi-Fi going: back to the previous one");
                    restart_when_safe();
                }
            });
            if t.is_err() {
                // no way to end the trial later, so end it now
                esp_idf_svc::hal::reset::restart();
            }
        }
        Some(sys::esp_ota_img_states_t_ESP_OTA_IMG_NEW) => {
            warn!("this bootloader cannot fall back to the previous firmware: flash once over USB");
            NO_FALLBACK.store(true, Ordering::Relaxed);
        }
        _ => {}
    }
}

/// Lets restarts wait for the PIC programmer and RF.
pub fn set_shared(shared: SharedRef) {
    let _ = SHARED.set(shared);
}

/// Keep the running firmware. Does nothing unless it is on trial.
pub fn confirm() {
    if !on_trial() {
        return;
    }
    match sys::esp!(unsafe { sys::esp_ota_mark_app_valid_cancel_rollback() }) {
        Ok(()) => {
            ON_TRIAL.store(false, Ordering::Relaxed);
            info!("new firmware works: keeping it");
        }
        Err(e) => warn!("could not confirm the new firmware: {e}"),
    }
}

/// Restart once the PIC is not being programmed and there is no RF (a reset
/// also lets go of the PIC's reset line).
fn restart_when_safe() -> ! {
    let t = Instant::now();
    while t.elapsed() < RESTART_WAIT {
        // a lock that cannot be had is a stuck thread: wait, but not forever
        let safe = SHARED.get().is_none_or(|s| s.try_lock().is_ok_and(|s| s.pic.state != "busy" && !s.rf()));
        if safe {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    esp_idf_svc::hal::reset::restart()
}

/// Restart from the web server, after its reply has had time to go out.
pub fn restart_soon() {
    let t = std::thread::Builder::new().stack_size(4096).spawn(|| {
        std::thread::sleep(Duration::from_millis(1000));
        restart_when_safe();
    });
    if t.is_err() {
        esp_idf_svc::hal::reset::restart();
    }
}

/// Checks that `head`, the first `HEAD_LEN` bytes of an upload, starts
/// firmware for this module.
pub fn identify(head: &[u8]) -> Result<Build, String> {
    if head.len() < HEAD_LEN || head[0] != sys::ESP_IMAGE_HEADER_MAGIC as u8 {
        return Err("not an ESP32 firmware file: use atu100-esp32.bin".into());
    }
    // unaligned, and every bit pattern is a valid esp_app_desc_t
    let d: sys::esp_app_desc_t = unsafe { core::ptr::read_unaligned(head[DESC_OFFSET..].as_ptr().cast()) };
    build_of(&d).ok_or_else(|| "this is not ATU-100 firmware, or it is too old for Wi-Fi updates".into())
}

/// Biggest image the slot takes.
pub fn max_size() -> usize {
    let o = other();
    if o.is_null() { 0 } else { unsafe { (*o).size as usize } }
}

/// An update being written into the other slot. Dropped before `finish`, it
/// leaves the slot unusable and the boot slot as it was.
pub struct Update {
    part: Part,
    handle: Option<sys::esp_ota_handle_t>,
}

/// `Shared::esp_update` keeps this to one at a time.
pub fn begin() -> anyhow::Result<Update> {
    let part = other();
    let mut handle = 0;
    // erases as it goes, so the upload is not held up by one long erase
    sys::esp!(unsafe { sys::esp_ota_begin(part, sys::OTA_WITH_SEQUENTIAL_WRITES as usize, &mut handle) })?;
    Ok(Update { part, handle: Some(handle) })
}

impl Update {
    pub fn write(&mut self, data: &[u8]) -> anyhow::Result<()> {
        let h = self.handle.expect("open until finish");
        sys::esp!(unsafe { sys::esp_ota_write(h, data.as_ptr().cast(), data.len()) })?;
        Ok(())
    }

    /// Check the whole image and make it the one that starts next.
    pub fn finish(mut self) -> anyhow::Result<()> {
        let h = self.handle.take().expect("open until finish");
        let r = sys::esp!(unsafe { sys::esp_ota_end(h) })
            .and_then(|()| sys::esp!(unsafe { sys::esp_ota_set_boot_partition(self.part) }));
        if let Err(e) = r {
            self.spoil();
            anyhow::bail!("the file is damaged or incomplete ({e})");
        }
        Ok(())
    }

    /// Wipe the image's start, so a partial one is not offered as "previous".
    fn spoil(&self) {
        unsafe { sys::esp_partition_erase_range(self.part, 0, 4096) };
    }
}

impl Drop for Update {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            unsafe { sys::esp_ota_abort(h) };
            self.spoil();
        }
    }
}

/// Start the previous firmware at the next restart (on trial, like an update).
pub fn go_back() -> anyhow::Result<Build> {
    let Some(b) = info().previous else {
        anyhow::bail!("there is no previous firmware to go back to");
    };
    sys::esp!(unsafe { sys::esp_ota_set_boot_partition(other()) })
        .map_err(|e| anyhow::anyhow!("the previous firmware is not usable ({e})"))?;
    Ok(b)
}
