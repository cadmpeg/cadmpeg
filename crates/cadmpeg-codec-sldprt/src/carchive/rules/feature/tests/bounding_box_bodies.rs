use crate::carchive::rules::feature::bbox;
use crate::test_support::carchive::declaration;
use crate::test_support::carchive::read_with_classes;
use std::collections::HashMap;

fn bytes(count: u16) -> Vec<u8> {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    for value in [0.0_f64, 0.0, 0.0, 0.01] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 14]);
    bytes.extend(9_u16.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(count.to_le_bytes());
    for _ in 0..count {
        bytes.extend(declaration("moCompSolidBody_c"));
        bytes.extend(declaration("moUnitComponent_c"));
        bytes.extend([2, 0, 0, 0]);
        bytes.extend([0; 39]);
        bytes.extend([0xff; 16]);
        bytes.extend([0; 20]);
        bytes.extend([0; 2]);
    }
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(103_u32.to_le_bytes());
    for value in [27_u32, 109, 53, 1] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes
}

#[test]
fn bounding_box_body_list_rejects_short_bodies_and_large_identifier_counts() {
    let mut bytes = bytes(1);
    let ids_at = bytes.len() - 26;
    bytes[ids_at..ids_at + 4].copy_from_slice(&4097_u32.to_le_bytes());
    for bytes in [&bytes[..], &bytes[..bytes.len() - 35]] {
        read_with_classes(bytes, HashMap::new(), 2, Some(16000), |reader| {
            assert!(bbox(reader).is_err());
            assert!(reader.native_body_lists.is_empty());
        });
    }
}
