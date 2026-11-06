//! Bounded RGB matrix/TRC ICC conversion. No LUT, device-link or CMYK profiles.
use super::{codec, unsupported};
use crate::{image_processing::Pixels, Error};
use moxcms::{ColorProfile, Layout, ParsingOptions, RenderingIntent, TransformOptions};
pub const MAX_PROFILE_BYTES: usize = 256 * 1024;
pub struct Chunks {
    parts: Vec<Option<Vec<u8>>>,
    bytes: usize,
}
impl Chunks {
    pub fn new() -> Self {
        Self {
            parts: Vec::new(),
            bytes: 0,
        }
    }
    pub fn push(&mut self, data: &[u8]) -> Result<(), Error> {
        let fail = || unsupported("Invalid or over-budget JPEG ICC chunks");
        if data.len() <= 14 || !data.starts_with(b"ICC_PROFILE\0") {
            return Err(fail());
        }
        let (seq, count) = (data[12] as usize, data[13] as usize);
        if count == 0 || count > 16 || seq == 0 || seq > count {
            return Err(fail());
        }
        if self.parts.is_empty() {
            self.parts.resize_with(count, || None);
        }
        if self.parts.len() != count || self.parts[seq - 1].is_some() {
            return Err(fail());
        }
        self.bytes += data.len() - 14;
        if self.bytes > MAX_PROFILE_BYTES {
            return Err(fail());
        }
        self.parts[seq - 1] = Some(data[14..].to_vec());
        Ok(())
    }
    pub fn finish(self) -> Result<Option<ColorProfile>, Error> {
        if self.parts.is_empty() {
            return Ok(None);
        }
        let mut bytes = Vec::with_capacity(self.bytes);
        for part in self.parts {
            bytes.extend(part.ok_or_else(|| unsupported("Incomplete JPEG ICC profile"))?);
        }
        profile(&bytes).map(Some)
    }
}
fn profile(bytes: &[u8]) -> Result<ColorProfile, Error> {
    let fail = || {
        unsupported("ICC supports only bounded RGB XYZ matrix/TRC display or input profiles (v2/v4); complex color paths are rejected")
    };
    if bytes.len() < 132 || bytes.len() > MAX_PROFILE_BYTES {
        return Err(fail());
    }
    let word =
        |p: usize| -> usize { u32::from_be_bytes(bytes[p..p + 4].try_into().unwrap()) as usize };
    if word(0) != bytes.len()
        || !matches!(bytes[8], 2 | 4)
        || &bytes[36..40] != b"acsp"
        || !matches!(&bytes[12..16], b"mntr" | b"scnr")
        || &bytes[16..20] != b"RGB "
        || &bytes[20..24] != b"XYZ "
    {
        return Err(fail());
    }
    let count = word(128);
    if count > 32 || 132 + 12 * count > bytes.len() {
        return Err(fail());
    }
    let mut tags = std::collections::BTreeSet::new();
    for i in 0..count {
        let p = 132 + 12 * i;
        let tag = &bytes[p..p + 4];
        // Descriptive tags are bounded and discarded. chrm describes primaries;
        // the mandatory D50-adapted XYZ colorants drive the matrix transform.
        if !matches!(
            tag,
            b"rXYZ"
                | b"gXYZ"
                | b"bXYZ"
                | b"rTRC"
                | b"gTRC"
                | b"bTRC"
                | b"wtpt"
                | b"bkpt"
                | b"chad"
                | b"chrm"
                | b"desc"
                | b"cprt"
                | b"dmnd"
                | b"dmdd"
        ) || !tags.insert(tag)
        {
            return Err(fail());
        }
        let (offset, size) = (word(p + 4), word(p + 8));
        if offset < 132 + 12 * count
            || offset % 4 != 0
            || size < 8
            || offset.checked_add(size).is_none_or(|end| end > bytes.len())
        {
            return Err(fail());
        }
        let kind = &bytes[offset..offset + 4];
        match tag {
            b"rXYZ" | b"gXYZ" | b"bXYZ" | b"wtpt" | b"bkpt" if kind != b"XYZ " || size != 20 => {
                return Err(fail())
            }
            b"rTRC" | b"gTRC" | b"bTRC" if !matches!(kind, b"curv" | b"para") => return Err(fail()),
            b"chad" if kind != b"sf32" || size != 44 => return Err(fail()),
            _ => {}
        }
    }
    for tag in [
        b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC", b"wtpt",
    ] {
        if !tags.contains(tag.as_slice()) {
            return Err(fail());
        }
    }
    ColorProfile::new_from_slice_with_options(
        bytes,
        ParsingOptions {
            max_profile_size: MAX_PROFILE_BYTES,
            max_allowed_clut_size: 0,
            max_allowed_trc_size: 4096,
        },
    )
    .map_err(|_| fail())
}
pub fn convert(pixels: &mut Pixels, profile: &ColorProfile) -> Result<(), Error> {
    let options = TransformOptions {
        rendering_intent: RenderingIntent::RelativeColorimetric,
        allow_use_cicp_transfer: false,
        prefer_fixed_point: false,
        ..Default::default()
    };
    let transform = profile
        .create_transform_8bit(Layout::Rgb, &ColorProfile::new_srgb(), Layout::Rgb, options)
        .map_err(|_| unsupported("ICC matrix/TRC transform cannot be constructed"))?;
    // At most 12 KiB scratch, rather than a second 12MP RGB allocation.
    let mut row = vec![0; pixels.width as usize * 3];
    for dst in pixels.bytes.chunks_exact_mut(row.len()) {
        row.copy_from_slice(dst);
        transform.transform(&row, dst).map_err(|_| codec())?;
    }
    Ok(())
}
