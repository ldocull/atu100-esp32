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

use esp_idf_svc::sys::esp_timer_get_time;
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
const T_PROG_US: u32 = 6_000; // TPINT 2.5 ms typical, 5 ms max
const T_PROG_CFG_US: u32 = 7_000; // TPINT config / data, 5 ms max
const T_ERASE_US: u32 = 12_000; // TERAB 5 ms
/// Whole erase / write / verify passes before giving up.
const FLASH_PASSES: usize = 2;

/// Busy-wait for at least `us` microseconds. If a wait ends early the PIC is
/// still busy, ignores the next command, and every later word lands one
/// address off. The usual delays can end early here: `Ets::delay_us` counts a
/// per-core cycle counter, so it breaks when the scheduler moves this
/// (unpinned) task to the other core, and a `sleep` of one 10 ms tick may
/// last anywhere from 0 to 10 ms. esp_timer is shared by both cores.
pub fn wait_us(us: u32) {
    let start = unsafe { esp_timer_get_time() };
    while unsafe { esp_timer_get_time() } - start <= us as i64 {}
}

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

#[derive(Default)]
pub struct Options {
    /// Also write the data EEPROM from the hex file (overwrites saved settings).
    pub write_eeprom: bool,
    /// EEPROM cells 0 and 1 to use instead of the hex file's, which are for a
    /// 1602 LCD: the display's I2C address and type. main.rs fills them in.
    pub display: [u8; 2],
}

/// What happened to the settings in the PIC's data EEPROM.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Settings {
    Kept,
    /// There were none, so the hex file's defaults were written.
    Filled,
    /// Replaced, as asked for with `write_eeprom`.
    Replaced,
    /// There are none, and the hex file has none either.
    Missing,
}

