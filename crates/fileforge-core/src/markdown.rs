//! Literal source-cell data for CommonMark/GFM, not a semantic trust boundary.
use crate::Error;
pub(crate) fn cell(
    text: &str,
    mut append: impl FnMut(&str) -> Result<(), Error>,
) -> Result<(), Error> {
    for ch in text.chars() {
        if ch == '\0' {
            return Err(Error::security(
                "Stored NUL cannot be represented faithfully in Markdown",
            ));
        }
        if ch.is_ascii_punctuation() || ch.is_ascii_control() {
            append(&format!("&#{};", ch as u32))?;
        } else {
            append(ch.encode_utf8(&mut [0; 4]))?;
        }
    }
    Ok(())
}
