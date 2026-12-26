// SPDX-License-Identifier: Apache-2.0
//! The records of a unitless count: its parameter and its owner.

use super::*;
use crate::test_support::typed_reference_scopes::typed_reference;

/// f3d.md: the compact `00 + u32` envelope occurs with and without a variant.
#[test]
fn a_compact_count_owner_can_store_a_variant() {
    for (variant, stored) in [(None, [0, 0]), (Some(0), [1, 0]), (Some(1), [1, 1])] {
        let mut frame = compact_counted_parameter_owner_frame();
        frame[74..76].copy_from_slice(&stored);
        let parsed = parse_parameter_owner(&frame).expect("compact count owner");
        assert_eq!(parsed.variant, variant);
        assert_eq!(parsed.evaluated_value.get(), 6.0);
        let owner = parsed
            .into_record("Design/BulkStream.dat", 200)
            .expect("compact count owner record");
        assert_eq!(owner.evaluated_value_offset(), 240);
        assert_eq!(owner.evaluated_value().get(), 6.0);
    }
}

/// f3d.md: one flag byte can follow the variant, with plain and with typed
/// references.
#[test]
fn a_flag_byte_can_follow_the_variant_of_a_compact_count_owner() {
    for (variant, flag) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let mut plain = compact_counted_parameter_owner_frame();
        plain.splice(74..76, [1, variant, flag]);
        let mut typed = plain.clone();
        for (marker, target) in [(89, 12), (77, 46), (63, 12), (44, 45), (24, 12)] {
            let mut reference = Vec::new();
            typed_reference(&mut reference, target);
            typed.splice(marker..marker + 11, reference);
        }
        for (frame, length, value_offset) in [(plain, 100, 240), (typed, 300, 280)] {
            let owner = parse_parameter_owner(&frame)
                .expect("flagged count owner")
                .into_record("Design/BulkStream.dat", 200)
                .expect("flagged count owner record");
            assert_eq!(owner.frame_length(), length);
            assert_eq!(owner.evaluated_value_offset(), value_offset);
            assert_eq!(owner.evaluated_value().get(), 6.0);
        }
    }
}

/// f3d.md: the 14-byte zero-run parameter form of a value without a unit
/// stores an empty unit text.
#[test]
fn a_legacy_parameter_without_a_unit_is_read() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"281");
    bytes.extend_from_slice(&52_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(&9_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&50_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    lp_utf16(&mut bytes, "2");
    bytes.extend_from_slice(&[0; 5]);
    lp_utf16(&mut bytes, "countU");
    lp_utf16(&mut bytes, "");
    lp_utf16(&mut bytes, "d9");
    bytes.extend_from_slice(&2.0_f64.to_le_bytes());
    bytes.extend_from_slice(&[0, 1, 18, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

    let parameter = parse_design_parameter_record(&bytes).expect("unitless legacy parameter");
    assert_eq!(parameter.owner_record_index(), Some(50));
    assert_eq!(parameter.source_kind(), "countU");
    assert!(parameter.unit().is_none());
    assert_eq!(parameter.name(), "d9");
    assert_eq!(parameter.evaluated_value().get(), 2.0);
}
