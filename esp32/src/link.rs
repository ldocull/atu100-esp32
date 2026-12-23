//! PIC <-> ESP32 link frames. Keep in step with pic/src/esp_link.h.
//!
//! The PIC is the I2C master. Each pass of its main loop it writes a
//! STATUS frame to us, then reads a 7-byte COMMAND frame back.
//! A command is repeated (same sequence number) until the PIC echoes that
//! sequence number as `ack_seq` in a STATUS frame; then the next queued
//! command goes out with a new sequence number. A command (other than
//! display text) not acked within `CMD_TTL` is dropped, so that it cannot
//! run minutes later.
//!
//! STATUS frames are 24 bytes (protocol 2: adds the firmware fingerprint
//! from the PIC's user ID words and the display type) or 16 bytes
//! (protocol 1, older PIC firmware).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const I2C_ADDR: u8 = 0x42;

pub const STATUS_MAGIC: u8 = 0xA5;
pub const STATUS_LEN_V1: usize = 16;
pub const STATUS_LEN_V2: usize = 24;
pub const CMD_MAGIC: u8 = 0x5A;
pub const CMD_LEN: usize = 7;

/// Text buffer on the PIC: 4 lines of 16 characters.
pub const TEXT_LINES: usize = 4;
pub const TEXT_COLS: usize = 16;

/// Longest command queue (a full text message is about 35 commands).
const QUEUE_MAX: usize = 96;

/// How long a tuner command may wait for its ack.
const CMD_TTL: Duration = Duration::from_secs(5);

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
    /// The same, but the PIC measures first and skips it if there is RF. It
    /// acks either way; firmware that doesn't know it acks and does nothing.
    SetLcNoRf { ind: u8, cap: u8, sw: bool },
    Wake,
    TextClear,
    TextPut { index: u8, chars: [u8; 2] },
    TextShow { secs: u8 },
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
            Command::SetLcNoRf { ind, cap, sw } => (10, [ind & 0x7F, cap & 0x7F, sw as u8]),
            Command::Wake => (6, [0; 3]),
            Command::TextClear => (7, [0; 3]),
            Command::TextPut { index, chars } => (8, [index, chars[0], chars[1]]),
            Command::TextShow { secs } => (9, [secs, 0, 0]),
        }
    }

    fn is_text(self) -> bool {
        matches!(self, Command::TextClear | Command::TextPut { .. } | Command::TextShow { .. })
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
    /// PIC user ID words (protocol 2 only)
    pub user_id: Option<[u16; 4]>,
    /// display type from PIC EEPROM cell 1 (protocol 2 only)
    pub disp_type: Option<u8>,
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

    /// RF present or a tune running: not a time to reset the PIC.
    pub fn busy(&self) -> bool {
        self.power_raw > 0 || self.has(flags::TUNING)
    }

    /// Frame length for the version byte that follows the magic.
    fn frame_len(version: u8) -> Option<usize> {
        match version {
            1 => Some(STATUS_LEN_V1),
            2 => Some(STATUS_LEN_V2),
            _ => None,
        }
    }

    /// Parse one STATUS frame (`b` holds exactly one frame).
    pub fn parse(b: &[u8]) -> Option<Status> {
        if b.len() < 2 || b[0] != STATUS_MAGIC || Self::frame_len(b[1]) != Some(b.len()) {
            return None;
        }
        if b.iter().fold(0u8, |a, &x| a.wrapping_add(x)) != 0 {
            return None;
        }
        let le16 = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        let v2 = b[1] == 2;
        Some(Status {
            ack_seq: b[2],
            flags: b[3],
            ind: b[4],
            cap: b[5],
            power_raw: le16(6) as i16,
            swr_raw: le16(8) as i16,
            l_nh: le16(10),
            c_pf: le16(12),
            user_id: v2.then(|| [le16(14), le16(16), le16(18), le16(20)]),
            disp_type: v2.then(|| b[22]),
        })
    }
}

