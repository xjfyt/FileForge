//! Allocation-free validation of untrusted worker response bytes, NOT PDF parsing.
//! Declarations prove neither actual page coverage nor parser fidelity. Strict execution
//! remains unavailable. Transport must independently bound input before buffering.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub wire_bytes: usize,
    pub document_pages: u32,
    pub page_text_bytes: usize,
    pub total_text_bytes: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    All,
    Inclusive { first: u32, last: u32 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    WireLimit,
    Truncated,
    Magic,
    InvalidRange,
    PageLimit,
    RangeMismatch,
    PageOrder,
    TextLimit,
    Utf8,
    InvalidRecord,
    NeedsOcr(u32),
    DecodeFailure(u32),
    BudgetFailure(u32),
    TrailingBytes,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Page<'a> {
    Text { number: u32, text: &'a str },
    Blank { number: u32 },
}
#[derive(Debug)]
pub struct ValidatedResponse<'a> {
    records: &'a [u8],
    total_pages: u32,
    first: u32,
    last: u32,
    text_bytes: usize,
}
impl<'a> ValidatedResponse<'a> {
    pub fn declared_total_pages(&self) -> u32 {
        self.total_pages
    }
    pub fn declared_range(&self) -> (u32, u32) {
        (self.first, self.last)
    }
    pub fn text_bytes(&self) -> usize {
        self.text_bytes
    }
    pub fn pages(&self) -> Pages<'a> {
        Pages {
            bytes: self.records,
        }
    }
}
pub struct Pages<'a> {
    bytes: &'a [u8],
}
impl<'a> Iterator for Pages<'a> {
    type Item = Page<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.bytes.is_empty() {
            return None;
        }
        // Only validate() constructs this immutable borrowed view.
        let number = take_u32(&mut self.bytes).expect("validated page");
        let kind = take(&mut self.bytes, 1).expect("validated kind")[0];
        let len = take_u32(&mut self.bytes).expect("validated length") as usize;
        let payload = take(&mut self.bytes, len).expect("validated payload");
        Some(if kind == 0 {
            Page::Blank { number }
        } else {
            Page::Text {
                number,
                text: std::str::from_utf8(payload).expect("validated UTF-8"),
            }
        })
    }
}
fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Result<&'a [u8], Error> {
    let part = bytes.get(..n).ok_or(Error::Truncated)?;
    *bytes = &bytes[n..];
    Ok(part)
}
fn take_u32(bytes: &mut &[u8]) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(
        take(bytes, 4)?.try_into().map_err(|_| Error::Truncated)?,
    ))
}

