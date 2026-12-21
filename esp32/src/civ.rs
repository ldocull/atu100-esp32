//! CI-V on the Bluetooth link: the tuner takes the GPA100's side.
//!
//! gpa100_server talks to a Xiegu GPA100 over BLE (service 0xFFE0,
//! characteristic 0xFFE1) as if it were an Icom IC-705: CI-V radio address
//! 0xA4, controller address 0xE0, frames `FE FE <to> <from> <cmd> [data] FD`.
//! The tuner offers the same service and understands the same frames, so the
//! server can drive it with the code it already uses for the amp:
//!
//! | Server sends                          | Meaning                    |
//! |---------------------------------------|----------------------------|
//! | `FE FE E0 A4 03 <5 BCD bytes> FD`     | frequency (push or reply)  |
//! | `FE FE E0 A4 1C 00 <00/01> FD`        | TX state (PTT)             |
//!
//! Like the amp, the tuner asks for the frequency itself when a client
//! subscribes (`FE FE A4 E0 03 FD`).
//!
//! The tuner's own commands (STATUS, TUNE, SET, ... see lines.rs) travel as
//! plain text lines on the same characteristic. Text never contains 0xFE or
//! 0xFD, so gpa100_server's frame parser skips it, and [`Rx`] below tells
//! the two apart.

pub const PREAMBLE: u8 = 0xFE;
pub const EOM: u8 = 0xFD;
/// The IC-705's CI-V address, which the server answers as.
pub const RADIO_ADDR: u8 = 0xA4;
/// The controller address the GPA100 uses for itself.
pub const CONTROLLER_ADDR: u8 = 0xE0;

const CMD_FREQ_BROADCAST: u8 = 0x00;
const CMD_FREQ: u8 = 0x03;
const CMD_TX_STATE: u8 = 0x1C;

/// Longest CI-V frame or text line kept; anything longer is dropped.
const MAX_FRAME: usize = 64;
const MAX_LINE: usize = 128;

/// `FE FE A4 E0 03 FD`: ask the "radio" for its frequency.
pub const READ_FREQUENCY: [u8; 6] = [PREAMBLE, PREAMBLE, RADIO_ADDR, CONTROLLER_ADDR, CMD_FREQ, EOM];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// The radio's frequency in Hz.
    Frequency(u64),
    /// The radio is transmitting (true) or receiving.
    TxState(bool),
    /// Handshake, polls meant for someone else, anything else.
    Other,
}

/// Decode 5 CI-V BCD bytes (least significant pair first) into Hz.
pub fn decode_freq_bcd(bytes: &[u8]) -> Option<u64> {
    if bytes.len() != 5 {
        return None;
    }
    let mut hz = 0u64;
    for &b in bytes.iter().rev() {
        let (hi, lo) = (b >> 4, b & 0x0F);
        if hi > 9 || lo > 9 {
            return None;
        }
        hz = hz * 100 + u64::from(hi) * 10 + u64::from(lo);
    }
    Some(hz)
}

/// Make sense of one complete frame (`FE ... FD`).
pub fn parse(frame: &[u8]) -> Frame {
    match frame {
        [PREAMBLE, PREAMBLE, to, RADIO_ADDR, cmd, bcd @ .., EOM]
            if (*to == CONTROLLER_ADDR || *to == 0x00) && (*cmd == CMD_FREQ || *cmd == CMD_FREQ_BROADCAST) =>
        {
            decode_freq_bcd(bcd).map_or(Frame::Other, Frame::Frequency)
        }
        [PREAMBLE, PREAMBLE, to, RADIO_ADDR, CMD_TX_STATE, 0x00, tx, EOM] if *to == CONTROLLER_ADDR || *to == 0x00 => {
            Frame::TxState(*tx != 0)
        }
        _ => Frame::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Civ(Vec<u8>),
    Line(String),
}

/// Splits the bytes written to the characteristic into CI-V frames and
/// text lines. A line ends at CR, LF or the end of the write; a CI-V frame
/// may be split across writes.
#[derive(Default)]
pub struct Rx {
    civ: Vec<u8>,
    in_civ: bool,
    text: Vec<u8>,
}

impl Rx {
    pub fn push(&mut self, data: &[u8]) -> Vec<Item> {
        let mut out = Vec::new();
        for &b in data {
            if self.in_civ {
                self.civ.push(b);
                if b == EOM {
                    out.push(Item::Civ(std::mem::take(&mut self.civ)));
                    self.in_civ = false;
                } else if self.civ.len() > MAX_FRAME {
                    self.civ.clear();
                    self.in_civ = false;
                }
            } else if b == PREAMBLE {
                self.in_civ = true;
                self.civ.clear();
                self.civ.push(b);
            } else if b == b'\n' || b == b'\r' {
                if !self.text.is_empty() {
                    out.push(Item::Line(String::from_utf8_lossy(&self.text).into_owned()));
                    self.text.clear();
                }
            } else if self.text.len() < MAX_LINE {
                self.text.push(b);
            }
        }
        // Phone BLE apps (nRF Connect, LightBlue) can't type a line ending,
        // so a write that ends in the middle of text ends the line too.
        // Every command fits in one 20-byte write.
        if !self.in_civ && !self.text.is_empty() {
            out.push(Item::Line(String::from_utf8_lossy(&self.text).into_owned()));
            self.text.clear();
        }
        out
    }
}
