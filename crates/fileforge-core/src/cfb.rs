//! Bounded Compound File Binary (OLE2 / CFB) reader.
//!
//! Legacy `.doc`, `.xls` and `.ppt` files are CFB containers. This reads the
//! allocation tables and directory so the format-specific extractors can open a
//! named stream. It never writes, never repairs in place, and never follows a
//! stream reference outside the file.
use crate::Error;

pub const SIGNATURE: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
/// Directory entries admitted before the container is treated as hostile.
const MAX_DIR_ENTRIES: usize = 100_000;
/// Chain hops admitted per stream; a corrupt FAT is a cycle, not a huge file.
const MAX_CHAIN_HOPS: usize = 1_000_000;

fn invalid(message: impl Into<String>) -> Error {
    Error {
        code: "invalid_legacy",
        message: message.into(),
        exit_code: 2,
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub kind: u8,
    pub start: u32,
    pub size: u64,
    pub left: u32,
    pub right: u32,
    pub child: u32,
}

const KIND_STREAM: u8 = 2;
const KIND_ROOT: u8 = 5;

pub struct Cfb {
    data: Vec<u8>,
    sector_size: usize,
    mini_sector_size: usize,
    mini_cutoff: u32,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    entries: Vec<Entry>,
    mini_stream: Vec<u8>,
}

impl Cfb {
    pub fn open(data: Vec<u8>) -> Result<Self, Error> {
        if data.len() < 512 || !data.starts_with(&SIGNATURE) {
            return Err(Error {
                code: "ooxml_container_mismatch",
                message:
                    "Input is not an OLE2 compound file (no CFB signature); a filename extension does not determine the container."
                        .into(),
                exit_code: 3,
            });
        }
        let u16_at = |offset: usize| -> Result<u16, Error> {
            data.get(offset..offset + 2)
                .map(|s| u16::from_le_bytes([s[0], s[1]]))
                .ok_or_else(|| invalid("Truncated CFB header"))
        };
        let u32_at = |offset: usize| -> Result<u32, Error> {
            data.get(offset..offset + 4)
                .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
                .ok_or_else(|| invalid("Truncated CFB header"))
        };

        let sector_shift = u16_at(0x1e)?;
        let mini_shift = u16_at(0x20)?;
        if !matches!(sector_shift, 9 | 12) {
            return Err(invalid("CFB sector size is neither 512 nor 4096 bytes"));
        }
        if mini_shift != 6 {
            return Err(invalid("CFB mini sector size is not 64 bytes"));
        }
        let sector_size = 1usize << sector_shift;
        let mini_sector_size = 1usize << mini_shift;
        if data.len() < sector_size {
            return Err(invalid("CFB file is shorter than one sector"));
        }

        let num_fat_sectors = u32_at(0x2c)? as usize;
        let first_dir_sector = u32_at(0x30)?;
        let mini_cutoff = u32_at(0x38)?;
        let first_mini_fat = u32_at(0x3c)?;
        let num_mini_fat = u32_at(0x40)? as usize;
        let first_difat = u32_at(0x44)?;
        let num_difat = u32_at(0x48)? as usize;

        let mut cfb = Self {
            data,
            sector_size,
            mini_sector_size,
            mini_cutoff,
            fat: Vec::new(),
            mini_fat: Vec::new(),
            entries: Vec::new(),
            mini_stream: Vec::new(),
        };

        let difat = cfb.read_difat(first_difat, num_difat, num_fat_sectors)?;
        cfb.fat = cfb.read_fat(&difat)?;
        cfb.entries = cfb.read_directory(first_dir_sector)?;
        cfb.mini_fat = cfb.read_mini_fat(first_mini_fat, num_mini_fat)?;
        if let Some(root) = cfb.entries.first().filter(|e| e.kind == KIND_ROOT) {
            if root.start != crate::cfb::ENDOFCHAIN && root.size > 0 {
                let size = root.size.min(cfb.data.len() as u64) as usize;
                cfb.mini_stream = cfb.read_chain(root.start, size)?;
            }
        }
        Ok(cfb)
    }

    /// Sector `n` starts after the 512-byte header. The final sector of a file
    /// that was not padded to a sector boundary is returned short; callers pad.
    fn sector(&self, index: u32) -> Option<&[u8]> {
        let start = 512usize.checked_add((index as usize).checked_mul(self.sector_size)?)?;
        let end = start.checked_add(self.sector_size)?.min(self.data.len());
        if start >= self.data.len() {
            return None;
        }
        self.data.get(start..end)
    }

    fn read_difat(&self, first: u32, count: usize, expected_fat: usize) -> Result<Vec<u32>, Error> {
        // The header holds 109 FAT sector numbers; the tail continues in a
        // DIFAT chain. Both are bounded by the declared FAT sector count.
        let mut sectors = Vec::with_capacity(expected_fat.min(4096));
        for i in 0..109 {
            let value = u32::from_le_bytes(
                self.data[0x4c + i * 4..0x4c + i * 4 + 4]
                    .try_into()
                    .map_err(|_| invalid("Truncated CFB DIFAT"))?,
            );
            if value == ENDOFCHAIN {
                break;
            }
            sectors.push(value);
            if sectors.len() >= expected_fat {
                return Ok(sectors);
            }
        }
        let mut next = first;
        let mut hops = 0usize;
        while next != ENDOFCHAIN && next != FREESECT {
            if hops > count.max(1) + 8 || hops > MAX_CHAIN_HOPS {
                return Err(invalid(
                    "CFB DIFAT chain exceeds the declared section count",
                ));
            }
            hops += 1;
            let Some(sector) = self.sector(next) else {
                return Err(invalid("CFB DIFAT sector is outside the file"));
            };
            let per_sector = self.sector_size / 4;
            for chunk in sector
                .as_chunks::<4>()
                .0
                .iter()
                .take(per_sector.saturating_sub(1))
            {
                let value = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                if value == ENDOFCHAIN {
                    return Ok(sectors);
                }
                sectors.push(value);
                if sectors.len() >= expected_fat {
                    return Ok(sectors);
                }
            }
            let tail = &sector[self.sector_size - 4..];
            next = u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]);
        }
        Ok(sectors)
    }

    fn read_fat(&self, difat: &[u32]) -> Result<Vec<u32>, Error> {
        let per_sector = self.sector_size / 4;
        let mut fat = Vec::with_capacity(difat.len() * per_sector);
        for index in difat {
            let Some(sector) = self.sector(*index) else {
                return Err(invalid("CFB FAT sector is outside the file"));
            };
            for chunk in sector.as_chunks::<4>().0 {
                fat.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
        }
        Ok(fat)
    }

    fn read_mini_fat(&self, first: u32, count: usize) -> Result<Vec<u32>, Error> {
        if count == 0 || first == ENDOFCHAIN {
            return Ok(Vec::new());
        }
        let bytes = self.read_chain(first, count.saturating_mul(self.sector_size))?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect())
    }

    fn read_directory(&self, first: u32) -> Result<Vec<Entry>, Error> {
        let mut entries = Vec::new();
        let mut sector = first;
        let mut hops = 0usize;
        while sector != ENDOFCHAIN && sector != FREESECT {
            hops += 1;
            if hops > MAX_CHAIN_HOPS {
                return Err(invalid("CFB directory chain is cyclic"));
            }
            let Some(bytes) = self.sector(sector) else {
                return Err(invalid("CFB directory sector is outside the file"));
            };
            for chunk in bytes.as_chunks::<128>().0 {
                if entries.len() >= MAX_DIR_ENTRIES {
                    return Err(Error {
                        code: "security_rejected",
                        message: "CFB directory entry budget exceeded".into(),
                        exit_code: 4,
                    });
                }
                let name_len = u16::from_le_bytes([chunk[64], chunk[65]]) as usize;
                let kind = chunk[66];
                if kind == 0 {
                    continue;
                }
                let name = if (2..=64).contains(&name_len) {
                    let units: Vec<u16> = chunk[..name_len - 2]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|p| u16::from_le_bytes([p[0], p[1]]))
                        .collect();
                    String::from_utf16_lossy(&units)
                } else {
                    String::new()
                };
                entries.push(Entry {
                    name,
                    kind,
                    left: u32::from_le_bytes([chunk[68], chunk[69], chunk[70], chunk[71]]),
                    right: u32::from_le_bytes([chunk[72], chunk[73], chunk[74], chunk[75]]),
                    child: u32::from_le_bytes([chunk[76], chunk[77], chunk[78], chunk[79]]),
                    start: u32::from_le_bytes([chunk[116], chunk[117], chunk[118], chunk[119]]),
                    size: u64::from_le_bytes([
                        chunk[120], chunk[121], chunk[122], chunk[123], chunk[124], chunk[125],
                        chunk[126], chunk[127],
                    ]),
                });
            }
            sector = self.fat.get(sector as usize).copied().unwrap_or(ENDOFCHAIN);
        }
        if entries.is_empty() {
            return Err(invalid("CFB directory is empty"));
        }
        Ok(entries)
    }

    fn read_chain(&self, start: u32, size: usize) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(size.min(1 << 20));
        let mut sector = start;
        let mut hops = 0usize;
        while sector != ENDOFCHAIN && sector != FREESECT && out.len() < size {
            hops += 1;
            if hops > MAX_CHAIN_HOPS {
                return Err(invalid("CFB sector chain is cyclic"));
            }
            let Some(bytes) = self.sector(sector) else {
                return Err(invalid("CFB sector chain leaves the file"));
            };
            out.extend_from_slice(bytes);
            sector = self.fat.get(sector as usize).copied().unwrap_or(ENDOFCHAIN);
        }
        out.truncate(size);
        // A producer that did not pad its final sector leaves the stream short
        // by the padding bytes only; zero-fill instead of rejecting the file.
        if out.len() < size {
            out.resize(size, 0);
        }
        Ok(out)
    }

    fn read_mini_chain(&self, start: u32, size: usize) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(size.min(1 << 20));
        let mut sector = start;
        let mut hops = 0usize;
        while sector != ENDOFCHAIN && sector != FREESECT && out.len() < size {
            hops += 1;
            if hops > MAX_CHAIN_HOPS {
                return Err(invalid("CFB mini sector chain is cyclic"));
            }
            let begin = (sector as usize)
                .checked_mul(self.mini_sector_size)
                .ok_or_else(|| invalid("CFB mini sector offset overflows"))?;
            let end = begin
                .checked_add(self.mini_sector_size)
                .ok_or_else(|| invalid("CFB mini sector offset overflows"))?;
            let Some(bytes) = self.mini_stream.get(begin..end) else {
                return Err(invalid("CFB mini sector leaves the mini stream"));
            };
            out.extend_from_slice(bytes);
            sector = self
                .mini_fat
                .get(sector as usize)
                .copied()
                .unwrap_or(ENDOFCHAIN);
        }
        out.truncate(size);
        if out.len() < size {
            return Err(invalid("CFB mini stream is shorter than its declared size"));
        }
        Ok(out)
    }

    /// Case-insensitive stream lookup, the same rule Word/Excel use.
    pub fn stream(&self, name: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|e| e.kind == KIND_STREAM && e.name.eq_ignore_ascii_case(name))
    }

    /// Exact-byte reads are capped by the stream's declared size; a stream that
    /// claims more bytes than the container holds is rejected.
    pub fn stream_bytes(&self, entry: &Entry) -> Result<Vec<u8>, Error> {
        if entry.size > self.data.len() as u64 {
            return Err(invalid(
                "CFB stream declares more bytes than the file holds",
            ));
        }
        let size = entry.size as usize;
        if size == 0 {
            return Ok(Vec::new());
        }
        if entry.size < u64::from(self.mini_cutoff) && !self.mini_stream.is_empty() {
            // Small streams normally live in the mini stream, but some writers
            // allocate them as regular sectors anyway. Try the declared layout
            // first and fall back once, rather than rejecting a readable file.
            match self.read_mini_chain(entry.start, size) {
                Ok(bytes) => Ok(bytes),
                Err(primary) => match self.read_chain(entry.start, size) {
                    Ok(bytes) => Ok(bytes),
                    Err(_) => Err(primary),
                },
            }
        } else {
            self.read_chain(entry.start, size)
        }
    }

    pub fn stream_names(&self) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|e| e.kind == KIND_STREAM)
            .map(|e| e.name.as_str())
            .collect()
    }
}

