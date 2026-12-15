//! Compares what the ESP32 draws on the tuner's OLED with the old code
//! (font from pic/src/font5x8.h, set-up copied from the PIC firmware) and
//! the new code (esp32/src/oled_core.rs, our own font and set-up).
//!
//! Both I2C byte streams go through a small SSD1306 model, and each display
//! type is written as a PNG: old on the left, new on the right, 4x scale.
//!
//!   cargo run -- <output folder>
//!
//! Run from tools/oled_compare. Exit code 1 if the controller set-up or the
//! text layout (which pixels rows/columns are used) differs.

#[path = "../../../esp32/src/oled_core.rs"]
mod oled_core;

use oled_core::DisplaySettings;
use std::path::Path;

// ------------------------------------------------------------ old code

/// The previous esp32/src/oled.rs, minus the I2C calls.
mod old {
    use super::DisplaySettings;

    pub fn from_eeprom(e: &[u8]) -> Option<DisplaySettings> {
        let get = |i: usize| e.get(i).copied().unwrap_or(0xFF);
        if get(1) == 0xFF {
            return Some(DisplaySettings { addr: 0x78, disp_type: 2, shift_line: 0, oled_shift: 0 });
        }
        let t = get(1);
        if !(2..=5).contains(&t) {
            return None;
        }
        let fix = |v: u8| if v == 0xFF { 0 } else { v };
        Some(DisplaySettings { addr: get(0), disp_type: t, shift_line: fix(get(7)), oled_shift: fix(get(8)) })
    }

    pub fn font() -> Vec<u8> {
        let src = std::fs::read_to_string("../../pic/src/font5x8.h").expect("pic/src/font5x8.h");
        src.lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .flat_map(|l| l.split(','))
            .filter_map(|t| t.trim().strip_prefix("0x").and_then(|h| u8::from_str_radix(h, 16).ok()))
            .collect()
    }

    pub fn transactions(d: &DisplaySettings, lines: &[&str]) -> Vec<Vec<u8>> {
        let t = d.disp_type;
        let mut cmds: Vec<u8> = vec![0x00, 0xAE, 0xD5, 0x80];
        if t <= 3 {
            let offset = if t == 2 { d.shift_line } else { 31u8.wrapping_add(d.shift_line) };
            cmds.extend_from_slice(&[0xA8, 0x3F, 0xD3, offset, 0x40, 0x8D, 0x14, 0x81, 180, 0xD9, 0x22]);
            cmds.extend_from_slice(&[0x20, 0x02, 0x21, 0, 127, 0x2E]);
            cmds.extend_from_slice(if t == 2 { &[0xA0, 0xC0] } else { &[0xA1, 0xC8] });
            cmds.extend_from_slice(&[0xDA, 0x02, 0xDB, 0x40]);
        } else {
            cmds.extend_from_slice(&[0xA8, 63, 0xD3, d.shift_line, 0x40, 0x8D, 0x14, 0x81, 255, 0xD9, 0xF1]);
            cmds.extend_from_slice(&[0x20, 0x02, 0x21, 0, 127, 0x2E]);
            cmds.extend_from_slice(if t == 4 { &[0xA0, 0xC0] } else { &[0xA1, 0xC8] });
            cmds.extend_from_slice(&[0xDA, 0x12, 0xDB, 0x40]);
        }
        cmds.extend_from_slice(&[0xA4, 0xA6]);
        let mut out = vec![cmds];
        let font = font();
        let pages = if t <= 3 { 4 } else { 8 };
        for page in 0..pages {
            let mut row = vec![0u8; 129];
            row[0] = 0x40;
            if let Some(text) = lines.get(page as usize) {
                for (i, ch) in text.bytes().take(21).enumerate() {
                    let g = if (b' '..=0x7F).contains(&ch) { (ch - b' ') as usize } else { (b'?' - b' ') as usize };
                    for col in 0..5 {
                        row[1 + i * 6 + col] = font.get(g * 5 + col).copied().unwrap_or(0);
                    }
                }
            }
            let col = d.oled_shift;
            out.push(vec![0x00, 0xB0 + page, col & 0x0F, 0x10 | (col >> 4)]);
            out.push(row);
        }
        out.push(vec![0x80, 0xAF]);
        out
    }
}

// ------------------------------------------------------------ SSD1306 model

/// Enough of an SSD1306/SH1106 to see where pixels land on the glass.
struct Oled {
    ram: [[u8; 132]; 8],
    page: usize,
    col: usize,
    mux: usize,
    offset: usize,
    start: usize,
    seg_remap: bool,
    com_down: bool,
    com_alt: bool,
    on: bool,
}

impl Oled {
    fn new() -> Self {
        Oled { ram: [[0; 132]; 8], page: 0, col: 0, mux: 63, offset: 0, start: 0, seg_remap: false, com_down: false, com_alt: true, on: false }
    }

