// SPDX-License-Identifier: Apache-2.0

use super::read;

fn text(bytes: &mut Vec<u8>, value: &str) {
    let units = u8::try_from(value.encode_utf16().count()).expect("short test string");
    bytes.extend([0xff, 0xfe, 0xff, units]);
    for unit in value.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
}

fn data(size: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    text(&mut bytes, "Hole Dia.");
    text(&mut bytes, "Hole Depth");
    for value in [200u32, 1, 0] {
        bytes.extend(value.to_le_bytes());
    }
    for value in ["ANSI Metric", "Drill sizes", size] {
        text(&mut bytes, value);
    }
    bytes
}

#[test]
fn catalogue_fields_keep_their_designations() {
    let bytes = data("6.0");
    let value = read(&bytes).unwrap();
    assert_eq!(value.standard.as_str(), "ANSI Metric");
    assert_eq!(value.kind.unwrap().as_str(), "Drill sizes");
    assert_eq!(
        value.size,
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(
            cadmpeg_core::nonblank_literal!("6.0")
        ))
    );
    for end in 0..bytes.len() {
        assert!(read(&bytes[..end]).is_none());
    }
}

#[test]
fn conflicting_catalogues_remain_unread() {
    let mut bytes = data("6.0");
    bytes.extend(data("8.0"));
    assert!(read(&bytes).is_none());
}
