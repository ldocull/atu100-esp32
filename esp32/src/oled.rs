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

pub fn draw(i2c: &mut I2C0, sda: &mut AnyIOPin, scl: &mut AnyIOPin, d: DisplaySettings, lines: &[&str]) -> anyhow::Result<()> {
    let cfg = I2cConfig::new().baudrate(100.kHz().into()).sda_enable_pullup(false).scl_enable_pullup(false);
    let mut bus = I2cDriver::new(i2c, sda, scl, &cfg)?;
    for t in crate::oled_core::transactions(&d, lines) {
        bus.write(d.addr >> 1, &t, 100)?;
    }
    Ok(())
}
