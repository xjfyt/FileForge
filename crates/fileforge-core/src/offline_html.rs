//! Shared inert HTML primitives for bounded Office text conversions.
use crate::Error;
pub(crate) const PREFIX: &str = "<!doctype html>\n<html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\"><title>FileForge document</title><style>p{white-space:pre-wrap}td{vertical-align:top}</style></head><body>\n";
pub(crate) const SUFFIX: &str = "</body></html>\n";
pub(crate) fn append(out: &mut String, value: &str, limit: usize) -> Result<(), Error> {
    if value.len() > limit.saturating_sub(out.len()) {
        return Err(Error::security(
            "Office HTML exceeds output byte budget; no HTML emitted",
        ));
    }
    out.push_str(value);
    Ok(())
}
pub(crate) fn paragraph(out: &mut String, text: &str, limit: usize) -> Result<(), Error> {
    append(out, "<p>", limit)?;
    for ch in text.chars() {
        let mut bytes = [0; 4];
        let escaped = match ch {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\'' => "&#39;",
            '\r' => "&#13;",
            c if (c as u32) < 0x20 && c != '\n' && c != '\t' => {
                return Err(Error::security(
                    "Unsupported HTML control character; no HTML emitted",
                ));
            }
            c => c.encode_utf8(&mut bytes),
        };
        append(out, escaped, limit)?;
    }
    append(out, "</p>\n", limit)
}
pub(crate) fn table(
    out: &mut String,
    rows: &[Vec<Vec<String>>],
    limit: usize,
) -> Result<(), Error> {
    append(out, "<table><tbody>\n", limit)?;
    for row in rows {
        append(out, "<tr>", limit)?;
        for cell in row {
            append(out, "<td>", limit)?;
            for text in cell {
                paragraph(out, text, limit)?;
            }
            append(out, "</td>", limit)?;
        }
        append(out, "</tr>\n", limit)?;
    }
    append(out, "</tbody></table>\n", limit)?;
    Ok(())
}
