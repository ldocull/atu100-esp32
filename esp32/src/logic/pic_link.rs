//! The serial line protocol between the ESP32 and the PIC16F1938 (see docs/serial-protocol.md).
//! 9600 8N1, ASCII, one command or reply per line ending in '\n' ('\r' is ignored).

use std::fmt;

/// Relay state: L and C are the 7-bit relay codes the PIC writes to its relays (0..=127),
/// `sw` is the capacitor side (false = input side, true = output side).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lc {
    pub l: u8,
    pub c: u8,
    pub sw: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Manual,
    Bypass,
}

/// ESP32 -> PIC
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// `T`: run the stock auto-tune. The PIC answers `OK` at once and `D ...` when done.
    Tune,
    /// `X`: cancel a tune in progress.
    Cancel,
    /// `S <l> <c> <sw>`: set the relays, no RF needed.
    Set(Lc),
    /// `R`: report the current state.
    Report,
    /// `B 1` / `B 0`: bypass on or off.
    Bypass(bool),
    /// `A 1` / `A 0`: the PIC's own SWR-triggered auto mode on or off.
    Auto(bool),
    /// `V`: firmware version.
    Version,
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Command::Tune => write!(f, "T"),
            Command::Cancel => write!(f, "X"),
            Command::Set(lc) => write!(f, "S {} {} {}", lc.l, lc.c, lc.sw as u8),
            Command::Report => write!(f, "R"),
            Command::Bypass(on) => write!(f, "B {}", on as u8),
            Command::Auto(on) => write!(f, "A {}", on as u8),
            Command::Version => write!(f, "V"),
        }
    }
}

impl Command {
    /// The bytes to send, with the line ending.
    pub fn to_line(&self) -> String {
        format!("{self}\n")
    }
}

/// What the PIC reports in `R` and `D` lines. Missing fields stay None.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub lc: Lc,
    /// Forward and reverse detector readings, mV at the PIC pin.
    pub fwd_mv: Option<u16>,
    pub rvs_mv: Option<u16>,
    /// Forward power in tenths of a watt (P_High boards: whole watts, see docs).
    pub power: Option<u16>,
    /// SWR x 100 (112 = 1.12:1). 999 or more means no reading.
    pub swr_x100: Option<u16>,
    pub mode: Option<Mode>,
}

impl Status {
    pub fn swr(&self) -> Option<f32> {
        self.swr_x100.filter(|&s| s >= 100 && s < 999).map(|s| s as f32 / 100.0)
    }
}

/// PIC -> ESP32
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Ok,
    /// `E <text>`: a command the PIC could not do.
    Error(String),
    /// `R ...`: answer to Report.
    Report(Status),
    /// `D ...`: a tune finished, whoever started it (command, Tune button or the PIC's auto mode).
    TuneDone(Status),
    /// `I <text>`: version and boot banner.
    Info(String),
}

/// Parse one line from the PIC. Returns None for a line that is not part of the protocol.
pub fn parse_reply(line: &str) -> Option<Reply> {
    let line = line.trim_matches(|c: char| c == '\r' || c == '\n' || c == ' ');
    let (head, rest) = match line.split_once(' ') {
        Some((h, r)) => (h, r.trim()),
        None => (line, ""),
    };
    match head {
        "OK" => Some(Reply::Ok),
        "E" => Some(Reply::Error(rest.to_string())),
        "I" => Some(Reply::Info(rest.to_string())),
        "R" => parse_status(rest).map(Reply::Report),
        "D" => parse_status(rest).map(Reply::TuneDone),
        _ => None,
    }
}

/// `L=45 C=12 W=1 F=812 V=95 P=850 S=112 M=A` in any order. L and C are required.
fn parse_status(fields: &str) -> Option<Status> {
    let mut st = Status::default();
    let (mut have_l, mut have_c) = (false, false);
    for f in fields.split_ascii_whitespace() {
        let (k, v) = f.split_once('=')?;
        match k {
            "L" => {
                st.lc.l = v.parse().ok().filter(|&x: &u8| x <= 127)?;
                have_l = true;
            }
            "C" => {
                st.lc.c = v.parse().ok().filter(|&x: &u8| x <= 127)?;
                have_c = true;
            }
            "W" => st.lc.sw = v == "1",
            "F" => st.fwd_mv = v.parse().ok(),
            "V" => st.rvs_mv = v.parse().ok(),
            "P" => st.power = v.parse().ok(),
            "S" => st.swr_x100 = v.parse().ok(),
            "M" => {
                st.mode = match v {
                    "A" => Some(Mode::Auto),
                    "M" => Some(Mode::Manual),
                    "B" => Some(Mode::Bypass),
                    _ => None,
                }
            }
            _ => {} // newer PIC firmware may add fields
        }
    }
    (have_l && have_c).then_some(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_commands() {
        assert_eq!(Command::Tune.to_line(), "T\n");
        let lc = Lc { l: 45, c: 12, sw: true };
        assert_eq!(Command::Set(lc).to_line(), "S 45 12 1\n");
        assert_eq!(Command::Bypass(false).to_line(), "B 0\n");
        assert_eq!(Command::Auto(true).to_line(), "A 1\n");
    }

    #[test]
    fn parses_tune_done() {
        let r = parse_reply("D L=45 C=12 W=1 S=112\r\n").unwrap();
        let Reply::TuneDone(st) = r else { panic!("{r:?}") };
        assert_eq!(st.lc, Lc { l: 45, c: 12, sw: true });
        assert_eq!(st.swr(), Some(1.12));
        assert_eq!(st.power, None);
    }

    #[test]
    fn parses_report_any_order() {
        let r = parse_reply("R M=B P=850 V=95 F=812 S=999 W=0 C=0 L=127 Q=7").unwrap();
        let Reply::Report(st) = r else { panic!("{r:?}") };
        assert_eq!(st.lc, Lc { l: 127, c: 0, sw: false });
        assert_eq!(st.mode, Some(Mode::Bypass));
        assert_eq!(st.fwd_mv, Some(812));
        assert_eq!(st.swr(), None); // 999 = no reading
    }

    #[test]
    fn rejects_bad_lines() {
        assert_eq!(parse_reply("D C=12 W=1"), None); // no L
        assert_eq!(parse_reply("R L=200 C=1"), None); // L out of range
        assert_eq!(parse_reply("R L=1 C=1 junk"), None);
        assert_eq!(parse_reply("hello"), None);
        assert_eq!(parse_reply("OK"), Some(Reply::Ok));
        assert_eq!(parse_reply("E busy"), Some(Reply::Error("busy".into())));
    }
}
