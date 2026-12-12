use super::favourite_handle::favourite_handle_head;
use super::{favhandle, read_object};
use crate::test_support::carchive::declaration;

fn view_block(rotated: bool) -> Vec<u8> {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    for value in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.3, 0.4, 0.6] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 8]);
    bytes.push(u8::from(rotated));
    if rotated {
        for value in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
            bytes.extend(value.to_le_bytes());
        }
    }
    for value in [0.2_f64, 0.5, 0.7, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0, 1, 0, 0, 0]);
    bytes
}

fn handle(version: u32, gap: usize, view: &[u8]) -> Vec<u8> {
    let empty = [0xff, 0xfe, 0xff, 0];
    let mut bytes = favourite_handle_head(40);
    if version >= 11000 {
        bytes.extend(empty);
    }
    bytes.extend(0x8880_u32.to_le_bytes());
    bytes.extend([0; 50 + 52]);
    bytes.extend(empty);
    bytes.extend(vec![0; gap]);
    bytes.extend(view);
    bytes
}

#[test]
fn a_complete_view_selects_the_twelve_byte_string_tail() {
    for version in [10000, 11000] {
        for rotated in [false, true] {
            let mut bytes = handle(version, 12, &view_block(rotated));
            let end = bytes.len();
            bytes.extend(declaration("suObList"));
            let (result, at) = read_object(&bytes, Some(version), favhandle);
            assert!(result.is_ok());
            assert_eq!(at, end);
        }
    }
}

#[test]
fn the_fourteen_byte_tail_keeps_its_complete_view() {
    for version in [10000, 11000] {
        let mut bytes = handle(version, 14, &view_block(true));
        let end = bytes.len();
        bytes.extend(declaration("suObList"));
        let (result, at) = read_object(&bytes, Some(version), favhandle);
        assert!(result.is_ok());
        assert_eq!(at, end);
    }
}

#[test]
fn an_incomplete_or_invalid_view_does_not_select_the_short_tail() {
    let view = view_block(true);
    for len in [0, 84, view.len() - 1] {
        let bytes = handle(11000, 12, &view[..len]);
        assert!(read_object(&bytes, Some(11000), favhandle).0.is_err());
    }
    let mut invalid = view;
    invalid[84] = 2;
    let bytes = handle(11000, 12, &invalid);
    assert!(read_object(&bytes, Some(11000), favhandle).0.is_err());
}

#[test]
fn the_short_tail_requires_zero_bytes_and_the_proved_version() {
    let mut bytes = handle(11000, 12, &view_block(true));
    let gap = bytes.len() - view_block(true).len() - 12;
    bytes[gap] = 1;
    assert!(read_object(&bytes, Some(11000), favhandle).0.is_err());
    let bytes = handle(12000, 12, &view_block(true));
    assert!(read_object(&bytes, Some(12000), favhandle).0.is_err());
}

#[test]
fn a_standard_view_keeps_its_boundary_when_a_shorter_candidate_also_matches() {
    let mut views = vec![0; 2];
    let mut standard = view_block(true);
    standard[..4].fill(0);
    views.extend(standard);
    // The shorter candidate at offset 0 needs its own eight zero bytes at +76.
    views[76..84].fill(0);
    views[109..117].copy_from_slice(&1.0_f64.to_le_bytes());
    views[117..122].copy_from_slice(&[0, 1, 0, 0, 0]);
    super::with_reader(&views, |reader| {
        assert_eq!(
            crate::carchive::rules::favhandle::favblock(reader, 0),
            Some(122)
        );
        assert_eq!(
            crate::carchive::rules::favhandle::favblock(reader, 2),
            Some(194)
        );
    });
    let mut bytes = handle(11000, 12, &views);
    let end = bytes.len();
    bytes.extend(declaration("suObList"));
    let (result, at) = read_object(&bytes, Some(11000), favhandle);
    assert!(result.is_ok());
    assert_eq!(at, end);
}
