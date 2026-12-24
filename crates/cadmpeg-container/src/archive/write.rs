// SPDX-License-Identifier: Apache-2.0
//! Options of a written ZIP member.

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, System};

/// The options of a member of `method` whose header is the same on each machine.
///
/// The `zip` crate takes the made-by system from the host, and the time from
/// the clock where it can. Here the system is Unix and the time is the first
/// one that ZIP can state.
pub fn member_options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(DateTime::default())
        .system(System::Unix)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write as _};

    use cadmpeg_core::decode::View;

    use super::member_options;

    #[test]
    fn a_written_member_states_unix_and_the_first_time() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("a", member_options(zip::CompressionMethod::Stored))
            .expect("start the member");
        zip.write_all(b"x").expect("write the member");
        let bytes = zip.finish().expect("finish the archive").into_inner();
        let central = cadmpeg_core::bytes::find(&bytes, b"PK\x01\x02").expect("directory");
        let word = |offset| View::u16_le_at(&bytes, central + offset).expect("header");
        assert_eq!(word(4) >> 8, 3, "made-by system");
        assert_eq!([word(12), word(14)], [0, 0x0021], "time and date");
    }
}