/// Wire: PFX1 + LE u32(total,first,last,count), then count records
/// LE u32(page) + u8(kind) + LE u32(length) + payload. No trailing bytes.
/// Kinds: 0 confirmed-blank declaration, 1 text, 2 OCR, 3 decode error, 4 budget error.
/// Entire response rejected on a failure record, never partial success.
/// No allocation, copying, file access, parser invocation or trust elevation occurs.
pub fn validate<'a>(
    mut bytes: &'a [u8],
    requested: Range,
    limits: Limits,
) -> Result<ValidatedResponse<'a>, Error> {
    if bytes.len() > limits.wire_bytes {
        return Err(Error::WireLimit);
    }
    if take(&mut bytes, 4)? != b"PFX1" {
        return Err(Error::Magic);
    }
    let total = take_u32(&mut bytes)?;
    let first = take_u32(&mut bytes)?;
    let last = take_u32(&mut bytes)?;
    let count = take_u32(&mut bytes)?;
    if total == 0 || total > limits.document_pages {
        return Err(Error::PageLimit);
    }
    let (wanted_first, wanted_last) = match requested {
        Range::All => (1, total),
        Range::Inclusive { first, last } if first > 0 && first <= last && last <= total => {
            (first, last)
        }
        _ => return Err(Error::InvalidRange),
    };
    if first != wanted_first || last != wanted_last || count != last - first + 1 {
        return Err(Error::RangeMismatch);
    }
    // Reject impossible count before any traversal; no count-based Vec allocation.
    let minimum = usize::try_from(count)
        .ok()
        .and_then(|n| n.checked_mul(9))
        .ok_or(Error::Truncated)?;
    if minimum > bytes.len() {
        return Err(Error::Truncated);
    }
    let records = bytes;
    let mut text_bytes = 0usize;
    for index in 0..count {
        let page = take_u32(&mut bytes)?;
        if page != first + index {
            return Err(Error::PageOrder);
        }
        let kind = take(&mut bytes, 1)?[0];
        let len = usize::try_from(take_u32(&mut bytes)?).map_err(|_| Error::TextLimit)?;
        if len > limits.page_text_bytes {
            return Err(Error::TextLimit);
        }
        text_bytes = text_bytes
            .checked_add(len)
            .filter(|n| *n <= limits.total_text_bytes)
            .ok_or(Error::TextLimit)?;
        let payload = take(&mut bytes, len)?;
        match kind {
            0 if len == 0 => (),
            1 if len > 0 => {
                std::str::from_utf8(payload).map_err(|_| Error::Utf8)?;
            }
            2..=4 if len == 0 => {
                return Err(match kind {
                    2 => Error::NeedsOcr(page),
                    3 => Error::DecodeFailure(page),
                    _ => Error::BudgetFailure(page),
                })
            }
            _ => return Err(Error::InvalidRecord),
        }
    }
    if !bytes.is_empty() {
        return Err(Error::TrailingBytes);
    }
    Ok(ValidatedResponse {
        records,
        total_pages: total,
        first,
        last,
        text_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn limits() -> Limits {
        Limits {
            wire_bytes: 4096,
            document_pages: 8,
            page_text_bytes: 16,
            total_text_bytes: 24,
        }
    }
    fn wire(total: u32, first: u32, last: u32, records: &[(u32, u8, &[u8])]) -> Vec<u8> {
        let mut b = b"PFX1".to_vec();
        for n in [total, first, last, records.len() as u32] {
            b.extend(n.to_le_bytes());
        }
        for (page, kind, payload) in records {
            b.extend(page.to_le_bytes());
            b.push(*kind);
            b.extend((payload.len() as u32).to_le_bytes());
            b.extend(*payload);
        }
        b
    }
    fn error(b: &[u8]) -> Error {
        validate(b, Range::All, limits()).unwrap_err()
    }
    #[test]
    fn valid_unicode_blank_and_borrowed_output() {
        let b = wire(2, 1, 2, &[(1, 1, "雪😀".as_bytes()), (2, 0, b"")]);
        let r = validate(&b, Range::All, limits()).unwrap();
        assert_eq!(r.declared_total_pages(), 2);
        assert_eq!(r.declared_range(), (1, 2));
        assert_eq!(r.text_bytes(), 7);
        let pages: Vec<_> = r.pages().collect();
        assert_eq!(
            pages,
            vec![
                Page::Text {
                    number: 1,
                    text: "雪😀"
                },
                Page::Blank { number: 2 }
            ]
        );
        if let Page::Text { text, .. } = pages[0] {
            assert_eq!(text.as_ptr(), b[29..].as_ptr());
        }
    }
    #[test]
    fn truncation_at_every_byte_and_trailing_data() {
        let b = wire(2, 1, 2, &[(1, 1, b"x"), (2, 0, b"")]);
        for end in 0..b.len() {
            assert!(validate(&b[..end], Range::All, limits()).is_err());
        }
        let mut b = b;
        b.push(0);
        assert_eq!(error(&b), Error::TrailingBytes);
    }
    #[test]
    fn no_partial_success_on_any_page_failure() {
        for (kind, expected) in [
            (2, Error::NeedsOcr(2)),
            (3, Error::DecodeFailure(2)),
            (4, Error::BudgetFailure(2)),
        ] {
            assert_eq!(
                error(&wire(2, 1, 2, &[(1, 1, b"present"), (2, kind, b"")])),
                expected
            );
        }
    }
    #[test]
    fn duplicate_missing_out_of_order_and_false_ranges() {
        for records in [
            vec![(1, 0, &b""[..]), (1, 0, &b""[..])],
            vec![(2, 0, &b""[..]), (1, 0, &b""[..])],
        ] {
            assert_eq!(error(&wire(2, 1, 2, &records)), Error::PageOrder);
        }
        assert_eq!(error(&wire(2, 1, 2, &[(1, 0, b"")])), Error::RangeMismatch);
        assert_eq!(error(&wire(2, 2, 2, &[(2, 0, b"")])), Error::RangeMismatch);
        let b = wire(3, 2, 3, &[(2, 0, b""), (3, 0, b"")]);
        assert!(validate(&b, Range::Inclusive { first: 2, last: 3 }, limits()).is_ok());
        assert_eq!(
            validate(&b, Range::Inclusive { first: 0, last: 3 }, limits()).unwrap_err(),
            Error::InvalidRange
        );
        assert_eq!(
            validate(&b, Range::Inclusive { first: 2, last: 4 }, limits()).unwrap_err(),
            Error::InvalidRange
        );
    }
    #[test]
    fn malicious_lengths_counts_and_zero_page_declaration() {
        let mut b = wire(1, 1, 1, &[(1, 1, b"x")]);
        b[25..29].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(error(&b), Error::TextLimit);
        let mut b = wire(1, 1, 1, &[]);
        b[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(error(&b), Error::RangeMismatch);
        assert_eq!(error(&wire(0, 0, 0, &[])), Error::PageLimit);
        assert_eq!(error(&wire(u32::MAX, 1, u32::MAX, &[])), Error::PageLimit);
    }
    #[test]
    fn exact_budgets_and_over_by_one() {
        let b = wire(2, 1, 2, &[(1, 1, b"123456789012"), (2, 1, b"123456789012")]);
        let mut l = limits();
        l.wire_bytes = b.len();
        l.page_text_bytes = 12;
        assert!(validate(&b, Range::All, l).is_ok());
        l.wire_bytes -= 1;
        assert_eq!(validate(&b, Range::All, l).unwrap_err(), Error::WireLimit);
        l.wire_bytes = b.len();
        l.page_text_bytes = 11;
        assert_eq!(validate(&b, Range::All, l).unwrap_err(), Error::TextLimit);
        l.page_text_bytes = 12;
        l.total_text_bytes = 23;
        assert_eq!(validate(&b, Range::All, l).unwrap_err(), Error::TextLimit);
    }
    #[test]
    fn invalid_utf8_empty_text_unknown_kind_and_blank_payload() {
        assert_eq!(error(&wire(1, 1, 1, &[(1, 1, &[0xff])])), Error::Utf8);
        for (kind, text) in [
            (1, &b""[..]),
            (0, &b"x"[..]),
            (9, &b""[..]),
            (2, &b"reason"[..]),
        ] {
            assert_eq!(
                error(&wire(1, 1, 1, &[(1, kind, text)])),
                Error::InvalidRecord
            );
        }
        let mut b = wire(1, 1, 1, &[(1, 0, b"")]);
        b[0] = 0;
        assert_eq!(error(&b), Error::Magic);
    }
}

#[cfg(test)]
mod negative_controls {
    use super::*;
    #[test]
    fn enormous_count_with_permissive_limits_rejects_before_traversal() {
        let mut b = b"PFX1".to_vec();
        for n in [u32::MAX, 1, u32::MAX, u32::MAX] {
            b.extend(n.to_le_bytes());
        }
        let limits = Limits {
            wire_bytes: usize::MAX,
            document_pages: u32::MAX,
            page_text_bytes: usize::MAX,
            total_text_bytes: usize::MAX,
        };
        assert_eq!(
            validate(&b, Range::All, limits).unwrap_err(),
            Error::Truncated
        );
    }
    #[test]
    fn strict_still_refuses_before_worker_admission() {
        let s = crate::Supervisor::new(1).unwrap();
        let c = crate::Cancellation::default();
        c.cancel();
        for bytes in [
            &b""[..],
            &b"PFX1 forged worker declaration"[..],
            &b"not a PDF"[..],
        ] {
            assert_eq!(
                s.run(
                    crate::Mode::Strict,
                    crate::Format::Pdf,
                    bytes,
                    std::time::Duration::ZERO,
                    &c
                ),
                Err(crate::Error::SandboxUnavailable)
            );
            assert_eq!(s.active_workers(), 0);
        }
    }
    #[test]
    fn deterministic_malformed_byte_corpus_never_panics() {
        let limits = Limits {
            wire_bytes: 256,
            document_pages: 16,
            page_text_bytes: 64,
            total_text_bytes: 128,
        };
        let mut seed = 0x12345678u32;
        for n in 0..4096 {
            let mut bytes = vec![0u8; n % 257];
            for b in &mut bytes {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                *b = seed as u8;
            }
            if bytes.len() >= 4 && n % 2 == 0 {
                bytes[..4].copy_from_slice(b"PFX1");
            }
            let _ = validate(&bytes, Range::All, limits);
        }
    }
}
