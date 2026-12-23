//! High-voltage ICSP programmer for the PIC16F1938 (programming spec DS41397).
//!
//! Hardware (kicad/ESP32_Interface): DAT/CLK are the shared I2C lines behind
//! BSS138 level shifters, so both are driven open-drain. VPP_EN switches
//! ~8.5 V onto MCLR, MCLR_RST pulls MCLR low, OLED_ISO disconnects the OLED.
//! VPP_EN and MCLR_RST must never be on together (that shorts Vpp).
//!
//! Serial format: 6-bit command, then for commands with data a 16-bit
//! payload (start 0, 14 data bits, stop 0), all LSb first. The PIC latches
//! on the falling edge of CLK and drives read data after the rising edge.

use std::thread::sleep;
use std::time::Duration;

use esp_idf_svc::hal::delay::Ets;
use esp_idf_svc::hal::gpio::{AnyIOPin, AnyOutputPin, InputOutput, Output, PinDriver};

use crate::hex::{Image, BLANK, EEPROM_BYTES};

mod cmd {
    pub const LOAD_CONFIG: u8 = 0x00;
    pub const LOAD_PROG: u8 = 0x02;
    pub const LOAD_DATA: u8 = 0x03;
    pub const READ_PROG: u8 = 0x04;
    pub const READ_DATA: u8 = 0x05;
    pub const INC_ADDR: u8 = 0x06;
    pub const BEGIN_INT: u8 = 0x08;
    pub const BULK_ERASE_PROG: u8 = 0x09;
    pub const BULK_ERASE_DATA: u8 = 0x0B;
    pub const RESET_ADDR: u8 = 0x16;
}

pub const DEVID_PIC16F1938: u16 = 0x23A0;
const DEVID_MASK: u16 = 0x3FE0;
/// Words written per programming cycle. The PIC16F193x has only 8 write
/// latches, picked by the 3 LSbs of the address; its 32-word row is the
/// erase size. Loading more than 8 words overwrites the earlier ones.
const LATCH_WORDS: usize = 8;
/// Implemented bits of CONFIG1 / CONFIG2 (unimplemented bits read back arbitrarily).
const CONFIG_MASK: [u16; 2] = [0x3FFF, 0x3713];

/// Half a clock period. High levels come only from the 10k pull-ups through
/// the level shifters and the ribbon, so edges rise slowly: ~25 kHz clock.
const HALF_US: u32 = 20;
/// Extra reads of a word that fails to verify, to tell a bad read from a bad write.
const REREADS: usize = 3;
const T_PROG: Duration = Duration::from_millis(5); // TPINT 2.5 ms typical, 5 ms max
const T_PROG_CFG: Duration = Duration::from_millis(6); // TPINT config / data 5 ms
const T_ERASE: Duration = Duration::from_millis(10); // TERAB 5 ms

/// The three control outputs, owned by the link task for the board's lifetime.
pub struct Control {
    pub vpp_en: PinDriver<'static, AnyOutputPin, Output>,
    pub mclr_rst: PinDriver<'static, AnyOutputPin, Output>,
    pub oled_iso: PinDriver<'static, AnyOutputPin, Output>,
}

impl Control {
    /// Safe state: Vpp off, MCLR released, OLED connected.
    pub fn idle(&mut self) {
        let _ = self.vpp_en.set_low();
        let _ = self.mclr_rst.set_low();
        let _ = self.oled_iso.set_low();
    }
}

pub struct Options {
    /// Also write the data EEPROM from the hex file (overwrites saved settings).
    pub write_eeprom: bool,
}

pub type Progress<'a> = &'a mut dyn FnMut(&str, u8);

pub struct Icsp<'a> {
    dat: PinDriver<'a, AnyIOPin, InputOutput>,
    clk: PinDriver<'a, AnyIOPin, InputOutput>,
    ctl: &'a mut Control,
}

impl<'a> Icsp<'a> {
    /// Takes the bus pins and enters high-voltage program mode.
    pub fn enter(sda: &'a mut AnyIOPin, scl: &'a mut AnyIOPin, ctl: &'a mut Control) -> anyhow::Result<Self> {
        let mut dat = PinDriver::input_output_od(sda)?;
        let mut clk = PinDriver::input_output_od(scl)?;
        ctl.oled_iso.set_high()?;
        dat.set_low()?;
        clk.set_low()?;
        ctl.mclr_rst.set_high()?; // hold the PIC in reset
        sleep(Duration::from_millis(20));
        ctl.mclr_rst.set_low()?; // release, then raise MCLR to Vpp within microseconds
        ctl.vpp_en.set_high()?;
        sleep(Duration::from_millis(5)); // TENTH 250 us, plus Vpp rise
        Ok(Icsp { dat, clk, ctl })
    }

    fn bit(&mut self, one: bool) {
        let _ = if one { self.dat.set_high() } else { self.dat.set_low() };
        Ets::delay_us(HALF_US);
        let _ = self.clk.set_high();
        Ets::delay_us(HALF_US);
        let _ = self.clk.set_low();
    }

