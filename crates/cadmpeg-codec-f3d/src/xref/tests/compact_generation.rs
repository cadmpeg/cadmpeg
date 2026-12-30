// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::{local_reference, lp_utf16};
use cadmpeg_test_support::bytes::push_lp;

pub(super) fn carrier(
    role: &str,
    attributes_present: bool,
    transform: Option<[[f64; 4]; 4]>,
) -> Vec<u8> {
    let target = || {
        let mut reference = vec![1];
        reference.extend_from_slice(&3_u64.to_le_bytes());
        reference.push(1);
        reference.extend_from_slice(&71_u64.to_le_bytes());
        reference.push(0);
        push_lp(&mut reference, "E03784ED-5E19-4E14-B9F2-3B07017018CD");
        reference.push(0);
        reference
    };
    let mut bytes = Vec::new();
    push_lp(&mut bytes, "380");
    bytes.extend_from_slice(&10_u64.to_le_bytes());
    push_lp(&mut bytes, "");
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend(target());
    bytes.extend_from_slice(&9_u32.to_le_bytes());
    bytes.push(u8::from(attributes_present));
    if attributes_present {
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    }
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    lp_utf16(&mut bytes, "11111111-2222-3333-4444-555555555555");
    lp_utf16(&mut bytes, "66666666-7777-8888-9999-aaaaaaaaaaaa");
    bytes.push(0);
    bytes.extend(target());
    bytes.push(u8::from(transform.is_none()));
    if let Some(matrix) = transform {
        for value in matrix.into_iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    lp_utf16(&mut bytes, role);
    bytes.push(0);
    bytes.extend(local_reference(7));
    bytes
}

#[test]
fn compact_legacy_placements_require_complete_equal_targets_and_rigid_matrix() {
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let matrix = cadmpeg_ir::transform::Transform::identity().rows();
    let valid = carrier(role, false, Some(matrix));
    for end in 0..valid.len() {
        assert!(super::super::compact_legacy_placement_details(&valid[..end]).is_none());
    }
    let details = super::super::compact_legacy_placement_details(&valid).unwrap();
    let mut refused = Vec::new();
    let mut zero_owner = valid.clone();
    let owner = zero_owner.len() - 10;
    zero_owner[owner..owner + 8].copy_from_slice(&0_u64.to_le_bytes());
    refused.push(zero_owner);
    let mut zero_ordinal = valid.clone();
    let ordinal = crate::layout::legacy_attributed_external_placement_prefix::LEN + 1;
    zero_ordinal[ordinal..ordinal + 4].copy_from_slice(&0_u32.to_le_bytes());
    refused.push(zero_ordinal);
    let mut unequal = valid.clone();
    let repeated = details.transform_offset.unwrap() - 60;
    unequal[repeated..repeated + 8].copy_from_slice(&4_u64.to_le_bytes());
    refused.push(unequal);
    let mut reflection = valid.clone();
    let matrix_at = details.transform_offset.unwrap();
    reflection[matrix_at..matrix_at + 8].copy_from_slice(&(-1.0_f64).to_le_bytes());
    refused.push(reflection);
    let mut extra = valid;
    extra.push(0);
    refused.push(extra);
    for frame in refused {
        let decoded = crate::F3dCodec
            .decode(
                &mut std::io::Cursor::new(super::document_with_placement(role, frame)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .filter(|loss| {
                    loss.code == crate::loss::F3dLossCode::XrefPlacementUndecoded.kind()
                })
                .count(),
            1
        );
    }
}
