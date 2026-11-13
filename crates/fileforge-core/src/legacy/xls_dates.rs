//! Opt-in ISO calendar values for a limited set of BIFF8 number formats.
use super::{encrypted, invalid, le_u16, read_xls, unsupported, CellAddress, MAX_INPUT_BYTES};
use crate::{cfb::Cfb, Diagnostic, Error, Format, Policy, Report};
use serde::Serialize;
use std::{io::Read, path::Path, time::Instant};

pub const BUILTIN_FORMATS: [u16; 5] = [14, 15, 16, 17, 22];
pub const MAX_DATE_CELLS: usize = 16_384;
pub const MAX_REPORT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct DateReport {
    #[serde(flatten)]
    pub report: Report,
    pub xls_dates: Option<Dates>,
}

#[derive(Debug, Serialize)]
pub struct Dates {
    pub date_system: &'static str,
    pub date_system_source: &'static str,
    pub sheets: Vec<DateSheet>,
}

#[derive(Debug, Serialize)]
pub struct DateSheet {
    pub index: u32,
    pub name: String,
    pub cells: Vec<DateCell>,
}

#[derive(Debug, Serialize)]
pub struct DateCell {
    pub row: u32,
    pub column: u32,
    pub serial: f64,
    pub number_format_id: u16,
    pub source: &'static str,
    pub iso: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct Collector {
    date1904: Option<bool>,
    xfs: Vec<u16>,
    pub(super) sheet_names: Vec<String>,
    cells: Vec<(u32, DateCell)>,
}

impl Collector {
    pub(super) fn global_record(&mut self, id: u16, data: &[u8]) -> Result<(), Error> {
        match id {
            0x0022 => {
                if data.len() != 2 || self.date1904.is_some() {
                    return Err(invalid("Expected one valid BIFF8 Date1904 declaration"));
                }
                self.date1904 = match le_u16(data, 0) {
                    Some(0) => Some(false),
                    Some(1) => Some(true),
                    _ => return Err(invalid("Invalid BIFF8 Date1904 declaration")),
                };
            }
            0x00e0 => {
                if data.len() != 20 || self.xfs.len() > usize::from(u16::MAX) {
                    return Err(invalid("Invalid BIFF8 XF record or XF index range"));
                }
                // The cell references this XF's stored ifmt. Inheritance controls
                // updates to that field when an editor changes the parent style.
                self.xfs.push(u16::from_le_bytes([data[2], data[3]]));
            }
            0x0085 if data.len() < 8 => return Err(invalid("Incomplete BIFF8 BoundSheet8 record")),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn number(
        &mut self,
        (sheet, row, column): CellAddress,
        xf: u16,
        serial: f64,
        formula_cache: bool,
    ) -> Result<(), Error> {
        let Some(&number_format_id) = self.xfs.get(usize::from(xf)) else {
            return Ok(());
        };
        if !BUILTIN_FORMATS.contains(&number_format_id) || !serial.is_finite() {
            return Ok(());
        }
        if self.cells.len() >= MAX_DATE_CELLS {
            return Err(limit("XLS date cell count exceeds its budget"));
        }
        let normalized = iso_date(
            serial,
            self.date1904.unwrap_or(false),
            number_format_id == 22,
        );
        self.cells.push((
            sheet,
            DateCell {
                row: u32::from(row) + 1,
                column: column + 1,
                serial,
                number_format_id,
                source: if formula_cache {
                    "formula_cache"
                } else {
                    "stored_number"
                },
                reason: normalized.as_ref().err().copied(),
                iso: normalized.ok(),
            },
        ));
        Ok(())
    }

    fn finish(mut self) -> Dates {
        let mut sheets: Vec<_> = self
            .sheet_names
            .into_iter()
            .enumerate()
            .map(|(index, name)| DateSheet {
                index: index as u32 + 1,
                name,
                cells: Vec::new(),
            })
            .collect();
        self.cells
            .sort_by_key(|(sheet, cell)| (*sheet, cell.row, cell.column));
        for (sheet, cell) in self.cells {
            if let Some(target) = sheets.get_mut(sheet as usize) {
                target.cells.push(cell);
            }
        }
        Dates {
            date_system: if self.date1904 == Some(true) {
                "1904"
            } else {
                "1900"
            },
            date_system_source: if self.date1904.is_some() {
                "workbook_declared"
            } else {
                "default_1900"
            },
            sheets,
        }
    }
}

fn limit(message: &str) -> Error {
    Error {
        code: "security_rejected",
        message: message.into(),
        exit_code: 4,
    }
}

fn leap(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn days_before_year(year: u32) -> u32 {
    let y = year - 1;
    y * 365 + y / 4 - y / 100 + y / 400
}

fn iso_date(serial: f64, date1904: bool, date_time: bool) -> Result<String, &'static str> {
    let (epoch, minimum, maximum) = if date1904 {
        (1904, 0.0, 2_957_004.0)
    } else {
        (1900, 1.0, 2_958_466.0)
    };
    if !(minimum..maximum).contains(&serial) {
        return Err("serial_out_of_range");
    }
    let whole = serial.floor() as u32;
    if !date1904 && whole == 60 {
        return Err("excel_fictitious_1900_02_29");
    }
    let elapsed = if date1904 {
        whole
    } else if whole < 60 {
        whole - 1
    } else {
        whole - 2
    };
    let day_number = days_before_year(epoch) + elapsed;
    // Locate the year by its first day. At most 13 comparisons across the
    // entire four-digit calendar range, regardless of the source serial.
    let (mut lo, mut hi) = (epoch, 10_000);
    while hi - lo > 1 {
        let year = (lo + hi) / 2;
        if days_before_year(year) <= day_number {
            lo = year;
        } else {
            hi = year;
        }
    }
    let mut day = day_number - days_before_year(lo);
    let month_lengths = [
        31,
        if leap(lo) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1;
    for length in month_lengths {
        if day < length {
            break;
        }
        day -= length;
        month += 1;
    }
    let day = day + 1;
    if !date_time {
        return Ok(format!("{lo:04}-{month:02}-{day:02}"));
    }
    // Keep the calendar date of the stored serial, with no timezone or
    // rounding into another day. Retain the full serial for more precision.
    let seconds = ((serial.fract() * 86_400.0).floor() as u32).min(86_399);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    Ok(format!(
        "{lo:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}"
    ))
}

pub fn extract(policy: &Policy, path: &Path) -> DateReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-legacy-xls";
    report.fidelity = "built_in_date_formats_only";
    let result = (|| {
        let file = policy.open(path)?;
        let max = policy.max_bytes.min(MAX_INPUT_BYTES);
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        if size > max {
            return Err(limit("XLS input exceeds the byte budget"));
        }
        let mut bytes = Vec::new();
        file.take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(Error::io)?;
        report.input.bytes_probed = bytes.len();
        if bytes.len() as u64 > max {
            return Err(limit("XLS input exceeds the actual read byte budget"));
        }
        let cfb = Cfb::open(bytes)?;
        if cfb.stream("EncryptedPackage").is_some() || cfb.stream("EncryptionInfo").is_some() {
            return Err(encrypted());
        }
        let stream = cfb
            .stream("Workbook")
            .or_else(|| cfb.stream("Book"))
            .ok_or_else(|| unsupported("Expected an OLE2 workbook with a BIFF8 stream"))?;
        let workbook = cfb.stream_bytes(stream)?;
        let mut collector = Collector::default();
        read_xls(&workbook, Some(&mut collector))?;
        report.input.detected_format = Some(Format::LegacySpreadsheet);
        report.input.evidence = Some("bounded_ole2_stream_parse");
        Ok(collector.finish())
    })();
    let xls_dates = match result {
        Ok(dates) => {
            report.status = "success";
            report.exit_code = 0;
            report.notices.push(Diagnostic { code: "xls_date_format_scope".into(), message: "Only built-in calendar date formats 14–17 and 22 are reported. Custom formats and time-only formats are omitted. Formula values are stored caches.".into() });
            Some(dates)
        }
        Err(error) => {
            super::fail(&mut report, error);
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    DateReport { report, xls_dates }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(out: &mut Vec<u8>, kind: u16, body: &[u8]) {
        out.extend(kind.to_le_bytes());
        out.extend((body.len() as u16).to_le_bytes());
        out.extend(body);
    }

    #[test]
    fn the_shared_biff_reader_uses_each_numeric_records_own_xf() {
        let mut workbook = Vec::new();
        record(&mut workbook, 0x0809, &[0, 6, 5, 0]);
        record(&mut workbook, 0x0022, &[1, 0]);
        let mut date = [0; 20];
        date[2] = 14;
        record(&mut workbook, 0x00e0, &date);
        date[2] = 22;
        record(&mut workbook, 0x00e0, &date);
        record(&mut workbook, 0x00e0, &[0; 20]);
        let offset = workbook.len() + 4;
        record(&mut workbook, 0x0085, b"\0\0\0\0\0\0\x04\0Book");
        record(&mut workbook, 0x000a, &[]);
        let start = workbook.len() as u32;
        workbook[offset..offset + 4].copy_from_slice(&start.to_le_bytes());
        record(&mut workbook, 0x0809, &[0, 6, 16, 0]);
        let mut number = [0; 14];
        number[6..].copy_from_slice(&1.0_f64.to_le_bytes());
        record(&mut workbook, 0x0203, &number);
        let mut rk = [0; 10];
        rk[2] = 1;
        rk[4] = 1;
        rk[6..].copy_from_slice(&((2_u32 << 2) | 2).to_le_bytes());
        record(&mut workbook, 0x027e, &rk);
        let mut mul_rk = vec![0, 0, 2, 0];
        for (xf, serial) in [(0_u16, 3_u32), (2, 4)] {
            mul_rk.extend(xf.to_le_bytes());
            mul_rk.extend(((serial << 2) | 2).to_le_bytes());
        }
        mul_rk.extend(3_u16.to_le_bytes());
        record(&mut workbook, 0x00bd, &mul_rk);
        let mut formula = [0; 22];
        formula[2] = 4;
        formula[4] = 1;
        formula[6..14].copy_from_slice(&5.5_f64.to_le_bytes());
        record(&mut workbook, 0x0006, &formula);
        record(&mut workbook, 0x000a, &[]);

        let mut collector = Collector::default();
        assert!(read_xls(&workbook, Some(&mut collector))
            .unwrap()
            .is_empty());
        let dates = collector.finish();
        assert_eq!(dates.date_system, "1904");
        assert_eq!(dates.date_system_source, "workbook_declared");
        assert_eq!(dates.sheets[0].name, "Book");
        let cells = &dates.sheets[0].cells;
        let values: Vec<_> = cells
            .iter()
            .map(|c| (c.column, c.serial, c.iso.as_deref()))
            .collect();
        assert_eq!(
            values,
            [
                (1, 1.0, Some("1904-01-02")),
                (2, 2.0, Some("1904-01-03T00:00:00")),
                (3, 3.0, Some("1904-01-04")),
                (5, 5.5, Some("1904-01-06T12:00:00")),
            ]
        );
        assert_eq!(cells[3].source, "formula_cache");
        assert_eq!(
            super::super::xls_text(&workbook).unwrap()[0].text,
            "1\t2\t3\t4\t5.5\n"
        );
    }

    #[test]
    fn both_excel_epochs_and_leap_compatibility_are_explicit() {
        for (serial, date1904, date_time, expected) in [
            (1.0, false, false, "1900-01-01"),
            (59.0, false, false, "1900-02-28"),
            (61.0, false, false, "1900-03-01"),
            (0.0, true, false, "1904-01-01"),
            (59.5, true, true, "1904-02-29T12:00:00"),
            (40_729.0, false, false, "2011-07-05"),
            (39_267.0, true, false, "2011-07-05"),
            (2_958_465.75, false, true, "9999-12-31T18:00:00"),
            (2_957_003.0, true, false, "9999-12-31"),
        ] {
            assert_eq!(iso_date(serial, date1904, date_time).unwrap(), expected);
        }
        assert_eq!(
            iso_date(60.5, false, true),
            Err("excel_fictitious_1900_02_29")
        );
        assert_eq!(iso_date(0.0, false, false), Err("serial_out_of_range"));
        assert_eq!(
            iso_date(2_957_004.0, true, false),
            Err("serial_out_of_range")
        );
    }

    #[test]
    fn raw_values_and_builtin_formats_are_retained_without_guessing() {
        let mut collector = Collector {
            sheet_names: vec!["日期".into()],
            xfs: vec![14, 22, 164, 20],
            ..Default::default()
        };
        for (column, xf, serial, cached) in [
            (0, 0, 60.25, false),
            (1, 1, 61.5, true),
            (2, 2, 61.5, false),
            (3, 3, 61.5, false),
        ] {
            collector
                .number((0, 0, column), xf, serial, cached)
                .unwrap();
        }
        let dates = collector.finish();
        assert_eq!(dates.date_system_source, "default_1900");
        let cells = &dates.sheets[0].cells;
        assert_eq!(cells.len(), 2);
        assert_eq!(
            (cells[0].row, cells[0].column, cells[0].serial),
            (1, 1, 60.25)
        );
        assert_eq!(cells[0].reason, Some("excel_fictitious_1900_02_29"));
        assert_eq!(cells[1].source, "formula_cache");
        assert_eq!(cells[1].iso.as_deref(), Some("1900-03-01T12:00:00"));
    }
}
