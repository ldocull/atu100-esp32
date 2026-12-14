//! ATU-100 Extended network front end (ESP32-WROOM-32 DevKit, ESP-IDF std).
//!
//! Bring-up stage: opens the serial link to the PIC (UART2, 9600 8N1), asks for its version and
//! logs every line the PIC sends, parsed with `logic::pic_link`. Wi-Fi setup, discovery, the
//! port 4649 server, the memory table and rigctld polling are added in step 3 of the plan.
//!
//! Wiring (see docs/hardware.md):
//!   GPIO17 (U2TXD) -> level shifter -> PROG pin 4, DAT / RB7 (PIC RX)
//!   GPIO16 (U2RXD) <- level shifter <- PROG pin 5, CLK / RB6 (PIC TX)
//!   GND            -- PROG pin 3
//! The same two lines carry ICSP when the ESP32 programs the PIC (step 3).

mod logic;

use esp_idf_svc::hal::delay::TickType;
use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::uart::{config::Config, UartDriver};
use esp_idf_svc::hal::units::Hertz;

use logic::pic_link::{parse_reply, Command};

fn main() -> anyhow_lite::Result {
    // Needed once so the runtime patches in esp-idf-sys link. See esp-rs/esp-idf-template#71.
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();
    log::info!("ATU-100 ESP32 front end {}", env!("CARGO_PKG_VERSION"));

    let p = Peripherals::take()?;
    let uart = UartDriver::new(
        p.uart2,
        p.pins.gpio17,
        p.pins.gpio16,
        Option::<AnyIOPin>::None,
        Option::<AnyIOPin>::None,
        &Config::default().baudrate(Hertz(9600)),
    )?;

    uart.write(Command::Version.to_line().as_bytes())?;
    uart.write(Command::Report.to_line().as_bytes())?;

    let timeout = TickType::new_millis(100).ticks();
    let mut line = Vec::<u8>::with_capacity(96);
    let mut buf = [0u8; 64];
    loop {
        let n = uart.read(&mut buf, timeout)?;
        for &b in &buf[..n] {
            if b == b'\n' {
                let text = String::from_utf8_lossy(&line);
                match parse_reply(&text) {
                    Some(r) => log::info!("PIC: {r:?}"),
                    None if !text.trim().is_empty() => log::warn!("PIC (unparsed): {}", text.trim()),
                    None => {}
                }
                line.clear();
            } else if line.len() < 96 {
                line.push(b);
            }
        }
    }
}

/// `main` can use `?` on every ESP-IDF error type without pulling in anyhow.
mod anyhow_lite {
    pub type Result = std::result::Result<(), Box<dyn std::error::Error>>;
}
