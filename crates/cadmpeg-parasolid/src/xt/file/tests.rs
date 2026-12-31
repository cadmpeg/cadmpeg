// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the transmit-file preamble reader.

use std::borrow::Cow;

use super::{
    after_header, has_banner, read, write, PreambleEntry, PreambleError, TransmitFileForm,
};
use crate::test_support::transmit::transmit_file_preamble;

fn file(format: &str, newline: &str) -> Vec<u8> {
    let mut bytes = transmit_file_preamble(format, newline);
    bytes.extend_from_slice(b"PS\0\0");
    bytes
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
            key: Cow::Borrowed(b"FORMAT"),
            value: Cow::Borrowed(b"binary"),
        },
        PreambleEntry {
            part: 1,
            key: Cow::Borrowed(b"SITE"),
            value: Cow::Borrowed(b""),
        },
        PreambleEntry {
            part: 2,
            key: Cow::Borrowed(b"SCH"),
            value: Cow::Borrowed(b"SCH_999_13006"),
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

#[test]
fn wrapped_80_column_preamble_entries_unwrap_across_lf_and_crlf() {
    for newline in ["\n", "\r\n"] {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(
            b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**************************",
        );
        bytes.extend_from_slice(newline.as_bytes());
        bytes.extend_from_slice(
            b"**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789**************************",
        );
        bytes.extend_from_slice(newline.as_bytes());
        // Exactly 80 bytes each, splitting value ("4.1." + "3") and key ("F" + "ORMAT").
        let line1 =
            b"**PART1;MC=arch0;MC_MODEL=model;MC_ID=host.example;OS=Unix;OS_RELEASE=4.1.2.3.4.";
        let line2 =
            b"5;FRU=test_fru;APPL=unknown;SITE=example.site;USER=anon;GUISE=transmit;KEY=abc;F";
        let line3 = b"ORMAT=binary;FILE=abc.xmt_bin;DATE=1-jan-2000;";
        assert_eq!(line1.len(), 80);
        assert_eq!(line2.len(), 80);
        bytes.extend_from_slice(line1);
        bytes.extend_from_slice(newline.as_bytes());
        bytes.extend_from_slice(line2);
        bytes.extend_from_slice(newline.as_bytes());
        bytes.extend_from_slice(line3);
        bytes.extend_from_slice(newline.as_bytes());
        bytes.extend_from_slice(b"**PART2;SCH=SCH_500000_5059;USFLD_SIZE=0;");
        bytes.extend_from_slice(newline.as_bytes());
        bytes.extend_from_slice(b"**PART3;");
        bytes.extend_from_slice(newline.as_bytes());
        bytes.extend_from_slice(
            b"**END_OF_HEADER*****************************************************************",
        );
        bytes.extend_from_slice(newline.as_bytes());
        let stream_start = bytes.len();
        bytes.extend_from_slice(b"PS\0\0");

        let preamble = read(&bytes).expect("wrapped preamble frames");
        assert_eq!(preamble.form, TransmitFileForm::Binary);
        assert!(preamble.noncanonical_lines.is_empty());
        assert_eq!(preamble.stream_start, stream_start);
        assert_eq!(
            preamble
                .entries
                .iter()
                .find(|entry| entry.key.as_ref() == b"OS_RELEASE")
                .map(|entry| entry.value.as_ref()),
            Some(b"4.1.2.3.4.5".as_slice())
        );
        assert_eq!(
            preamble
                .entries
                .iter()
                .find(|entry| entry.key.as_ref() == b"FORMAT")
                .map(|entry| entry.value.as_ref()),
            Some(b"binary".as_slice())
        );
        assert_eq!(
            preamble
                .entries
                .iter()
                .find(|entry| entry.part == 2 && entry.key.as_ref() == b"SCH")
                .map(|entry| entry.value.as_ref()),
            Some(b"SCH_500000_5059".as_slice())
        );
    }
}

#[test]
fn standalone_semicolon_lines_are_ignored_without_noncanonical_loss() {
    let mut bytes = transmit_file_preamble("text", "\n");
    let at = bytes.find_part1_end();
    bytes.splice(at..at, b";\n;\n".iter().copied());
    let preamble = read(&bytes).expect("preamble with standalone semicolons frames");
    assert_eq!(preamble.form, TransmitFileForm::Text);
    assert!(preamble.noncanonical_lines.is_empty());
}

#[test]
fn short_unterminated_line_remains_noncanonical_and_does_not_join_next_line() {
    let mut bytes = transmit_file_preamble("binary", "\n");
    let at = bytes.len() - 81;
    bytes.splice(at..at, b"partial\nKEY=val;\n".iter().copied());
    let preamble = read(&bytes).expect("preamble frames");
    assert_eq!(preamble.noncanonical_lines, [at]);
    assert!(preamble
        .entries
        .iter()
        .any(|entry| entry.key.as_ref() == b"KEY" && entry.value.as_ref() == b"val"));
}

#[test]
fn entry_without_equals_and_star_prefixed_key_remain_noncanonical() {
    let mut bytes = transmit_file_preamble("binary", "\n");
    let at = bytes.len() - 81;
    bytes.splice(at..at, b"NOEQUALS;\n*STAR=1;\n".iter().copied());
    let preamble = read(&bytes).expect("preamble frames");
    assert_eq!(preamble.noncanonical_lines, [at, at + 10]);
}

#[test]
fn wrapped_line_followed_by_end_of_header_marks_unterminated_tail_noncanonical() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(
        b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**************************\n",
    );
    bytes.extend_from_slice(
        b"**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789**************************\n",
    );
    let at = bytes.len();
    let wrapped =
        b"**PART1;MC=arch0;OS=Unix;OS_RELEASE=4.1.2.3.4.5.6.7.8.9.10.11.12;FORMAT=text;XYZ";
    assert_eq!(wrapped.len(), 80);
    bytes.extend_from_slice(wrapped);
    bytes.push(b'\n');
    bytes.extend_from_slice(
        b"**END_OF_HEADER*****************************************************************\n",
    );
    let preamble = read(&bytes).expect("preamble frames");
    assert_eq!(preamble.form, TransmitFileForm::Text);
    assert_eq!(preamble.noncanonical_lines, [at]);
}

#[test]
fn guise_classifies_transmit_schema_journal_and_other() {
    use super::TransmitFileGuise;

    let replace_guise = |replacement: &[u8]| {
        let mut bytes = transmit_file_preamble("text", "\n");
        let needle = b"GUISE=transmit;\n";
        let at = bytes
            .windows(needle.len())
            .position(|window| window == needle)
            .expect("fixture contains GUISE=transmit;");
        bytes.splice(at..at + needle.len(), replacement.iter().copied());
        bytes
    };

    for (value, expected) in [
        ("transmit", TransmitFileGuise::Transmit),
        ("schema", TransmitFileGuise::Schema),
        ("journal", TransmitFileGuise::Journal),
        ("custom", TransmitFileGuise::Other),
    ] {
        let bytes = replace_guise(format!("GUISE={value};\n").as_bytes());
        let preamble = read(&bytes).expect("preamble frames");
        assert_eq!(preamble.guise(), expected, "guise={value}");
    }
    let without = replace_guise(b"");
    assert_eq!(
        read(&without).expect("preamble frames").guise(),
        TransmitFileGuise::Other
    );
}

trait FindPart1End {
    fn find_part1_end(&self) -> usize;
}

impl FindPart1End for Vec<u8> {
    fn find_part1_end(&self) -> usize {
        let marker = b"**PART1;\n";
        self.windows(marker.len())
            .position(|window| window == marker)
            .expect("**PART1; present")
            + marker.len()
    }
}
