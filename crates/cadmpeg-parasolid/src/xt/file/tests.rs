// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the transmit-file preamble reader.

use super::{
    after_header, has_banner, read, write, PreambleEntry, PreambleError, TransmitFileForm,
};
use crate::test_support::transmit::transmit_file_preamble;

/// The preamble followed by the first stream bytes.
fn file(format: &str, newline: &str) -> Vec<u8> {
    let mut bytes = transmit_file_preamble(format, newline);
    bytes.extend_from_slice(b"PS\0\0");
    bytes
}

#[test]
fn an_lf_preamble_states_the_binary_stream_start() {
    let bytes = file("binary", "\n");
    let preamble = read(&bytes).expect("the preamble frames");
    assert_eq!(preamble.form, TransmitFileForm::Binary);
    assert_eq!(&bytes[preamble.stream_start..], b"PS\0\0");
    assert!(preamble.noncanonical_lines.is_empty());
    let value = |key: &[u8]| {
        preamble
            .entries
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| entry.value)
    };
    assert_eq!(value(b"SCH"), Some(b"SCH_999_999".as_slice()));
    assert_eq!(value(b"USFLD_SIZE"), Some(b"0".as_slice()));
}

#[test]
fn a_header_without_banner_lines_ends_after_its_end_of_header_line() {
    for (filling, newline) in [("***", "\n"), ("***", "\r\n"), ("", "\n"), (" text", "\n")] {
        let header = format!("**PART3;\n**END_OF_HEADER{filling}{newline}");
        let bytes = [header.as_bytes(), b"PS\0\0"].concat();
        assert_eq!(
            after_header(&bytes),
            Some((header.len(), filling.as_bytes()))
        );
    }
    assert_eq!(after_header(b"**PART3;\n**END_OF_HEADER***"), None);
}

#[test]
fn a_cr_lf_preamble_states_the_same_entries() {
    let lf = file("binary", "\n");
    let crlf = file("binary", "\r\n");
    let lf_preamble = read(&lf).expect("the LF preamble frames");
    let crlf_preamble = read(&crlf).expect("the CR LF preamble frames");
    assert_eq!(crlf_preamble.form, TransmitFileForm::Binary);
    assert_eq!(crlf_preamble.entries, lf_preamble.entries);
    assert_eq!(&crlf[crlf_preamble.stream_start..], b"PS\0\0");
}

#[test]
fn entries_keep_their_section_numbers() {
    let bytes = file("binary", "\n");
    let preamble = read(&bytes).expect("the preamble frames");
    let parts: Vec<(u32, &[u8])> = preamble
        .entries
        .iter()
        .map(|entry| (entry.part, entry.key))
        .collect();
    assert_eq!(
        parts,
        [
            (1, b"MC".as_slice()),
            (1, b"FORMAT".as_slice()),
            (1, b"GUISE".as_slice()),
            (2, b"SCH".as_slice()),
            (2, b"USFLD_SIZE".as_slice()),
        ]
    );
}

#[test]
fn format_text_names_the_text_form() {
    let bytes = file("text", "\n");
    assert_eq!(
        read(&bytes).expect("the preamble frames").form,
        TransmitFileForm::Text
    );
}

#[test]
fn another_format_value_is_undeclared() {
    let bytes = file("other", "\n");
    assert_eq!(
        read(&bytes).expect("the preamble frames").form,
        TransmitFileForm::Undeclared
    );
}

#[test]
fn a_missing_end_of_header_line_is_refused() {
    let mut bytes = transmit_file_preamble("binary", "\n");
    let end = bytes.len() - 81;
    bytes.truncate(end);
    bytes.extend_from_slice(b"PS\0\0\n");
    assert_eq!(read(&bytes), Err(PreambleError::EndOfHeaderMissing));
}

#[test]
fn a_different_banner_is_refused() {
    let mut bytes = file("binary", "\n");
    bytes[2] = b'X';
    assert!(!has_banner(&bytes));
    assert_eq!(read(&bytes), Err(PreambleError::BannerMismatch));
}

#[test]
fn a_line_outside_the_entry_grammar_is_noncanonical() {
    let mut bytes = transmit_file_preamble("binary", "\n");
    let at = bytes.len() - 81;
    bytes.splice(at..at, b"free text\n".iter().copied());
    let preamble = read(&bytes).expect("the preamble frames");
    assert_eq!(preamble.noncanonical_lines, [at]);
}

#[test]
fn a_written_preamble_frames_back_with_its_entries() {
    let entries = [
        PreambleEntry {
            part: 1,
            key: b"FORMAT",
            value: b"binary",
        },
        PreambleEntry {
            part: 1,
            key: b"SITE",
            value: b"",
        },
        PreambleEntry {
            part: 2,
            key: b"SCH",
            value: b"SCH_999_13006",
        },
    ];
    let mut bytes = write(&entries);
    let stream_start = bytes.len();
    bytes.extend_from_slice(b"PS\0\0");
    let preamble = read(&bytes).expect("the written preamble frames");
    assert_eq!(preamble.form, TransmitFileForm::Binary);
    assert_eq!(preamble.entries, entries);
    assert!(preamble.noncanonical_lines.is_empty());
    assert_eq!(preamble.stream_start, stream_start);
    assert!(bytes.windows(9).any(|window| window == b"**PART3;\n"));
}