    fn command(&mut self, c: u8) {
        for i in 0..6 {
            self.bit(c >> i & 1 == 1);
        }
        Ets::delay_us(2); // TDLY
    }

    fn write_payload(&mut self, data: u16) {
        let v = ((data & 0x3FFF) as u32) << 1;
        for i in 0..16 {
            self.bit(v >> i & 1 == 1);
        }
        Ets::delay_us(2);
    }

    fn read_payload(&mut self) -> u16 {
        let _ = self.dat.set_high(); // release: the PIC drives DAT
        let mut v: u32 = 0;
        for i in 0..16 {
            let _ = self.clk.set_high();
            Ets::delay_us(HALF_US);
            if self.dat.is_high() {
                v |= 1 << i;
            }
            let _ = self.clk.set_low();
            Ets::delay_us(HALF_US);
        }
        Ets::delay_us(2);
        ((v >> 1) & 0x3FFF) as u16
    }

    fn inc(&mut self, n: usize) {
        for _ in 0..n {
            self.command(cmd::INC_ADDR);
        }
    }

    fn read_word(&mut self, c: u8) -> u16 {
        self.command(c);
        self.read_payload()
    }

    /// PC <- 0x8000 (user IDs, then device ID at 0x8006, config at 0x8007).
    fn goto_config(&mut self) {
        self.command(cmd::LOAD_CONFIG);
        self.write_payload(BLANK);
    }

    pub fn read_config_space(&mut self) -> (u16, [u16; 2]) {
        self.goto_config();
        self.inc(6);
        let id = self.read_word(cmd::READ_PROG);
        self.inc(1);
        let c1 = self.read_word(cmd::READ_PROG);
        self.inc(1);
        let c2 = self.read_word(cmd::READ_PROG);
        (id, [c1, c2])
    }

    /// The four user ID words (0x8000-0x8003).
    pub fn read_user_ids(&mut self) -> [u16; 4] {
        self.goto_config();
        let mut u = [0u16; 4];
        for w in u.iter_mut() {
            *w = self.read_word(cmd::READ_PROG);
            self.inc(1);
        }
        u
    }

    /// The first `n` words of program memory.
    pub fn read_prog(&mut self, n: usize) -> Vec<u16> {
        self.command(cmd::RESET_ADDR);
        (0..n)
            .map(|_| {
                let w = self.read_word(cmd::READ_PROG);
                self.inc(1);
                w
            })
            .collect()
    }

    /// The first `n` bytes of data EEPROM.
    pub fn read_eeprom(&mut self, n: usize) -> Vec<u8> {
        self.command(cmd::RESET_ADDR);
        (0..n.min(EEPROM_BYTES))
            .map(|_| {
                let b = (self.read_word(cmd::READ_DATA) & 0xFF) as u8;
                self.inc(1);
                b
            })
            .collect()
    }

    pub fn check_device(&mut self) -> anyhow::Result<u16> {
        let (id, _) = self.read_config_space();
        if id & DEVID_MASK != DEVID_PIC16F1938 {
            anyhow::bail!(
                "device ID 0x{id:04X} is not a PIC16F1938 (0x{DEVID_PIC16F1938:04X}); {}",
                if id == 0x3FFF || id == 0 { "no target answering - check 12 V, Vpp and the PROG header" } else { "wrong chip?" }
            );
        }
        Ok(id)
    }

    fn yield_cpu() {
        // let the idle task / Wi-Fi run during long bit-banged stretches
        sleep(Duration::from_millis(10));
    }

