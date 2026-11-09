//! In-memory ZIP writer for package fixtures used by unit tests.
//!
//! ODF and EPUB are ZIP packages, so their tests need a real archive rather than
//! a hand-written byte string. Entry order and the `mimetype` compression method
//! are preserved because both matter to the format.
use std::io::Write;

pub(crate) fn package(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in entries {
        let method = if *name == "mimetype" {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(method)
            .last_modified_time(zip::DateTime::default());
        writer.start_file(*name, options).expect("fixture entry");
        writer.write_all(data).expect("fixture payload");
    }
    writer.finish().expect("fixture archive").into_inner()
}
