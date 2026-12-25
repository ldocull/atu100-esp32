//! The PIC firmware kept in the ESP32's own flash ("pichex" data partition in
//! partitions.csv), so it survives reboots and can be flashed to the PIC
//! automatically.
//!
//! Layout: 16-byte header, then the image as `Image::write_to` gives it.
//!   0  "PHX1"   4  payload length (u32 LE)   8  FNV-1a 32 of the payload
//!   12 reserved

use std::ffi::CString;

use esp_idf_svc::sys;

use crate::hex::Image;

const LABEL: &str = "pichex";
const MAGIC: &[u8; 4] = b"PHX1";
const HEADER: usize = 16;

fn partition() -> anyhow::Result<*const sys::esp_partition_t> {
    let label = CString::new(LABEL)?;
    let p = unsafe {
        sys::esp_partition_find_first(
            sys::esp_partition_type_t_ESP_PARTITION_TYPE_DATA,
            sys::esp_partition_subtype_t_ESP_PARTITION_SUBTYPE_ANY,
            label.as_ptr(),
        )
    };
    if p.is_null() {
        anyhow::bail!("no '{LABEL}' partition: flash with partitions.csv (see README)");
    }
    Ok(p)
}

const FNV_START: u32 = 0x811c_9dc5;

/// FNV-1a of `b`, carrying on from `h`.
fn fnv32(h: u32, b: &[u8]) -> u32 {
    b.iter().fold(h, |h, &x| (h ^ x as u32).wrapping_mul(0x0100_0193))
}

/// Save an image (replaces the one stored).
pub fn save(img: &Image) -> anyhow::Result<()> {
    let p = partition()?;
    let len = img.stored_len();
    let size = unsafe { (*p).size } as usize;
    if HEADER + len > size {
        anyhow::bail!("image ({} bytes) does not fit the {size}-byte partition", len);
    }
    let erase = (HEADER + len).div_ceil(4096) * 4096;
    unsafe { sys::esp!(sys::esp_partition_erase_range(p, 0, erase))? };
    // payload first, header last: a power cut in between leaves no valid header
    let mut at = HEADER;
    let mut sum = FNV_START;
    img.write_to(|b| {
        unsafe { sys::esp!(sys::esp_partition_write(p, at, b.as_ptr().cast(), b.len()))? };
        at += b.len();
        sum = fnv32(sum, b);
        anyhow::Ok(())
    })?;
    let mut hdr = [0u8; HEADER];
    hdr[..4].copy_from_slice(MAGIC);
    hdr[4..8].copy_from_slice(&(len as u32).to_le_bytes());
    hdr[8..12].copy_from_slice(&sum.to_le_bytes());
    unsafe { sys::esp!(sys::esp_partition_write(p, 0, hdr.as_ptr().cast(), HEADER))? };
    Ok(())
}

/// Load the stored image; `Ok(None)` if nothing has been stored.
pub fn load() -> anyhow::Result<Option<Image>> {
    let p = partition()?;
    let mut hdr = [0u8; HEADER];
    unsafe { sys::esp!(sys::esp_partition_read(p, 0, hdr.as_mut_ptr().cast(), HEADER))? };
    if &hdr[..4] != MAGIC {
        return Ok(None);
    }
    let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
    let size = unsafe { (*p).size } as usize;
    if HEADER + len > size {
        anyhow::bail!("stored PIC image: bad length");
    }
    let mut at = HEADER;
    let mut sum = FNV_START;
    let img = Image::read_from(len, |b| {
        unsafe { sys::esp!(sys::esp_partition_read(p, at, b.as_mut_ptr().cast(), b.len())) }.map_err(|e| e.to_string())?;
        at += b.len();
        sum = fnv32(sum, b);
        Ok(())
    })
    .map_err(anyhow::Error::msg)?;
    if sum != u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) {
        anyhow::bail!("stored PIC image: checksum error");
    }
    Ok(Some(img))
}

/// Forget the stored image.
pub fn clear() -> anyhow::Result<()> {
    let p = partition()?;
    unsafe { sys::esp!(sys::esp_partition_erase_range(p, 0, 4096))? };
    Ok(())
}
