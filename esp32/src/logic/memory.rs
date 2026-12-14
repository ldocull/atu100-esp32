//! Frequency -> L/C memory. The ESP32 learns an entry each time the PIC reports a finished tune,
//! and recalls the nearest entry when the rig's frequency changes, so the relays are set before
//! the first transmission.

use super::band::band_of;
use super::pic_link::Lc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub khz: u32,
    pub lc: Lc,
    /// SWR x 100 that the tune reached.
    pub swr_x100: u16,
}

/// A tune within this distance of an existing entry replaces it instead of adding a new one.
/// 0.2 % of the frequency, at least 2 kHz: 7 kHz on 80 m, 28 kHz on 20 m.
pub fn merge_window_khz(khz: u32) -> u32 {
    (khz / 500).max(2)
}

/// An entry is used for a frequency only within this distance (and on the same band).
/// 1 % of the frequency, at least 10 kHz: 36 kHz on 80 m, 140 kHz on 20 m.
pub fn recall_window_khz(khz: u32) -> u32 {
    (khz / 100).max(10)
}

/// Entries kept sorted by frequency. The firmware saves them to NVS as a whole.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    entries: Vec<Entry>,
}

/// Room for every 10 kHz of the HF bands and then some; about 8 bytes each in flash.
pub const MAX_ENTRIES: usize = 2000;

/// Tunes worse than this are not remembered (SWR x 100).
pub const MAX_SAVED_SWR: u16 = 200;

impl Memory {
    pub fn from_entries(mut entries: Vec<Entry>) -> Self {
        entries.sort_by_key(|e| e.khz);
        entries.dedup_by_key(|e| e.khz);
        entries.truncate(MAX_ENTRIES);
        Memory { entries }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Learn a finished tune. Returns true if the table changed (and so should be saved).
    pub fn learn(&mut self, khz: u32, lc: Lc, swr_x100: u16) -> bool {
        if swr_x100 < 100 || swr_x100 > MAX_SAVED_SWR || band_of(khz).is_none() {
            return false;
        }
        let new = Entry { khz, lc, swr_x100 };
        let win = merge_window_khz(khz);
        if let Some(i) = self.nearest_index(khz).filter(|&i| self.entries[i].khz.abs_diff(khz) <= win) {
            if self.entries[i] == new {
                return false;
            }
            self.entries.remove(i);
        }
        if self.entries.len() >= MAX_ENTRIES {
            return false;
        }
        let at = self.entries.partition_point(|e| e.khz < khz);
        self.entries.insert(at, new);
        true
    }

    /// The setting to use at this frequency: the nearest entry on the same band within the
    /// recall window. None means "no memory here, let auto-tune find it".
    pub fn recall(&self, khz: u32) -> Option<Entry> {
        let band = band_of(khz)?;
        let i = self.nearest_index(khz)?;
        let e = self.entries[i];
        (band_of(e.khz) == Some(band) && e.khz.abs_diff(khz) <= recall_window_khz(khz)).then_some(e)
    }

    /// Forget every entry on one band (index into band::BANDS).
    pub fn clear_band(&mut self, band: usize) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| band_of(e.khz) != Some(band));
        self.entries.len() != before
    }

    fn nearest_index(&self, khz: u32) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let at = self.entries.partition_point(|e| e.khz < khz);
        let below = at.checked_sub(1);
        let above = (at < self.entries.len()).then_some(at);
        match (below, above) {
            (Some(b), Some(a)) => {
                if khz - self.entries[b].khz <= self.entries[a].khz - khz { Some(b) } else { Some(a) }
            }
            (b, a) => b.or(a),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lc(l: u8, c: u8) -> Lc {
        Lc { l, c, sw: false }
    }

    #[test]
    fn learns_and_recalls_nearest() {
        let mut m = Memory::default();
        assert!(m.learn(3595, lc(40, 10), 110));
        assert!(m.learn(3800, lc(30, 8), 120));
        assert_eq!(m.recall(3600).unwrap().lc, lc(40, 10));
        assert_eq!(m.recall(3790).unwrap().lc, lc(30, 8));
        // 3700 is 105 and 100 kHz away: outside the 37 kHz recall window
        assert_eq!(m.recall(3700), None);
    }

    #[test]
    fn nearby_tune_replaces_entry() {
        let mut m = Memory::default();
        m.learn(7074, lc(10, 5), 115);
        assert!(m.learn(7076, lc(11, 5), 105)); // within 14 kHz merge window
        assert_eq!(m.entries().len(), 1);
        assert_eq!(m.entries()[0].khz, 7076);
        assert!(!m.learn(7076, lc(11, 5), 105)); // identical: nothing to save
    }

    #[test]
    fn never_crosses_bands() {
        let mut m = Memory::default();
        m.learn(7300, lc(10, 5), 110);
        assert_eq!(m.recall(7299).unwrap().khz, 7300);
        assert_eq!(m.recall(10100), None); // 30 m has no entry
    }

    #[test]
    fn ignores_bad_tunes_and_out_of_band() {
        let mut m = Memory::default();
        assert!(!m.learn(14074, lc(1, 1), 350)); // SWR 3.5 not worth keeping
        assert!(!m.learn(9000, lc(1, 1), 110)); // not a ham band
        assert!(m.entries().is_empty());
    }

    #[test]
    fn clears_one_band() {
        let mut m = Memory::default();
        m.learn(3595, lc(40, 10), 110);
        m.learn(14074, lc(4, 2), 110);
        assert!(m.clear_band(super::super::band::band_by_name("80m").unwrap()));
        assert_eq!(m.entries().len(), 1);
    }
}
