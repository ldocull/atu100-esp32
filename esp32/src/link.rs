//! PIC <-> ESP32 link frames. Keep in step with pic/src/esp_link.h.
//!
//! The PIC is the I2C master. Each pass of its main loop it writes a
//! 16-byte STATUS frame to us, then reads a 7-byte COMMAND frame back.
//! A command is repeated (same sequence number) until the PIC echoes that
//! sequence number as `ack_seq` in a STATUS frame.

pub const I2C_ADDR: u8 = 0x42;
pub const PROTO_VER: u8 = 1;

pub const STATUS_MAGIC: u8 = 0xA5;
pub const STATUS_LEN: usize = 16;
pub const CMD_MAGIC: u8 = 0x5A;
pub const CMD_LEN: usize = 7;

pub mod flags {
    pub const AUTO: u8 = 0x01;
    pub const BYPASS: u8 = 0x02;
    pub const SW: u8 = 0x04;
    pub const OVERLOAD: u8 = 0x08;
    pub const TEST: u8 = 0x10;
    pub const TUNING: u8 = 0x20;
    pub const DISPLAY_ON: u8 = 0x40;
    pub const P_HIGH: u8 = 0x80;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Nop,
    Tune,
    Reset,
    Bypass(bool),
    Auto(bool),
    SetLc { ind: u8, cap: u8, sw: bool },
    Wake,
}

impl Command {
    fn encode(self) -> (u8, [u8; 3]) {
        match self {
            Command::Nop => (0, [0; 3]),
            Command::Tune => (1, [0; 3]),
            Command::Reset => (2, [0; 3]),
            Command::Bypass(on) => (3, [on as u8, 0, 0]),
            Command::Auto(on) => (4, [on as u8, 0, 0]),
            Command::SetLc { ind, cap, sw } => (5, [ind & 0x7F, cap & 0x7F, sw as u8]),
            Command::Wake => (6, [0; 3]),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Status {
    pub ack_seq: u8,
    pub flags: u8,
    pub ind: u8,
    pub cap: u8,
    /// 0.1 W units, or 1 W units when `flags::P_HIGH` is set
    pub power_raw: i16,
    /// SWR x 100; 0 when there is no RF
    pub swr_raw: i16,
    pub l_nh: u16,
    pub c_pf: u16,
}

impl Status {
    pub fn has(&self, f: u8) -> bool {
        self.flags & f != 0
    }

    pub fn power_w(&self) -> f32 {
        if self.has(flags::P_HIGH) {
            self.power_raw as f32
        } else {
            self.power_raw as f32 / 10.0
        }
    }

    pub fn swr(&self) -> f32 {
        self.swr_raw as f32 / 100.0
    }

    /// Parse one STATUS frame. `b` must be exactly STATUS_LEN bytes.
    pub fn parse(b: &[u8]) -> Option<Status> {
        if b.len() != STATUS_LEN || b[0] != STATUS_MAGIC || b[1] != PROTO_VER {
            return None;
        }
        if b.iter().fold(0u8, |a, &x| a.wrapping_add(x)) != 0 {
            return None;
        }
        let le16 = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        Some(Status {
            ack_seq: b[2],
            flags: b[3],
            ind: b[4],
            cap: b[5],
            power_raw: le16(6) as i16,
            swr_raw: le16(8) as i16,
            l_nh: le16(10),
            c_pf: le16(12),
        })
    }
}

/// Find the newest valid STATUS frame in `buf` and drop everything up to
/// and including it. Leaves a possible partial frame at the end.
pub fn take_latest_status(buf: &mut Vec<u8>) -> Option<Status> {
    let mut found = None;
    let mut consumed = 0;
    let mut i = 0;
    while i + STATUS_LEN <= buf.len() {
        if buf[i] == STATUS_MAGIC {
            if let Some(st) = Status::parse(&buf[i..i + STATUS_LEN]) {
                found = Some(st);
                i += STATUS_LEN;
                consumed = i;
                continue;
            }
        }
        i += 1;
    }
    if found.is_some() {
        buf.drain(..consumed);
    } else if buf.len() > 4 * STATUS_LEN {
        // nothing valid in a long run of bytes: keep only the tail
        let keep = STATUS_LEN - 1;
        let cut = buf.len() - keep;
        buf.drain(..cut);
    }
    found
}

/// Command queue state: the frame we keep offering to the PIC.
pub struct Outbox {
    seq: u8,
    cmd: Command,
}

impl Default for Outbox {
    fn default() -> Self {
        Self::new()
    }
}

impl Outbox {
    pub fn new() -> Self {
        Self { seq: 0, cmd: Command::Nop }
    }

    /// Queue a new command (replaces one not yet done).
    pub fn push(&mut self, cmd: Command) {
        self.seq = match self.seq.wrapping_add(1) {
            0 => 1,
            s => s,
        };
        self.cmd = cmd;
    }

    /// Called with each STATUS frame: once the PIC has acked our
    /// sequence number, fall back to NOP.
    pub fn on_status(&mut self, st: &Status) {
        if st.ack_seq == self.seq {
            self.cmd = Command::Nop;
        }
    }

    pub fn pending(&self) -> Option<Command> {
        match self.cmd {
            Command::Nop => None,
            c => Some(c),
        }
    }

    pub fn frame(&self) -> [u8; CMD_LEN] {
        let (code, args) = self.cmd.encode();
        let mut f = [CMD_MAGIC, self.seq, code, args[0], args[1], args[2], 0];
        let sum = f[..CMD_LEN - 1].iter().fold(0u8, |a, &x| a.wrapping_add(x));
        f[CMD_LEN - 1] = 0u8.wrapping_sub(sum);
        f
    }
}
