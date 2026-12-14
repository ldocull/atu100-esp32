//! Amateur HF bands, as the tuner and its clients name them.

/// (name, low kHz, high kHz). The edges are wide enough for all ITU regions.
pub const BANDS: &[(&str, u32, u32)] = &[
    ("160m", 1800, 2000),
    ("80m", 3500, 4000),
    ("60m", 5250, 5450),
    ("40m", 7000, 7300),
    ("30m", 10100, 10150),
    ("20m", 14000, 14350),
    ("17m", 18068, 18168),
    ("15m", 21000, 21450),
    ("12m", 24890, 24990),
    ("10m", 28000, 29700),
    ("6m", 50000, 54000),
];

/// Index into BANDS for a frequency, or None outside the ham bands.
pub fn band_of(khz: u32) -> Option<usize> {
    BANDS.iter().position(|&(_, lo, hi)| (lo..=hi).contains(&khz))
}

/// Index into BANDS for a name such as "40m" or "40" (case ignored).
pub fn band_by_name(name: &str) -> Option<usize> {
    let n = name.trim().to_ascii_lowercase();
    let n = n.strip_suffix('m').unwrap_or(&n);
    BANDS.iter().position(|&(b, _, _)| b.trim_end_matches('m') == n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_bands() {
        assert_eq!(band_of(3595).map(|i| BANDS[i].0), Some("80m"));
        assert_eq!(band_of(14074).map(|i| BANDS[i].0), Some("20m"));
        assert_eq!(band_of(9000), None);
        assert_eq!(band_by_name("40M"), band_of(7074));
        assert_eq!(band_by_name("6"), band_of(50313));
        assert_eq!(band_by_name("11m"), None);
    }
}
