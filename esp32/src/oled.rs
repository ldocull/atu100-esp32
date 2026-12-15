//! Direct SSD1306 drawing, for when the PIC cannot show messages itself
//! (blank chip). The ESP32 is then the bus master; the caller holds the
//! PIC in reset so it cannot drive the bus.
//!
//! Display settings come from the PIC's EEPROM (cells 0, 1, 7, 8), read
//! over ICSP. Only the OLED types (2-5) are supported; the init sequences
//! match pic/src/oled_control.c. Text is drawn small: 5x8 font, 21
//! characters per line, one line per display page.

use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::i2c::{I2cConfig, I2cDriver, I2C0};
use esp_idf_svc::hal::prelude::*;

/// The PIC's font, 5 bytes per character from ' ' to '\x7F'.
const FONT_SRC: &str = include_str!("../../pic/src/font5x8.h");

fn font() -> Vec<u8> {
    FONT_SRC
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .flat_map(|l| l.split(','))
        .filter_map(|t| t.trim().strip_prefix("0x").and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub struct DisplaySettings {
    /// 8-bit I2C write address (0x78 / 0x7A)
    pub addr: u8,
    /// 2/3 128x32, 4/5 128x64
    pub disp_type: u8,
    pub shift_line: u8,
    pub oled_shift: u8,
}

impl DisplaySettings {
    /// From the first 9 EEPROM bytes; a blank EEPROM gives a 128x32 OLED at 0x78.
    pub fn from_eeprom(e: &[u8]) -> Option<Self> {
        let get = |i: usize| e.get(i).copied().unwrap_or(0xFF);
        if get(1) == 0xFF {
            return Some(Self { addr: 0x78, disp_type: 2, shift_line: 0, oled_shift: 0 });
        }
        let t = get(1);
        if !(2..=5).contains(&t) {
            return None; // LED or 1602 LCD: nothing we can draw on
        }
        let fix = |v: u8| if v == 0xFF { 0 } else { v };
        Some(Self { addr: get(0), disp_type: t, shift_line: fix(get(7)), oled_shift: fix(get(8)) })
    }

    fn pages(&self) -> u8 {
        if self.disp_type <= 3 {
            4
        } else {
            8
        }
    }
}

pub fn draw(i2c: &mut I2C0, sda: &mut AnyIOPin, scl: &mut AnyIOPin, d: DisplaySettings, lines: &[&str]) -> anyhow::Result<()> {
    let cfg = I2cConfig::new().baudrate(100.kHz().into()).sda_enable_pullup(false).scl_enable_pullup(false);
    let mut bus = I2cDriver::new(i2c, sda, scl, &cfg)?;
    let addr = d.addr >> 1;
    let t = d.disp_type;
    let mut cmds: Vec<u8> = vec![0x00, 0xAE, 0xD5, 0x80];
    if t <= 3 {
        let offset = if t == 2 { d.shift_line } else { 31u8.wrapping_add(d.shift_line) };
        cmds.extend_from_slice(&[0xA8, 0x3F, 0xD3, offset, 0x40, 0x8D, 0x14, 0x81, 180, 0xD9, 0x22]);
        cmds.extend_from_slice(&[0x20, 0x02, 0x21, 0, 127, 0x2E]);
        cmds.extend_from_slice(if t == 2 { &[0xA0, 0xC0] } else { &[0xA1, 0xC8] });
        cmds.extend_from_slice(&[0xDA, 0x02, 0xDB, 0x40]);
    } else {
        cmds.extend_from_slice(&[0xA8, 63, 0xD3, d.shift_line, 0x40, 0x8D, 0x14, 0x81, 255, 0xD9, 0xF1]);
        cmds.extend_from_slice(&[0x20, 0x02, 0x21, 0, 127, 0x2E]);
        cmds.extend_from_slice(if t == 4 { &[0xA0, 0xC0] } else { &[0xA1, 0xC8] });
        cmds.extend_from_slice(&[0xDA, 0x12, 0xDB, 0x40]);
    }
    cmds.extend_from_slice(&[0xA4, 0xA6]);
    bus.write(addr, &cmds, 100)?;

    let font = font();
    for page in 0..d.pages() {
        let mut row = vec![0u8; 129];
        row[0] = 0x40; // data stream
        if let Some(text) = lines.get(page as usize) {
            for (i, ch) in text.bytes().take(21).enumerate() {
                let g = if (b' '..=0x7F).contains(&ch) { (ch - b' ') as usize } else { (b'?' - b' ') as usize };
                for col in 0..5 {
                    row[1 + i * 6 + col] = font.get(g * 5 + col).copied().unwrap_or(0);
                }
            }
        }
        let col = d.oled_shift;
        bus.write(addr, &[0x00, 0xB0 + page, col & 0x0F, 0x10 | (col >> 4)], 100)?;
        bus.write(addr, &row, 100)?;
    }
    bus.write(addr, &[0x80, 0xAF], 100)?; // display on
    Ok(())
}
