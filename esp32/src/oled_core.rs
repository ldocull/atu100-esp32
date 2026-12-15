//! OLED screen contents and controller set-up, without any I/O, so it can
//! be tested on a PC (see pc-tests/oled_compare). oled.rs sends the result.
//!
//! The font and code here are this project's own. The controller register
//! values follow from the panels themselves (SSD1306 / SH1106 datasheets and
//! how the tuner's display types are wired and mounted), so they have to
//! match what the tuner firmware uses for the same display type.

/// Display settings from the PIC's EEPROM (cells 0, 1, 7 and 8).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplaySettings {
    /// 8-bit I2C write address (0x78 or 0x7A)
    pub addr: u8,
    /// 2 and 3: 128x32 OLED; 4 and 5: 128x64 OLED (3 and 5 are mounted upside down)
    pub disp_type: u8,
    /// Vertical shift in rows (EEPROM 7)
    pub shift_line: u8,
    /// Horizontal shift in columns (EEPROM 8; 2 for SH1106 1.3" panels)
    pub oled_shift: u8,
}

impl DisplaySettings {
    /// From the first 9 EEPROM bytes. A blank EEPROM means the tuner
    /// firmware's default, a 128x32 OLED at 0x78. LED and LCD types give None.
    pub fn from_eeprom(e: &[u8]) -> Option<Self> {
        let cell = |i: usize| e.get(i).copied().unwrap_or(0xFF);
        let or_zero = |v: u8| if v == 0xFF { 0 } else { v };
        match cell(1) {
            0xFF => Some(Self { addr: 0x78, disp_type: 2, shift_line: 0, oled_shift: 0 }),
            t @ 2..=5 => Some(Self { addr: cell(0), disp_type: t, shift_line: or_zero(cell(7)), oled_shift: or_zero(cell(8)) }),
            _ => None,
        }
    }

    pub fn tall(&self) -> bool {
        self.disp_type >= 4
    }

    pub fn upside_down(&self) -> bool {
        self.disp_type == 3 || self.disp_type == 5
    }

    /// 8-pixel text rows on the panel.
    pub fn pages(&self) -> u8 {
        if self.tall() {
            8
        } else {
            4
        }
    }
}

/// Characters per text row: 6-pixel cells across 128 columns.
pub const COLS: usize = 21;

/// What one panel family needs from the controller.
struct Panel {
    /// Rows the controller multiplexes, minus 1 (both panel sizes are run with all 64).
    mux: u8,
    /// COM pin wiring: 0x02 sequential (32-row glass), 0x12 alternate (64-row glass).
    com_pins: u8,
    contrast: u8,
    /// Pre-charge phases (phase 2 << 4 | phase 1)
    precharge: u8,
    /// Extra row offset when the 32-row panel is turned upside down.
    flip_row_offset: u8,
}

const PANEL_32: Panel = Panel { mux: 63, com_pins: 0x02, contrast: 180, precharge: 0x22, flip_row_offset: 31 };
const PANEL_64: Panel = Panel { mux: 63, com_pins: 0x12, contrast: 255, precharge: 0xF1, flip_row_offset: 0 };

// SSD1306 command bytes, named.
const DISPLAY_OFF: u8 = 0xAE;
const DISPLAY_ON: u8 = 0xAF;
const CLOCK_DIV: u8 = 0xD5;
const MUX_RATIO: u8 = 0xA8;
const DISPLAY_OFFSET: u8 = 0xD3;
const START_LINE_0: u8 = 0x40;
const CHARGE_PUMP: u8 = 0x8D;
const CONTRAST: u8 = 0x81;
const PRECHARGE: u8 = 0xD9;
const ADDR_MODE: u8 = 0x20;
const COLUMN_RANGE: u8 = 0x21;
const SCROLL_OFF: u8 = 0x2E;
const SEG_NORMAL: u8 = 0xA0;
const SEG_MIRRORED: u8 = 0xA1;
const COM_SCAN_UP: u8 = 0xC0;
const COM_SCAN_DOWN: u8 = 0xC8;
const COM_PINS: u8 = 0xDA;
const VCOMH: u8 = 0xDB;
const SHOW_RAM: u8 = 0xA4;
const NOT_INVERTED: u8 = 0xA6;
const PAGE_ADDR: u8 = 0xB0;

/// I2C control bytes: what follows is commands / display data.
const CTRL_COMMANDS: u8 = 0x00;
const CTRL_ONE_COMMAND: u8 = 0x80;
const CTRL_DATA: u8 = 0x40;