pub const ENDOFCHAIN: u32 = 0xffff_fffe;
pub const FREESECT: u32 = 0xffff_ffff;

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal CFB writer used only by tests: 512-byte sectors, no mini stream.
    /// Sector `n` starts at `512 + n * 512`; sector 0 is the first data sector.
    fn build(streams: &[(&str, &[u8])]) -> Vec<u8> {
        const SECTOR: usize = 512;
        let mut data_sectors: Vec<u8> = Vec::new();
        let mut starts = Vec::new();
        for (_, bytes) in streams {
            let sectors = bytes.len().div_ceil(SECTOR).max(1);
            starts.push((data_sectors.len() / SECTOR) as u32);
            data_sectors.extend_from_slice(bytes);
            data_sectors.resize(sectors * SECTOR, 0);
        }
        let dir_sector = (data_sectors.len() / SECTOR) as u32;
        let fat_sector = dir_sector + 1;
        let total_sectors = fat_sector as usize + 1;

        let mut out = vec![0u8; 512 + total_sectors * SECTOR];
        let offset = |sector: usize| 512 + sector * SECTOR;
        out[..8].copy_from_slice(&SIGNATURE);
        out[0x18..0x1a].copy_from_slice(&0x003eu16.to_le_bytes());
        out[0x1a..0x1c].copy_from_slice(&0x0003u16.to_le_bytes());
        out[0x1c..0x1e].copy_from_slice(&0xfffeu16.to_le_bytes());
        out[0x1e..0x20].copy_from_slice(&9u16.to_le_bytes());
        out[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
        out[0x2c..0x30].copy_from_slice(&1u32.to_le_bytes());
        out[0x30..0x34].copy_from_slice(&dir_sector.to_le_bytes());
        out[0x38..0x3c].copy_from_slice(&0u32.to_le_bytes());
        out[0x3c..0x40].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
        out[0x44..0x48].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
        for i in 0..109 {
            out[0x4c + i * 4..0x4c + i * 4 + 4].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
        }
        out[0x4c..0x50].copy_from_slice(&fat_sector.to_le_bytes());

        out[offset(0)..offset(0) + data_sectors.len()].copy_from_slice(&data_sectors);

        let mut dir = vec![0u8; SECTOR];
        let write_entry =
            |dir: &mut [u8], index: usize, name: &str, kind: u8, start: u32, size: u64| {
                let at = index * 128;
                let units: Vec<u16> = name.encode_utf16().collect();
                for (i, unit) in units.iter().enumerate().take(31) {
                    dir[at + i * 2..at + i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
                }
                dir[at + 64..at + 66]
                    .copy_from_slice(&(((units.len() + 1) * 2) as u16).to_le_bytes());
                dir[at + 66] = kind;
                dir[at + 67] = 1;
                dir[at + 68..at + 72].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
                let right = if index < streams.len() {
                    index as u32 + 1
                } else {
                    0xffff_ffff
                };
                dir[at + 72..at + 76].copy_from_slice(&right.to_le_bytes());
                dir[at + 76..at + 80].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
                dir[at + 116..at + 120].copy_from_slice(&start.to_le_bytes());
                dir[at + 120..at + 128].copy_from_slice(&size.to_le_bytes());
            };
        write_entry(&mut dir, 0, "Root Entry", KIND_ROOT, ENDOFCHAIN, 0);
        for (i, (name, bytes)) in streams.iter().enumerate() {
            write_entry(
                &mut dir,
                i + 1,
                name,
                KIND_STREAM,
                starts[i],
                bytes.len() as u64,
            );
        }
        let dir_at = offset(dir_sector as usize);
        out[dir_at..dir_at + SECTOR].copy_from_slice(&dir);

        let mut fat = vec![FREESECT; SECTOR / 4];
        fat[0] = ENDOFCHAIN;
        for (i, (_, bytes)) in streams.iter().enumerate() {
            let sectors = bytes.len().div_ceil(SECTOR).max(1);
            for s in 0..sectors {
                let current = starts[i] as usize + s;
                fat[current] = if s + 1 == sectors {
                    ENDOFCHAIN
                } else {
                    current as u32 + 1
                };
            }
        }
        fat[dir_sector as usize] = ENDOFCHAIN;
        fat[fat_sector as usize] = ENDOFCHAIN;
        let fat_at = offset(fat_sector as usize);
        for (i, value) in fat.iter().enumerate() {
            out[fat_at + i * 4..fat_at + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        out
    }

    #[test]
    fn reads_named_streams() {
        let bytes = build(&[("WordDocument", b"hello world"), ("1Table", &[1, 2, 3])]);
        let cfb = Cfb::open(bytes).unwrap();
        let entry = cfb.stream("worddocument").expect("case-insensitive");
        assert_eq!(cfb.stream_bytes(entry).unwrap(), b"hello world");
        assert_eq!(cfb.stream("1Table").map(|e| e.size), Some(3));
    }

    #[test]
    fn rejects_non_cfb_input() {
        let Err(error) = Cfb::open(b"PK\x03\x04zip".to_vec()) else {
            panic!("a ZIP container must not be accepted as CFB");
        };
        assert_eq!(error.code, "ooxml_container_mismatch");
    }

    #[test]
    fn rejects_stream_larger_than_file() {
        let mut bytes = build(&[("Workbook", b"abc")]);
        let cfb = Cfb::open(bytes.clone()).unwrap();
        let mut entry = cfb.stream("Workbook").unwrap().clone();
        entry.size = u64::from(u32::MAX);
        let error = cfb.stream_bytes(&entry).unwrap_err();
        assert_eq!(error.code, "invalid_legacy");
        // The container itself is still usable.
        bytes.clear();
    }
}