/// EEPROM cell with the display type (0-5). FF means the settings were never
/// written, or were erased; it is written last so that an interrupted write
/// is noticed too.
const TYPE_CELL: usize = 1;
/// CONFIG1 bits CP and CPD, 0 = program memory / data EEPROM protected.
const CP_BITS: u16 = 0x0180;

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
        let mut p = Icsp { dat, clk, ctl };
        p.raise_vpp()?;
        Ok(p)
    }

    fn raise_vpp(&mut self) -> anyhow::Result<()> {
        self.ctl.mclr_rst.set_high()?; // hold the PIC in reset
        wait_us(20_000);
        self.ctl.mclr_rst.set_low()?; // release, then raise MCLR to Vpp within microseconds
        self.ctl.vpp_en.set_high()?;
        wait_us(5_000); // TENTH 250 us, plus Vpp rise
        Ok(())
    }

    /// Leave program mode and enter it again, so that the PIC reads its
    /// config words afresh.
    fn reenter(&mut self) -> anyhow::Result<()> {
        self.dat.set_low()?;
        self.clk.set_low()?;
        self.ctl.vpp_en.set_low()?;
        wait_us(2_000); // Vpp falls before MCLR_RST may come on
        self.raise_vpp()
    }

    fn bit(&mut self, one: bool) {
        let _ = if one { self.dat.set_high() } else { self.dat.set_low() };
        wait_us(HALF_US);
        let _ = self.clk.set_high();
        wait_us(HALF_US);
        let _ = self.clk.set_low();
    }

    fn command(&mut self, c: u8) {
        for i in 0..6 {
            self.bit(c >> i & 1 == 1);
        }
        wait_us(2); // TDLY
    }

    fn write_payload(&mut self, data: u16) {
        let v = ((data & 0x3FFF) as u32) << 1;
        for i in 0..16 {
            self.bit(v >> i & 1 == 1);
        }
        wait_us(2);
    }

    fn read_payload(&mut self) -> u16 {
        let _ = self.dat.set_high(); // release: the PIC drives DAT
        let mut v: u32 = 0;
        for i in 0..16 {
            let _ = self.clk.set_high();
            wait_us(HALF_US);
            if self.dat.is_high() {
                v |= 1 << i;
            }
            let _ = self.clk.set_low();
            wait_us(HALF_US);
        }
        wait_us(2);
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

    /// One pass: erase, write and verify program memory. Returns the user IDs
    /// as read after the erase, for the error message if they don't verify.
    fn write_flash(&mut self, img: &Image, opt: &Options, progress: &mut dyn FnMut(&str, u8)) -> anyhow::Result<[u16; 4]> {
        let locked = self.read_config_space().1[0] & CP_BITS != CP_BITS;
        // erase: with PC in config space this clears program memory, user IDs and config
        progress("erasing", 2);
        self.goto_config();
        self.command(cmd::BULK_ERASE_PROG);
        wait_us(T_ERASE_US);
        if opt.write_eeprom {
            self.command(cmd::BULK_ERASE_DATA);
            wait_us(T_ERASE_US);
        }
        if locked {
            // the erase cleared the lock; it takes effect on the next entry
            log::info!("the PIC was read-protected");
            self.reenter()?;
        }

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
                    wait_us(T_PROG_US);
                }
                self.command(cmd::INC_ADDR);
            }
            if (block / LATCH_WORDS) % 16 == 15 {
                Self::yield_cpu();
                progress("writing flash", (5 + 45 * block / end) as u8);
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
                    self.log_mismatch(img, addr);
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
        Ok(erased_ids)
    }

    /// Log what sits around a word that failed to verify, and whether it
    /// matches the image a few addresses away (a lost or extra address step).
    fn log_mismatch(&mut self, img: &Image, addr: usize) {
        const N: usize = 16;
        let base = addr & !(LATCH_WORDS - 1);
        let n = N.min(img.prog.len() - base);
        self.command(cmd::RESET_ADDR);
        self.inc(base);
        let got: Vec<u16> = (0..n)
            .map(|_| {
                let w = self.read_word(cmd::READ_PROG);
                self.inc(1);
                w
            })
            .collect();
        log::warn!("0x{base:04X} want {:04X?}", &img.prog[base..base + n]);
        log::warn!("0x{base:04X} read {got:04X?}");
        for shift in -16i32..=16 {
            let from = base as i32 + shift;
            if shift == 0 || from < 0 || from as usize + n > img.prog.len() {
                continue;
            }
            let same = got.iter().zip(&img.prog[from as usize..]).filter(|(a, b)| a == b).count();
            if same * 4 >= n * 3 {
                log::warn!("{same} of {n} words match the image {shift:+} addresses away");
            }
        }
    }

    /// Write the hex file's data EEPROM, with `display` in cells 0 and 1, to
    /// an erased EEPROM and verify it.
    fn write_settings(&mut self, img: &Image, display: [u8; 2], progress: &mut dyn FnMut(&str, u8)) -> anyhow::Result<()> {
        progress("writing EEPROM", 91);
        let mut cells = img.eeprom.clone();
        for (cell, v) in cells.iter_mut().zip(display) {
            *cell = Some(v);
        }
        self.command(cmd::RESET_ADDR);
        for (addr, b) in cells.iter().enumerate() {
            if addr != TYPE_CELL {
                self.write_cell(*b);
            }
            self.command(cmd::INC_ADDR);
        }
        self.command(cmd::RESET_ADDR);
        self.inc(TYPE_CELL);
        self.write_cell(cells[TYPE_CELL]);

        progress("verifying EEPROM", 92);
        self.command(cmd::RESET_ADDR);
        for (addr, want) in cells.iter().enumerate() {
            let got = (self.read_word(cmd::READ_DATA) & 0xFF) as u8;
            if let Some(want) = *want {
                if got != want {
                    anyhow::bail!("EEPROM verify failed at 0x{addr:02X}: wrote 0x{want:02X}, read 0x{got:02X}");
                }
            }
            self.command(cmd::INC_ADDR);
        }
        Ok(())
    }

    /// Write the EEPROM cell at the current address, if there is anything to write.
    fn write_cell(&mut self, b: Option<u8>) {
        if let Some(b) = b.filter(|&b| b != 0xFF) {
            self.command(cmd::LOAD_DATA);
            self.write_payload(b as u16);
            self.command(cmd::BEGIN_INT);
            wait_us(T_PROG_CFG_US);
        }
    }

    pub fn program(&mut self, img: &Image, opt: &Options, progress: Progress) -> anyhow::Result<Settings> {
        progress("checking device", 0);
        let id = self.check_device()?;
        log::info!("PIC16F1938 found, rev {}", id & 0x1F);

        // A write that goes wrong can only be repaired by a fresh erase.
        let mut pass = 1;
        let erased_ids = loop {
            match self.write_flash(img, opt, progress) {
                Ok(ids) => break ids,
                Err(e) if pass < FLASH_PASSES => {
                    log::warn!("pass {pass}: {e}; erasing and writing again");
                    pass += 1;
                }
                Err(e) => return Err(e),
            }
        };

        // Data EEPROM (before config, in case the config enables CPD). Looked
        // at only now: on a protected chip it can't be read before the erase,
        // and the erase may have cleared it.
        let settings = if opt.write_eeprom {
            Settings::Replaced
        } else if self.read_eeprom(TYPE_CELL + 1)[TYPE_CELL] != 0xFF {
            Settings::Kept
        } else if img.has_eeprom() {
            // an interrupted write may have left some cells
            self.command(cmd::BULK_ERASE_DATA);
            wait_us(T_ERASE_US);
            Settings::Filled
        } else {
            Settings::Missing
        };
        if matches!(settings, Settings::Replaced | Settings::Filled) {
            self.write_settings(img, opt.display, progress)?;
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
                    wait_us(T_PROG_CFG_US);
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
            wait_us(T_PROG_CFG_US);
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
        Ok(settings)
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
