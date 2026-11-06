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
            // This branch only handles ASCII, so at most three decimal digits.
            let mut entity = [0u8; 6];
            entity[5] = b';';
            let mut start = 5;
            let mut value = ch as u8;
            loop {
                start -= 1;
                entity[start] = b'0' + value % 10;
                value /= 10;
                if value == 0 {
                    break;
                }
            }
            start -= 2;
            entity[start] = b'&';
            entity[start + 1] = b'#';
            append(std::str::from_utf8(&entity[start..]).expect("ASCII character entity"))?;
        } else {
            append(ch.encode_utf8(&mut [0; 4]))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_match_decimal_reference_and_preserve_plain_text() {
        let text: String = (1..=127).map(char::from).collect();
        let mut chunks = Vec::new();
        cell(&text, |chunk| {
            chunks.push(chunk.to_owned());
            Ok(())
        })
        .unwrap();
        let expected: Vec<String> = text
            .chars()
            .map(|ch| {
                if ch.is_ascii_punctuation() || ch.is_ascii_control() {
                    format!("&#{};", ch as u32)
                } else {
                    ch.to_string()
                }
            })
            .collect();
        assert_eq!(chunks, expected);
        for text in ["", "Hello 123", "é雪😀\u{10ffff}"] {
            let mut output = String::new();
            cell(text, |chunk| {
                output.push_str(chunk);
                Ok(())
            })
            .unwrap();
            assert_eq!(output, text);
        }
    }

    #[test]
    fn entity_budget_failure_is_atomic_and_stops_callbacks() {
        // Exercise one-, two-, and three-digit entities and multibyte UTF-8.
        for (text, expected) in [
            ("\u{1}", "&#1;"),
            ("*", "&#42;"),
            ("\u{7f}", "&#127;"),
            ("😀", "😀"),
        ] {
            for limit in 0..=expected.len() {
                let mut output = String::new();
                let mut calls = 0;
                let result = cell(text, |chunk| {
                    calls += 1;
                    if chunk.len() > limit - output.len() {
                        return Err(Error::security("test output budget"));
                    }
                    output.push_str(chunk);
                    Ok(())
                });
                assert_eq!(calls, 1);
                assert_eq!(result.is_ok(), limit == expected.len());
                assert_eq!(output, if result.is_ok() { expected } else { "" });
            }
        }
        let mut calls = 0;
        assert!(cell("*after", |_| {
            calls += 1;
            Err(Error::security("test output budget"))
        })
        .is_err());
        assert_eq!(calls, 1);
    }

    #[test]
    fn nul_still_fails_before_emitting_it_or_later_characters() {
        let mut output = String::new();
        assert!(cell("a\0z", |chunk| {
            output.push_str(chunk);
            Ok(())
        })
        .is_err());
        assert_eq!(output, "a");
    }
}
