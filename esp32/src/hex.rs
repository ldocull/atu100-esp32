//! Intel HEX (as written by XC8) -> PIC16F1938 memory image.
//!
//! XC8 hex addresses are byte addresses, two bytes per 14-bit word,
//! little endian:
//!   program memory   words 0x0000-0x3FFF  (hex 0x00000-0x07FFF)
//!   user IDs         words 0x8000-0x8003  (hex 0x10000-0x10007)
//!   config words     words 0x8007-0x8008  (hex 0x1000E-0x10011)
//!   data EEPROM      words 0xF000-0xF0FF  (hex 0x1E000-0x1E1FF, low byte used)

pub const PROG_WORDS: usize = 0x4000;
pub const EEPROM_BYTES: usize = 256;
pub const BLANK: u16 = 0x3FFF;

pub struct Image {
    pub prog: Vec<u16>,
    /// one past the highest program word present in the file
    pub prog_end: usize,
    pub user_id: [Option<u16>; 4],
    pub config: [Option<u16>; 2],
    pub eeprom: Vec<Option<u8>>,
}

impl Image {
    pub fn parse(text: &str) -> Result<Image, String> {
        let mut img = Image {
            prog: vec![BLANK; PROG_WORDS],
            prog_end: 0,
            user_id: [None; 4],
            config: [None; 2],
            eeprom: vec![None; EEPROM_BYTES],
        };
        let mut base: u32 = 0;
        let mut saw_eof = false;

        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let lineno = n + 1;
            let rec = line
                .strip_prefix(':')
                .ok_or_else(|| format!("line {lineno}: missing ':'"))?;
            if rec.len() < 10 || rec.len() % 2 != 0 {
                return Err(format!("line {lineno}: bad length"));
            }
            let raw: Vec<u8> = (0..rec.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&rec[i..i + 2], 16))
                .collect::<Result<_, _>>()
                .map_err(|_| format!("line {lineno}: not hex"))?;
            if raw.iter().fold(0u8, |a, &b| a.wrapping_add(b)) != 0 {
                return Err(format!("line {lineno}: checksum error"));
            }
            let len = raw[0] as usize;
            if raw.len() != len + 5 {
                return Err(format!("line {lineno}: length mismatch"));
            }
            let addr = u16::from_be_bytes([raw[1], raw[2]]) as u32;
            let data = &raw[4..4 + len];
            match raw[3] {
                0x00 => {
                    for (i, &b) in data.iter().enumerate() {
                        img.put(base + addr + i as u32, b)?;
                    }
                }
                0x01 => {
                    saw_eof = true;
                    break;
                }
                0x02 if len == 2 => base = (u16::from_be_bytes([data[0], data[1]]) as u32) << 4,
                0x04 if len == 2 => base = (u16::from_be_bytes([data[0], data[1]]) as u32) << 16,
                0x03 | 0x05 => {}
                t => return Err(format!("line {lineno}: unsupported record type {t:02X}")),
            }
        }
        if !saw_eof {
            return Err("no end-of-file record (truncated upload?)".into());
        }

        if img.prog_end == 0 {
            return Err("no program memory data in the file".into());
        }
        if img.config.iter().any(|c| c.is_none()) {
            return Err("config words 0x8007/0x8008 missing from the file".into());
        }
        Ok(img)
    }

    /// Store one hex byte. A word's two bytes may come from different records,
    /// so each half is merged into the (blank-initialised) word.
    fn put(&mut self, baddr: u32, b: u8) -> Result<(), String> {
        let word = (baddr / 2) as usize;
        let hi = baddr & 1 == 1;
        let set = |w: &mut u16| {
            *w = if hi { (*w & 0x00FF) | ((b as u16) << 8) } else { (*w & 0xFF00) | b as u16 } & 0x3FFF;
        };
        match word {
            0..=0x3FFF => {
                set(&mut self.prog[word]);
                self.prog_end = self.prog_end.max(word + 1);
            }
            0x8000..=0x8003 => set(self.user_id[word - 0x8000].get_or_insert(BLANK)),
            0x8007..=0x8008 => set(self.config[word - 0x8007].get_or_insert(BLANK)),
            0xF000..=0xF0FF => {
                if !hi {
                    self.eeprom[word - 0xF000] = Some(b);
                }
            }
            _ => return Err(format!("address 0x{baddr:05X} (word 0x{word:04X}) is outside the PIC16F1938")),
        }
        Ok(())
    }

    pub fn has_eeprom(&self) -> bool {
        self.eeprom.iter().any(|b| b.is_some())
    }
}