/// Find the newest valid STATUS frame in `buf` and drop everything up to
/// and including it. Leaves a possible partial frame at the end.
pub fn take_latest_status(buf: &mut Vec<u8>) -> Option<Status> {
    let mut found = None;
    let mut consumed = 0;
    let mut i = 0;
    while i + 1 < buf.len() {
        if buf[i] == STATUS_MAGIC {
            if let Some(len) = Status::frame_len(buf[i + 1]) {
                if i + len > buf.len() {
                    break; // wait for the rest of this frame
                }
                if let Some(st) = Status::parse(&buf[i..i + len]) {
                    found = Some(st);
                    i += len;
                    consumed = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    if found.is_some() {
        buf.drain(..consumed);
    } else if buf.len() > 4 * STATUS_LEN_V2 {
        // nothing valid in a long run of bytes: keep only the tail
        let keep = STATUS_LEN_V2 - 1;
        let cut = buf.len() - keep;
        buf.drain(..cut);
    }
    found
}

/// Command queue: the front command is offered to the PIC until acked.
pub struct Outbox {
    seq: u8,
    /// each command with the time it was queued
    queue: VecDeque<(Command, Instant)>,
}

impl Default for Outbox {
    fn default() -> Self {
        Self::new()
    }
}

impl Outbox {
    pub fn new() -> Self {
        Self { seq: 0, queue: VecDeque::new() }
    }

    fn next_seq(&mut self) {
        self.seq = match self.seq.wrapping_add(1) {
            0 => 1,
            s => s,
        };
    }

    /// Queue a command behind any others.
    pub fn push(&mut self, cmd: Command) {
        if self.queue.len() >= QUEUE_MAX {
            log::warn!("command queue full, dropping {cmd:?}");
            return;
        }
        if self.queue.is_empty() {
            self.next_seq();
        }
        self.queue.push_back((cmd, Instant::now()));
    }

    /// Queue a text message for the display, replacing one not yet sent.
    /// `lines` are cut to 16 characters; only printable ASCII is kept.
    pub fn push_text(&mut self, lines: &[&str], secs: u8) {
        self.drop_text();
        let mut buf = [b' '; TEXT_LINES * TEXT_COLS];
        for (l, text) in lines.iter().take(TEXT_LINES).enumerate() {
            for (c, ch) in text.bytes().take(TEXT_COLS).enumerate() {
                buf[l * TEXT_COLS + c] = if (b' '..=b'~').contains(&ch) { ch } else { b'?' };
            }
        }
        self.push(Command::TextClear);
        for i in (0..buf.len()).step_by(2) {
            let chars = [buf[i], buf[i + 1]];
            if chars != [b' ', b' '] {
                self.push(Command::TextPut { index: i as u8, chars });
            }
        }
        self.push(Command::TextShow { secs });
    }

    /// Remove queued text commands (but not one already being offered).
    fn drop_text(&mut self) {
        let front = self.queue.pop_front();
        self.queue.retain(|(c, _)| !c.is_text());
        if let Some(f) = front {
            self.queue.push_front(f);
        }
    }

    /// Called with each STATUS frame: once the PIC has acked our
    /// sequence number, move on to the next command.
    pub fn on_status(&mut self, st: &Status) {
        if !self.queue.is_empty() && st.ack_seq == self.seq {
            self.queue.pop_front();
            if !self.queue.is_empty() {
                self.next_seq();
            }
        }
    }

    /// Drop tuner commands that have waited too long. Text has no side
    /// effects, so it may wait (a tune can keep the PIC away for longer).
    pub fn expire(&mut self) {
        let stale = |(c, t): &(Command, Instant)| !c.is_text() && t.elapsed() > CMD_TTL;
        let front_stale = self.queue.front().is_some_and(stale);
        self.queue.retain(|e| {
            let drop = stale(e);
            if drop {
                log::warn!("tuner did not confirm {:?}, dropped", e.0);
            }
            !drop
        });
        if front_stale && !self.queue.is_empty() {
            self.next_seq();
        }
    }

    /// First queued non-text command, for the status page.
    pub fn pending(&self) -> Option<Command> {
        self.queue.iter().map(|&(c, _)| c).find(|c| !c.is_text())
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Forget everything (the PIC was reset).
    pub fn clear(&mut self) {
        self.queue.clear();
    }

    pub fn frame(&self) -> [u8; CMD_LEN] {
        let cmd = self.queue.front().map_or(Command::Nop, |&(c, _)| c);
        let (code, args) = cmd.encode();
        let mut f = [CMD_MAGIC, self.seq, code, args[0], args[1], args[2], 0];
        let sum = f[..CMD_LEN - 1].iter().fold(0u8, |a, &x| a.wrapping_add(x));
        f[CMD_LEN - 1] = 0u8.wrapping_sub(sum);
        f
    }
}
