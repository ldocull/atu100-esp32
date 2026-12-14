//! Pure logic with no hardware access. It builds for the ESP32 as part of the firmware and
//! on a PC as its own test crate (VS Code task "Test logic on PC"):
//!
//!     rustc --edition 2021 --test src/logic/mod.rs -o logic-tests && ./logic-tests

pub mod band;
pub mod memory;
pub mod pic_link;