/// The I2C writes (each one a separate transaction to `addr >> 1`) that set
/// up the controller and show `lines`, one text row per 8-pixel page.
pub fn transactions(d: &DisplaySettings, lines: &[&str]) -> Vec<Vec<u8>> {
    let panel = if d.tall() { &PANEL_64 } else { &PANEL_32 };
    let row_offset = if d.upside_down() { panel.flip_row_offset.wrapping_add(d.shift_line) } else { d.shift_line };
    let (seg, scan) = if d.upside_down() { (SEG_MIRRORED, COM_SCAN_DOWN) } else { (SEG_NORMAL, COM_SCAN_UP) };

    let setup = vec![
        CTRL_COMMANDS,
        DISPLAY_OFF,
        CLOCK_DIV, 0x80,
        MUX_RATIO, panel.mux,
        DISPLAY_OFFSET, row_offset,
        START_LINE_0,
        CHARGE_PUMP, 0x14, // on
        CONTRAST, panel.contrast,
        PRECHARGE, panel.precharge,
        ADDR_MODE, 0x02, // page addressing
        COLUMN_RANGE, 0, 127,
        SCROLL_OFF,
        seg, scan,
        COM_PINS, panel.com_pins,
        VCOMH, 0x40,
        SHOW_RAM, NOT_INVERTED,
    ];

    let mut out = vec![setup];
    let col = d.oled_shift;
    for page in 0..d.pages() {
        let mut data = Vec::with_capacity(129);
        data.push(CTRL_DATA);
        data.extend(text_row(lines.get(page as usize).copied().unwrap_or("")));
        out.push(vec![CTRL_COMMANDS, PAGE_ADDR | page, col & 0x0F, 0x10 | (col >> 4)]);
        out.push(data);
    }
    out.push(vec![CTRL_ONE_COMMAND, DISPLAY_ON]);
    out
}

/// 128 column bytes (bit 0 = top pixel) for one text row.
pub fn text_row(text: &str) -> [u8; 128] {
    let mut row = [0u8; 128];
    for (i, ch) in text.chars().take(COLS).enumerate() {
        let g = glyph_columns(ch);
        row[i * 6..i * 6 + 5].copy_from_slice(&g);
    }
    row
}

/// The 5 column bytes of a character; anything not in the font shows as '?'.
pub fn glyph_columns(ch: char) -> [u8; 5] {
    let idx = (ch as u32).checked_sub(32).filter(|&i| (i as usize) < FONT.len()).unwrap_or('?' as u32 - 32);
    let rows = FONT[idx as usize];
    let mut cols = [0u8; 5];
    for (y, row) in rows.iter().enumerate() {
        for (x, px) in row.bytes().enumerate().take(5) {
            if px == b'#' {
                cols[x] |= 1 << y;
            }
        }
    }
    cols
}