    fn transaction(&mut self, t: &[u8]) {
        let (ctrl, rest) = t.split_first().expect("empty write");
        if ctrl & 0x40 != 0 {
            for &b in rest {
                if self.col < 132 {
                    self.ram[self.page][self.col] = b;
                }
                self.col += 1; // page mode: no wrap
            }
        } else {
            self.commands(rest);
        }
    }

    fn commands(&mut self, c: &[u8]) {
        let mut i = 0;
        while i < c.len() {
            let op = c[i];
            let arg = |n: usize| c.get(i + n).copied().unwrap_or(0) as usize;
            i += match op {
                0xAE => { self.on = false; 1 }
                0xAF => { self.on = true; 1 }
                0xA8 => { self.mux = arg(1) & 0x3F; 2 }
                0xD3 => { self.offset = arg(1) & 0x3F; 2 }
                0x40..=0x7F => { self.start = (op & 0x3F) as usize; 1 }
                0xA0 | 0xA1 => { self.seg_remap = op == 0xA1; 1 }
                0xC0 | 0xC8 => { self.com_down = op == 0xC8; 1 }
                0xDA => { self.com_alt = arg(1) & 0x10 != 0; 2 }
                0xB0..=0xB7 => { self.page = (op & 7) as usize; 1 }
                0x00..=0x0F => { self.col = (self.col & 0xF0) | (op & 0x0F) as usize; 1 }
                0x10..=0x1F => { self.col = (self.col & 0x0F) | (((op & 0x0F) as usize) << 4); 1 }
                0x21 => 3,
                0xD5 | 0x8D | 0x81 | 0xD9 | 0x20 | 0xDB => 2,
                0xA4..=0xA7 | 0x2E => 1,
                other => panic!("model doesn't know command {other:#04X}"),
            };
        }
    }

    /// Pixel at glass row y (0 = top as mounted) and column x, for a
    /// 128-column glass that starts at RAM column `col0`.
    ///
    /// COM output k drives glass row k when the COM wiring option matches
    /// the glass (sequential for 32-row, alternate for 64-row). Row k shows
    /// display line (k + offset) counted from the scan's end, plus the start line.
    fn pixel(&self, y: usize, x: usize, col0: usize) -> bool {
        let line = if self.com_down { self.mux - y } else { y };
        let ram_row = (line + self.offset + self.start) % 64;
        let ram_col = if self.seg_remap { 127 - x } else { x } + col0;
        self.on && ram_col < 132 && self.ram[ram_row / 8][ram_col] & (1 << (ram_row % 8)) != 0
    }

    fn glass(&self, rows: usize, col0: usize) -> Vec<Vec<bool>> {
        (0..rows).map(|y| (0..128).map(|x| self.pixel(y, x, col0)).collect()).collect()
    }
}

fn render(tx: &[Vec<u8>], d: &DisplaySettings) -> Vec<Vec<bool>> {
    let mut o = Oled::new();
    for t in tx {
        o.transaction(t);
    }
    let g = o.glass(if d.tall() { 64 } else { 32 }, d.oled_shift as usize);
    // Types 3 and 5 are mounted upside down: turn the glass to show what the user sees.
    if d.upside_down() {
        g.into_iter().rev().map(|r| r.into_iter().rev().collect()).collect()
    } else {
        g
    }
}

