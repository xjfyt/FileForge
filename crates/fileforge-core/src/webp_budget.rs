//! WebP-specific admission estimates, not allocator, CPU or process limits.
use crate::{webp_processing::EncodeOptions, Error};
pub const MAX_PIXELS: u64 = 12 * 1024 * 1024;
pub const MAX_SIDE: u32 = 4096;
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ESTIMATED_WORKING_BYTES: u64 = 640 * 1024 * 1024;
pub const MAX_ENCODE_WORK: u64 = MAX_PIXELS * 10;
pub const DECODER_MEMORY_HINT: usize = 192 * 1024 * 1024;
fn budget() -> Error {
    Error::security("WebP resource admission budget exceeded; no result produced")
}
pub(crate) fn dimensions(w: u32, h: u32) -> Result<u64, Error> {
    let pixels = u64::from(w).checked_mul(u64::from(h)).ok_or_else(budget)?;
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || pixels > MAX_PIXELS {
        return Err(budget());
    }
    estimated_working_bytes(pixels)?;
    Ok(pixels)
}
fn estimated_working_bytes(pixels: u64) -> Result<u64, Error> {
    // Coarse allowance only. Native codec allocations may exceed the estimate.
    let bytes = pixels
        .checked_mul(48)
        .and_then(|v| v.checked_add(32 * 1024 * 1024))
        .ok_or_else(budget)?;
    if bytes > MAX_ESTIMATED_WORKING_BYTES {
        return Err(budget());
    }
    Ok(bytes)
}
fn encode_work(pixels: u64, factor: u64) -> Result<u64, Error> {
    let work = pixels.checked_mul(factor).ok_or_else(budget)?;
    if work > MAX_ENCODE_WORK {
        return Err(budget());
    }
    Ok(work)
}
pub(crate) fn encoding(w: u32, h: u32, options: Option<EncodeOptions>) -> Result<(), Error> {
    let pixels = dimensions(w, h)?;
    let factor = if let Some(o) = options {
        crate::webp_processing::validate_options(o)?;
        if pixels > 4 * 1024 * 1024 && o.effort > 4 {
            return Err(Error::security(
                "WebP above 4,194,304 pixels requires native effort at most 4; no result produced",
            ));
        }
        (u64::from(o.effort) + 1) * if o.lossy { 1 } else { 2 }
    } else {
        1
    };
    encode_work(pixels, factor)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_boundaries_and_overflow() {
        assert_eq!(dimensions(4096, 3072).unwrap(), MAX_PIXELS);
        assert!(dimensions(4096, 3073).is_err());
        assert!(dimensions(4097, 1).is_err());
        assert!(dimensions(0, 1).is_err());
        let boundary = (MAX_ESTIMATED_WORKING_BYTES - 32 * 1024 * 1024) / 48;
        assert!(estimated_working_bytes(boundary).is_ok());
        assert!(estimated_working_bytes(boundary + 1).is_err());
        assert!(estimated_working_bytes(u64::MAX).is_err());
        assert_eq!(encode_work(MAX_ENCODE_WORK, 1).unwrap(), MAX_ENCODE_WORK);
        assert!(encode_work(MAX_ENCODE_WORK + 1, 1).is_err());
        assert!(encode_work(u64::MAX, 2).is_err());
    }
    #[cfg(feature = "native-webp")]
    #[test]
    fn large_effort_is_explicitly_bounded() {
        for lossy in [false, true] {
            assert!(encoding(
                4096,
                3072,
                Some(EncodeOptions {
                    lossy,
                    quality: 100,
                    effort: 4
                })
            )
            .is_ok());
            assert!(encoding(
                4096,
                3072,
                Some(EncodeOptions {
                    lossy,
                    quality: 75,
                    effort: 5
                })
            )
            .is_err());
        }
        assert!(encoding(
            2048,
            2048,
            Some(EncodeOptions {
                lossy: false,
                quality: 100,
                effort: 6
            })
        )
        .is_ok());
    }
}
