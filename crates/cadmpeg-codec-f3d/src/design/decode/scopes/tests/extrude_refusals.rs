// SPDX-License-Identifier: Apache-2.0
//! The reason that an Extrude prologue gives when its layout refuses it.

use super::super::extrude::exact_extrude_prologue_with_canonical_length;
use crate::layout::legacy_class_338_two_sided_distance_extrude_frame as class_338;
use crate::loss::F3dLossCode;
use crate::test_support::write_indexed_header;

#[test]
fn a_refused_prologue_names_the_check_and_the_frame_of_its_own_layout() {
    let refused = |operation: u32| {
        let mut bytes = vec![0; class_338::LEN + 11];
        write_indexed_header(&mut bytes, *b"338", 90);
        bytes[class_338::OPERATION..class_338::OPERATION + 4]
            .copy_from_slice(&operation.to_le_bytes());
        let loss = exact_extrude_prologue_with_canonical_length(
            &bytes,
            0,
            class_338::LEN,
            "338",
            "262",
            class_338::REFERENCE_COUNT,
            &(1..=10).collect::<Vec<_>>(),
        )
        .expect_err("a prologue without extents")
        .loss();
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureExtrudePrologueUnparsed.kind()
        );
        assert!(
            loss.message.contains("frame of class 338/262"),
            "{}",
            loss.message
        );
        loss.message
    };
    assert!(refused(9).contains("operation, direction, Boolean"));
    assert!(refused(2).contains("extent layout"));
}