/// 5x7 font, ' ' to '~', drawn row by row ('#' = lit). Our own design:
/// dotted zero, open 4, single-storey lowercase without descenders so every
/// character fits one 8-pixel page with a blank row beneath.
#[rustfmt::skip]
pub const FONT: [[&str; 7]; 95] = [
    [".....", ".....", ".....", ".....", ".....", ".....", "....."], // ' '
    ["..#..", "..#..", "..#..", "..#..", "..#..", ".....", "..#.."], // !
    [".#.#.", ".#.#.", ".....", ".....", ".....", ".....", "....."], // "
    [".#.#.", "#####", ".#.#.", ".#.#.", ".#.#.", "#####", ".#.#."], // #
    ["..#..", ".####", "#.#..", ".###.", "..#.#", "####.", "..#.."], // $
    ["##...", "##..#", "...#.", "..#..", ".#...", "#..##", "...##"], // %
    [".##..", "#..#.", "#.#..", ".#...", "#.#.#", "#..#.", ".##.#"], // &
    ["..#..", "..#..", ".....", ".....", ".....", ".....", "....."], // '
    ["...#.", "..#..", ".#...", ".#...", ".#...", "..#..", "...#."], // (
    [".#...", "..#..", "...#.", "...#.", "...#.", "..#..", ".#..."], // )
    [".....", "..#..", "#.#.#", ".###.", "#.#.#", "..#..", "....."], // *
    [".....", "..#..", "..#..", "#####", "..#..", "..#..", "....."], // +
    [".....", ".....", ".....", ".....", "..#..", "..#..", ".#..."], // ,
    [".....", ".....", ".....", "#####", ".....", ".....", "....."], // -
    [".....", ".....", ".....", ".....", ".....", ".##..", ".##.."], // .
    ["....#", "....#", "...#.", "..#..", ".#...", "#....", "#...."], // /
    [".###.", "#...#", "#...#", "#.#.#", "#...#", "#...#", ".###."], // 0
    ["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."], // 1
    [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"], // 2
    ["####.", "....#", "....#", ".###.", "....#", "....#", "####."], // 3
    ["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."], // 4
    ["#####", "#....", "####.", "....#", "....#", "#...#", ".###."], // 5
    ["..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###."], // 6
    ["#####", "....#", "...#.", "..#..", "..#..", "..#..", "..#.."], // 7
    [".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."], // 8
    [".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##.."], // 9
    [".....", ".##..", ".##..", ".....", ".##..", ".##..", "....."], // :
    [".....", ".##..", ".##..", ".....", ".##..", "..#..", ".#..."], // ;
    ["...#.", "..#..", ".#...", "#....", ".#...", "..#..", "...#."], // <
    [".....", ".....", "#####", ".....", "#####", ".....", "....."], // =
    [".#...", "..#..", "...#.", "....#", "...#.", "..#..", ".#..."], // >
    [".###.", "#...#", "....#", "...#.", "..#..", ".....", "..#.."], // ?
    [".###.", "#...#", "#.###", "#.#.#", "#.###", "#....", ".###."], // @
    [".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"], // A
    ["####.", "#...#", "#...#", "####.", "#...#", "#...#", "####."], // B
    [".###.", "#...#", "#....", "#....", "#....", "#...#", ".###."], // C
    ["####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####."], // D
    ["#####", "#....", "#....", "####.", "#....", "#....", "#####"], // E
    ["#####", "#....", "#....", "####.", "#....", "#....", "#...."], // F
    [".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".####"], // G
    ["#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"], // H
    [".###.", "..#..", "..#..", "..#..", "..#..", "..#..", ".###."], // I
    ["..###", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##.."], // J
    ["#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#"], // K
    ["#....", "#....", "#....", "#....", "#....", "#....", "#####"], // L
    ["#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#"], // M
    ["#...#", "#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#"], // N
    [".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."], // O
    ["####.", "#...#", "#...#", "####.", "#....", "#....", "#...."], // P
    [".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#"], // Q
    ["####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#"], // R
    [".####", "#....", "#....", ".###.", "....#", "....#", "####."], // S
    ["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."], // T
    ["#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."], // U
    ["#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#.."], // V
    ["#...#", "#...#", "#...#", "#.#.#", "#.#.#", "#.#.#", ".#.#."], // W
    ["#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#"], // X
    ["#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#.."], // Y
    ["#####", "....#", "...#.", "..#..", ".#...", "#....", "#####"], // Z
    [".###.", ".#...", ".#...", ".#...", ".#...", ".#...", ".###."], // [
    ["#....", "#....", ".#...", "..#..", "...#.", "....#", "....#"], // backslash
    [".###.", "...#.", "...#.", "...#.", "...#.", "...#.", ".###."], // ]
    ["..#..", ".#.#.", "#...#", ".....", ".....", ".....", "....."], // ^
    [".....", ".....", ".....", ".....", ".....", ".....", "#####"], // _
    [".#...", "..#..", ".....", ".....", ".....", ".....", "....."], // `
    [".....", ".....", ".###.", "....#", ".####", "#...#", ".####"], // a
    ["#....", "#....", "####.", "#...#", "#...#", "#...#", "####."], // b
    [".....", ".....", ".####", "#....", "#....", "#....", ".####"], // c
    ["....#", "....#", ".####", "#...#", "#...#", "#...#", ".####"], // d
    [".....", ".....", ".###.", "#...#", "#####", "#....", ".###."], // e
    ["..##.", ".#...", ".#...", "####.", ".#...", ".#...", ".#..."], // f
    [".....", ".####", "#...#", "#...#", ".####", "....#", ".###."], // g
    ["#....", "#....", "####.", "#...#", "#...#", "#...#", "#...#"], // h
    ["..#..", ".....", ".##..", "..#..", "..#..", "..#..", ".###."], // i
    ["...#.", ".....", "..##.", "...#.", "...#.", "#..#.", ".##.."], // j
    ["#....", "#....", "#..#.", "#.#..", "##...", "#.#..", "#..#."], // k
    [".##..", "..#..", "..#..", "..#..", "..#..", "..#..", ".###."], // l
    [".....", ".....", "##.#.", "#.#.#", "#.#.#", "#.#.#", "#.#.#"], // m
    [".....", ".....", "####.", "#...#", "#...#", "#...#", "#...#"], // n
    [".....", ".....", ".###.", "#...#", "#...#", "#...#", ".###."], // o
    [".....", "####.", "#...#", "#...#", "####.", "#....", "#...."], // p
    [".....", ".####", "#...#", "#...#", ".####", "....#", "....#"], // q
    [".....", ".....", "#.##.", "##..#", "#....", "#....", "#...."], // r
    [".....", ".....", ".####", "#....", ".###.", "....#", "####."], // s
    [".#...", ".#...", "####.", ".#...", ".#...", ".#..#", "..##."], // t
    [".....", ".....", "#...#", "#...#", "#...#", "#..##", ".##.#"], // u
    [".....", ".....", "#...#", "#...#", "#...#", ".#.#.", "..#.."], // v
    [".....", ".....", "#...#", "#...#", "#.#.#", "#.#.#", ".#.#."], // w
    [".....", ".....", "#...#", ".#.#.", "..#..", ".#.#.", "#...#"], // x
    [".....", "#...#", "#...#", "#...#", ".####", "....#", ".###."], // y
    [".....", ".....", "#####", "...#.", "..#..", ".#...", "#####"], // z
    ["...##", "..#..", "..#..", ".#...", "..#..", "..#..", "...##"], // {
    ["..#..", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."], // |
    ["##...", "..#..", "..#..", "...#.", "..#..", "..#..", "##..."], // }
    [".....", ".....", ".#...", "#.#.#", "...#.", ".....", "....."], // ~
];
