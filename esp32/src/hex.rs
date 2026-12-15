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
    fn blank() -> Image {
        Image {
            prog: vec![BLANK; PROG_WORDS],
            prog_end: 0,
            user_id: [None; 4],
            config: [None; 2],
            eeprom: vec![None; EEPROM_BYTES],
        }
    }

    pub fn parse(text: &str) -> Result<Image, String> {
        let mut p = Parser::new();
        for line in text.lines() {
            if p.line(line)? {
                break;
            }
        }
        p.finish()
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

    /// Firmware fingerprint: FNV-1a over program memory and config words
    /// (not user IDs, which carry the fingerprint, and not EEPROM, which
    /// holds settings rather than code). 56 bits, so it fits the user IDs.
    pub fn fingerprint(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |w: u16| {
            for b in w.to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for &w in &self.prog[..self.prog_end] {
            eat(w);
        }
        for c in self.config {
            eat(c.unwrap_or(BLANK));
        }
        (h ^ (h >> 56)) & FP_MASK
    }

    /// Put the fingerprint in the user ID words, so the programmed chip
    /// can be recognised later.
    pub fn stamp(&mut self) {
        self.user_id = fp_to_user_ids(self.fingerprint()).map(Some);
    }

    /// Compact binary form for the ESP32's flash (see `from_bytes`).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(8 + 2 * self.prog_end + 12 + 2 * EEPROM_BYTES);
        v.extend_from_slice(IMG_MAGIC);
        v.extend_from_slice(&(self.prog_end as u32).to_le_bytes());
        for &w in &self.prog[..self.prog_end] {
            v.extend_from_slice(&w.to_le_bytes());
        }
        for u in self.user_id.iter().chain(self.config.iter()) {
            v.extend_from_slice(&u.unwrap_or(NONE16).to_le_bytes());
        }
        for e in &self.eeprom {
            v.extend_from_slice(&e.map(|b| b as u16).unwrap_or(NONE16).to_le_bytes());
        }
        v
    }

    pub fn from_bytes(b: &[u8]) -> Result<Image, String> {
        if b.len() < 8 || &b[..4] != IMG_MAGIC {
            return Err("stored image: bad header".into());
        }
        let prog_end = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
        if prog_end == 0 || prog_end > PROG_WORDS || b.len() != 8 + 2 * prog_end + 12 + 2 * EEPROM_BYTES {
            return Err("stored image: bad length".into());
        }
        let mut words = b[8..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
        let mut prog = vec![BLANK; PROG_WORDS];
        for w in prog.iter_mut().take(prog_end) {
            *w = words.next().unwrap() & 0x3FFF;
        }
        let mut opt = || words.next().filter(|&w| w != NONE16);
        let user_id = [opt(), opt(), opt(), opt()];
        let config = [opt(), opt()];
        let eeprom = (0..EEPROM_BYTES).map(|_| opt().map(|w| w as u8)).collect();
        Ok(Image { prog, prog_end, user_id, config, eeprom })
    }
}

const IMG_MAGIC: &[u8; 4] = b"PIC1";
const NONE16: u16 = 0xFFFF;
pub const FP_MASK: u64 = (1 << 56) - 1;

/// Line-by-line hex parser, so an upload need not be held in memory.
pub struct Parser {
    img: Image,
    base: u32,
    saw_eof: bool,
    lineno: usize,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Self {
        Parser { img: Image::blank(), base: 0, saw_eof: false, lineno: 0 }
    }

    /// Feed one line. Returns true once the end-of-file record is seen.
    pub fn line(&mut self, line: &str) -> Result<bool, String> {
        self.lineno += 1;
        let lineno = self.lineno;
        if self.saw_eof {
            return Ok(true);
        }
        let line = line.trim();
        if line.is_empty() {
            return Ok(false);
        }
        let rec = line.strip_prefix(':').ok_or_else(|| format!("line {lineno}: missing ':'"))?;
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
                    self.img.put(self.base + addr + i as u32, b)?;
                }
            }
            0x01 => self.saw_eof = true,
            0x02 if len == 2 => self.base = (u16::from_be_bytes([data[0], data[1]]) as u32) << 4,
            0x04 if len == 2 => self.base = (u16::from_be_bytes([data[0], data[1]]) as u32) << 16,
            0x03 | 0x05 => {}
            t => return Err(format!("line {lineno}: unsupported record type {t:02X}")),
        }
        Ok(self.saw_eof)
    }

    pub fn finish(self) -> Result<Image, String> {
        if !self.saw_eof {
            return Err("no end-of-file record (truncated upload?)".into());
        }
        let img = self.img;
        if img.prog_end == 0 {
            return Err("no program memory data in the file".into());
        }
        if img.config.iter().any(|c| c.is_none()) {
            return Err("config words 0x8007/0x8008 missing from the file".into());
        }
        Ok(img)
    }
}

/// 56-bit fingerprint -> four 14-bit user ID words.
pub fn fp_to_user_ids(fp: u64) -> [u16; 4] {
    [0, 1, 2, 3].map(|i| ((fp >> (14 * i)) & 0x3FFF) as u16)
}

pub fn user_ids_to_fp(u: [u16; 4]) -> u64 {
    u.iter().enumerate().fold(0, |a, (i, &w)| a | ((w as u64 & 0x3FFF) << (14 * i)))
}