    pub fn program(&mut self, img: &Image, opt: &Options, progress: Progress) -> anyhow::Result<()> {
        progress("checking device", 0);
        let id = self.check_device()?;
        log::info!("PIC16F1938 found, rev {}", id & 0x1F);

        // erase: with PC in config space this clears program memory, user IDs and config
        progress("erasing", 2);
        self.goto_config();
        self.command(cmd::BULK_ERASE_PROG);
        sleep(T_ERASE);
        if opt.write_eeprom {
            self.command(cmd::BULK_ERASE_DATA);
            sleep(T_ERASE);
        }

        // kept for the error message if the user IDs don't verify below
        let erased_ids = self.read_user_ids();

        // program memory, one latch block at a time; blank blocks are skipped
        progress("writing flash", 5);
        let end = img.prog_end.div_ceil(LATCH_WORDS) * LATCH_WORDS;
        self.command(cmd::RESET_ADDR);
        for block in (0..end).step_by(LATCH_WORDS) {
            let words = &img.prog[block..block + LATCH_WORDS];
            if words.iter().all(|&w| w == BLANK) {
                self.inc(LATCH_WORDS);
                continue;
            }
            for (i, &w) in words.iter().enumerate() {
                self.command(cmd::LOAD_PROG);
                self.write_payload(w);
                if i == LATCH_WORDS - 1 {
                    self.command(cmd::BEGIN_INT);
                    sleep(T_PROG);
                }
                self.command(cmd::INC_ADDR);
            }
            if (block / LATCH_WORDS) % 16 == 15 {
                Self::yield_cpu();
                progress("writing flash", (5 + 45 * block / end) as u8);
            }
        }

        // data EEPROM (before config, in case the config enables CPD)
        if opt.write_eeprom {
            progress("writing EEPROM", 52);
            self.command(cmd::RESET_ADDR);
            for b in &img.eeprom {
                if let Some(b) = *b {
                    if b != 0xFF {
                        self.command(cmd::LOAD_DATA);
                        self.write_payload(b as u16);
                        self.command(cmd::BEGIN_INT);
                        sleep(T_PROG_CFG);
                    }
                }
                self.command(cmd::INC_ADDR);
            }
        }

        // verify program memory
        progress("verifying flash", 60);
        self.command(cmd::RESET_ADDR);
        let mut bad_reads = 0;
        for (addr, &want) in img.prog[..img.prog_end].iter().enumerate() {
            let got = self.read_word(cmd::READ_PROG);
            if got != want {
                let again: Vec<u16> = (0..REREADS).map(|_| self.read_word(cmd::READ_PROG)).collect();
                log::warn!("verify 0x{addr:04X}: want 0x{want:04X}, read 0x{got:04X}, then {again:04X?}");
                if again.iter().any(|&w| w != want) {
                    anyhow::bail!(
                        "verify failed at 0x{addr:04X}: wrote 0x{want:04X}, read 0x{got:04X}, then {again:04X?} ({bad_reads} bad reads before)"
                    );
                }
                bad_reads += 1; // a misread: the flash itself is right
            }
            self.command(cmd::INC_ADDR);
            if addr % 128 == 127 {
                Self::yield_cpu();
                progress("verifying flash", (60 + 30 * addr / img.prog_end) as u8);
            }
        }

        if bad_reads > 0 {
            log::warn!("{bad_reads} words needed a second read: the ICSP lines are marginal");
        }

        if opt.write_eeprom {
            progress("verifying EEPROM", 90);
            self.command(cmd::RESET_ADDR);
            for (addr, want) in img.eeprom.iter().enumerate().take(EEPROM_BYTES) {
                let got = (self.read_word(cmd::READ_DATA) & 0xFF) as u8;
                if let Some(want) = *want {
                    if got != want {
                        anyhow::bail!("EEPROM verify failed at 0x{addr:02X}: wrote 0x{want:02X}, read 0x{got:02X}");
                    }
                }
                self.command(cmd::INC_ADDR);
            }
        }

        // User IDs, one word at a time in config space. They only hold the
        // firmware fingerprint, so a mismatch is reported at the end instead
        // of leaving a good image without its config words.
        let mut id_error = None;
        if img.user_id.iter().any(|u| u.is_some()) {
            progress("writing user IDs", 93);
            self.goto_config();
            for uid in img.user_id {
                if let Some(w) = uid {
                    self.command(cmd::LOAD_PROG);
                    self.write_payload(w);
                    self.command(cmd::BEGIN_INT);
                    sleep(T_PROG_CFG);
                }
                self.command(cmd::INC_ADDR);
            }
            let got = self.read_user_ids();
            if img.user_id.iter().zip(got).any(|(want, got)| want.is_some_and(|w| w != got)) {
                id_error = Some(format!(
                    "wrote {:04X?}, read {got:04X?}, after erase {erased_ids:04X?}",
                    img.user_id.map(|u| u.unwrap_or(BLANK))
                ));
            }
        }

        // config words last: a bad config can lock us out of the rest
        progress("writing config", 95);
        self.goto_config();
        self.inc(7);
        for c in img.config {
            self.command(cmd::LOAD_PROG);
            self.write_payload(c.unwrap_or(BLANK));
            self.command(cmd::BEGIN_INT);
            sleep(T_PROG_CFG);
            self.command(cmd::INC_ADDR);
        }
        let (_, got) = self.read_config_space();
        for i in 0..2 {
            let want = img.config[i].unwrap_or(BLANK);
            if (got[i] ^ want) & CONFIG_MASK[i] != 0 {
                anyhow::bail!("CONFIG{} verify failed: wrote 0x{want:04X}, read 0x{:04X}", i + 1, got[i]);
            }
        }
        if let Some(e) = id_error {
            anyhow::bail!("firmware and config verified, but the user IDs did not: {e}");
        }
        progress("done", 100);
        Ok(())
    }
}

impl Drop for Icsp<'_> {
    /// Leave program mode and let the PIC boot the new firmware.
    fn drop(&mut self) {
        let _ = self.ctl.vpp_en.set_low();
        let _ = self.dat.set_high();
        let _ = self.clk.set_high();
        sleep(Duration::from_millis(2)); // Vpp falls
        let _ = self.ctl.mclr_rst.set_high();
        sleep(Duration::from_millis(20));
        let _ = self.ctl.mclr_rst.set_low();
        let _ = self.ctl.oled_iso.set_low();
    }
}
