//! Direct OLED drawing, for when the PIC cannot show messages itself
//! (blank chip). The ESP32 is then the bus master; the caller holds the
//! PIC in reset so it cannot drive the bus.
//!
//! The screen contents and controller set-up come from oled_core.rs; this
//! file only sends them. Display settings come from the PIC's EEPROM,
//! read over ICSP. Only the OLED types (2-5) are supported.

use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::i2c::{I2cConfig, I2cDriver, I2C0};
use esp_idf_svc::hal::prelude::*;

pub use crate::oled_core::DisplaySettings;

/// Displays the tuner can use: 8-bit I2C address, display type. The OLED type
/// can't be told over I2C, so cfg.toml says which one is fitted.
fn known() -> [(u8, u8); 4] {
    let oled = env!("ATU_CFG_OLED_TYPE").parse().unwrap_or(5);
    [(0x78, oled), (0x7A, oled), (0x4E, 1), (0x7E, 1)]
}

/// Look for the display and give the address and type for EEPROM cells 0 and
/// 1. Without an answer: the OLED at its usual address. The byte sent does
/// nothing on an OLED, and on an LCD's port chip what the PIC sets again when
/// it starts.
pub fn find(i2c: &mut I2C0, sda: &mut AnyIOPin, scl: &mut AnyIOPin) -> anyhow::Result<[u8; 2]> {
    let cfg = I2cConfig::new().baudrate(100.kHz().into()).sda_enable_pullup(false).scl_enable_pullup(false);
    let mut bus = I2cDriver::new(i2c, sda, scl, &cfg)?;
    let known = known();
    let found = known.iter().find(|(addr, _)| bus.write(addr >> 1, &[0], 50).is_ok());
    match found {
        Some((addr, t)) => log::info!("display found at 0x{addr:02X}, type {t}"),
        None => log::warn!("no display answers; assuming an OLED"),
    }
    let (addr, t) = *found.unwrap_or(&known[0]);
    Ok([addr, t])
}

pub fn draw(i2c: &mut I2C0, sda: &mut AnyIOPin, scl: &mut AnyIOPin, d: DisplaySettings, lines: &[&str]) -> anyhow::Result<()> {
    let cfg = I2cConfig::new().baudrate(100.kHz().into()).sda_enable_pullup(false).scl_enable_pullup(false);
    let mut bus = I2cDriver::new(i2c, sda, scl, &cfg)?;
    for t in crate::oled_core::transactions(&d, lines) {
        bus.write(d.addr >> 1, &t, 100)?;
    }
    Ok(())
}