// ------------------------------------------------------------ PNG (stored, no compression)

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn write_png(path: &Path, w: usize, h: usize, rgb: &[u8]) {
    let mut raw = Vec::with_capacity(h * (w * 3 + 1));
    for y in 0..h {
        raw.push(0);
        raw.extend_from_slice(&rgb[y * w * 3..(y + 1) * w * 3]);
    }
    let mut z = vec![0x78, 0x01];
    for (i, chunk) in raw.chunks(65535).enumerate() {
        let last = (i + 1) * 65535 >= raw.len();
        z.push(last as u8);
        let n = chunk.len() as u16;
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |kind: &[u8], data: &[u8]| {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = kind.to_vec();
        c.extend_from_slice(data);
        png.extend_from_slice(&c);
        png.extend_from_slice(&crc32(&c).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    std::fs::write(path, png).expect("write png");
}

/// Old and new glass side by side, 4x, with a gap; lit pixels in OLED blue-white.
fn side_by_side(old: &[Vec<bool>], new: &[Vec<bool>], path: &Path) {
    const S: usize = 4;
    const GAP: usize = 24;
    let (rows, cols) = (old.len(), 128);
    let (w, h) = (2 * cols * S + GAP + 2 * S * 2, rows * S + 2 * S * 2);
    let mut rgb = vec![40u8; w * h * 3];
    for (i, img) in [old, new].iter().enumerate() {
        let x0 = 2 * S + i * (cols * S + GAP);
        for y in 0..rows {
            for x in 0..cols {
                let c: [u8; 3] = if img[y][x] { [200, 230, 255] } else { [8, 8, 16] };
                for dy in 0..S {
                    for dx in 0..S {
                        let p = ((2 * S + y * S + dy) * w + x0 + x * S + dx) * 3;
                        rgb[p..p + 3].copy_from_slice(&c);
                    }
                }
            }
        }
    }
    write_png(path, w, h, &rgb);
}

/// Rows and columns that have any lit pixel: the layout, independent of glyph shapes.
fn footprint(img: &[Vec<bool>]) -> (Vec<usize>, Vec<usize>) {
    let rows = (0..img.len()).filter(|&y| img[y].iter().any(|&p| p)).collect();
    let cells = (0..128 / 6).filter(|&c| img.iter().any(|r| r[c * 6..c * 6 + 5].iter().any(|&p| p))).collect();
    (rows, cells)
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "out".into());
    let out = Path::new(&out);
    std::fs::create_dir_all(out).expect("output folder");

    let hint = ["PIC is blank.", "Upload its .hex at", "http://192.168.1.253/", "(WiFi: ATU-100)"];
    let charset: Vec<String> = (32u8..127).map(|c| c as char).collect::<String>().as_bytes().chunks(21).map(|c| String::from_utf8_lossy(c).into_owned()).collect();
    let charset: Vec<&str> = charset.iter().map(|s| s.as_str()).collect();

    let mut ok = true;
    let cases: Vec<(String, DisplaySettings, Vec<&str>)> = vec![
        ("type2_128x32".into(), DisplaySettings { addr: 0x78, disp_type: 2, shift_line: 0, oled_shift: 0 }, hint.to_vec()),
        ("type3_128x32_flipped".into(), DisplaySettings { addr: 0x78, disp_type: 3, shift_line: 0, oled_shift: 0 }, hint.to_vec()),
        ("type4_128x64".into(), DisplaySettings { addr: 0x78, disp_type: 4, shift_line: 0, oled_shift: 0 }, hint.to_vec()),
        ("type5_128x64_flipped_sh1106".into(), DisplaySettings { addr: 0x78, disp_type: 5, shift_line: 0, oled_shift: 2 }, hint.to_vec()),
        ("type2_shifted_rows3".into(), DisplaySettings { addr: 0x78, disp_type: 2, shift_line: 3, oled_shift: 0 }, hint.to_vec()),
        ("charset_type4".into(), DisplaySettings { addr: 0x78, disp_type: 4, shift_line: 0, oled_shift: 0 }, charset.clone()),
    ];

    println!("{:<30} {:>10} {:>10} {:>12} {:>10}", "case", "set-up", "layout", "px differ", "lit o/n");
    for (name, d, lines) in &cases {
        let (to, tn) = (old::transactions(d, lines), oled_core::transactions(d, lines));
        let setup_same = to[0] == tn[0] && to.last() == tn.last() && to.len() == tn.len()
            && to.iter().zip(&tn).skip(1).step_by(2).all(|(a, b)| a == b); // page/column commands
        let (io, inn) = (render(&to, d), render(&tn, d));
        let (fo, fnew) = (footprint(&io), footprint(&inn));
        // Old font puts '!'-style glyphs in the same 7 rows and 5 columns per cell.
        let layout_same = fo.1 == fnew.1 && fnew.0.iter().all(|r| fo.0.contains(r) || fo.0.iter().any(|o| o / 8 == r / 8));
        let differ: usize = io.iter().flatten().zip(inn.iter().flatten()).filter(|(a, b)| a != b).count();
        let lit = |img: &Vec<Vec<bool>>| img.iter().flatten().filter(|&&p| p).count();
        println!(
            "{:<30} {:>10} {:>10} {:>12} {:>5}/{:<5}",
            name,
            if setup_same { "same" } else { "DIFFERENT" },
            if layout_same { "same" } else { "DIFFERENT" },
            differ,
            lit(&io),
            lit(&inn)
        );
        ok &= setup_same && layout_same;
        side_by_side(&io, &inn, &out.join(format!("{name}.png")));
    }
    // EEPROM decoding: every display type and blank/set shift cells.
    let mut eeprom_ok = true;
    for t in 0..=255u8 {
        for (a, s7, s8) in [(0x78u8, 0xFFu8, 0xFFu8), (0x7A, 3, 2), (0xFF, 0, 0)] {
            let mut e = [0xFFu8; 16];
            e[0] = a;
            e[1] = t;
            e[7] = s7;
            e[8] = s8;
            eeprom_ok &= old::from_eeprom(&e) == DisplaySettings::from_eeprom(&e);
        }
    }
    println!("EEPROM decoding (768 cases): {}", if eeprom_ok { "same" } else { "DIFFERENT" });
    ok &= eeprom_ok;
    println!("images in {}", out.display());
    std::process::exit(if ok { 0 } else { 1 });
}
