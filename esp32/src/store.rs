//! The PIC firmware kept in the ESP32's own flash ("pichex" data partition in
//! partitions.csv), so it survives reboots and can be flashed to the PIC
//! automatically.
//!
//! Layout: 16-byte header, then `Image::to_bytes()`.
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

fn fnv32(b: &[u8]) -> u32 {
    b.iter().fold(0x811c_9dc5u32, |h, &x| (h ^ x as u32).wrapping_mul(0x0100_0193))
}

/// Save an image (replaces the one stored).
pub fn save(img: &Image) -> anyhow::Result<()> {
    let p = partition()?;
    let payload = img.to_bytes();
    let size = unsafe { (*p).size } as usize;
    if HEADER + payload.len() > size {
        anyhow::bail!("image ({} bytes) does not fit the {size}-byte partition", payload.len());
    }
    let mut hdr = [0u8; HEADER];
    hdr[..4].copy_from_slice(MAGIC);
    hdr[4..8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    hdr[8..12].copy_from_slice(&fnv32(&payload).to_le_bytes());
    let erase = (HEADER + payload.len()).div_ceil(4096) * 4096;
    unsafe {
        sys::esp!(sys::esp_partition_erase_range(p, 0, erase))?;
        // payload first, header last: a power cut in between leaves no valid header
        sys::esp!(sys::esp_partition_write(p, HEADER, payload.as_ptr().cast(), payload.len()))?;
        sys::esp!(sys::esp_partition_write(p, 0, hdr.as_ptr().cast(), HEADER))?;
    }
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
    let mut payload = vec![0u8; len];
    unsafe { sys::esp!(sys::esp_partition_read(p, HEADER, payload.as_mut_ptr().cast(), len))? };
    if fnv32(&payload) != u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) {
        anyhow::bail!("stored PIC image: checksum error");
    }
    Image::from_bytes(&payload).map(Some).map_err(anyhow::Error::msg)
}

/// Forget the stored image.
pub fn clear() -> anyhow::Result<()> {
    let p = partition()?;
    unsafe { sys::esp!(sys::esp_partition_erase_range(p, 0, 4096))? };
    Ok(())
}
