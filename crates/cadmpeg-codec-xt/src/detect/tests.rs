// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the preamble source attributes.

use cadmpeg_parasolid::test_support::transmit::transmit_file_preamble;
use cadmpeg_parasolid::xt::file::read;

use super::preamble_metadata;
use crate::loss::XtLossCode;

/// The fixture preamble with `line` inserted after the section line `section`.
fn preamble_with(section: &str, line: &str) -> Vec<u8> {
    let bytes = transmit_file_preamble("binary", "\n");
    let head = format!("{section}\n");
    let at = bytes
        .windows(head.len())
        .position(|window| window == head.as_bytes())
        .expect("the fixture preamble states the section")
        + head.len();
    let mut edited = bytes[..at].to_vec();
    edited.extend_from_slice(line.as_bytes());
    edited.push(b'\n');
    edited.extend_from_slice(&bytes[at..]);
    edited
}

#[test]
fn a_key_in_two_sections_keeps_the_value_of_each_section() {
    let bytes = preamble_with("**PART2;", "MC=second;");
    let (attributes, _) = preamble_metadata(&read(&bytes).unwrap());
    assert_eq!(
        attributes.get("preamble.1.MC").map(String::as_str),
        Some("fixture")
    );
    assert_eq!(
        attributes.get("preamble.2.MC").map(String::as_str),
        Some("second")
    );
    assert_eq!(
        attributes.get("preamble.2.SCH").map(String::as_str),
        Some("SCH_999_999")
    );
}

#[test]
fn a_key_repeated_in_one_section_keeps_each_value() {
    let bytes = preamble_with("**PART1;", "MC=first;");
    let (attributes, _) = preamble_metadata(&read(&bytes).unwrap());
    assert_eq!(
        attributes.get("preamble.1.MC").map(String::as_str),
        Some("first")
    );
    assert_eq!(
        attributes.get("preamble.1.MC#2").map(String::as_str),
        Some("fixture")
    );
    assert_eq!(attributes.len(), 6);
}

/// Preamble text that is not clean stays in its attribute without the control
/// characters, and each repair is charged.
#[test]
fn preamble_text_with_controls_or_foreign_bytes_is_repaired_with_a_loss() {
    let mut bytes = preamble_with("**PART2;", "FILE=pa\trt;");
    let at = bytes
        .windows(b"pa\trt".len())
        .position(|window| window == b"pa\trt")
        .expect("the inserted line");
    bytes[at] = 0xe9;
    let (attributes, losses) = preamble_metadata(&read(&bytes).unwrap());
    assert_eq!(
        attributes.get("preamble.2.FILE").map(String::as_str),
        Some("\u{fffd}art")
    );
    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .all(|loss| loss.code == XtLossCode::HeaderMetadataNoncanonical.kind()));
}
