//! Isolated evaluation only: not a FileForge engine or security sandbox.
use std::io::{Read, Write};
const MAX_INPUT: u64 = 8 * 1024 * 1024;
const MAX_OUTPUT: usize = 4 * 1024 * 1024;

fn extract(bytes: &[u8], format: anydoc::Format) -> Result<String, String> {
    if bytes.len() as u64 > MAX_INPUT {
        return Err("input_limit".into());
    }
    // Use bytes, never reopen a caller-supplied path in the upstream library.
    let markdown = anydoc::to_markdown_bytes(bytes, format)
        .map_err(|error| format!("{}: {error}", error.code()))?;
    // This limits returned output, NOT peak allocation inside the parser.
    if markdown.len() > MAX_OUTPUT {
        return Err("output_limit".into());
    }
    Ok(markdown)
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 2 {
        return Err("usage: fileforge-anydoc-poc docx|pdf < trusted-fixture".into());
    }
    let format = match args[1].as_str() {
        "docx" => anydoc::Format::Docx,
        "pdf" => anydoc::Format::Pdf,
        _ => return Err("unsupported_format".into()),
    };
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read: {error}"))?;
    let markdown = extract(&bytes, format)?;
    std::io::stdout()
        .lock()
        .write_all(markdown.as_bytes())
        .map_err(|error| format!("write: {error}"))
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_input_before_parsing() {
        assert_eq!(
            extract(&vec![0; MAX_INPUT as usize + 1], anydoc::Format::Pdf),
            Err("input_limit".into())
        );
    }
    #[test]
    fn malformed_docx_is_not_success() {
        assert!(extract(b"PK invalid", anydoc::Format::Docx)
            .unwrap_err()
            .starts_with("malformed:"));
    }
}
