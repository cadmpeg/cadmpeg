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

#[test]
fn a_refused_class_415_symmetric_prologue_names_its_frame() {
    use crate::layout::current_extrude_operation_fields as fields;
    use crate::layout::legacy_class_415_symmetric_extrude_prefix as symmetric;

    const OPERATION: usize = 28;
    const FRAME: usize = 447;
    let members = [41, 42, 43, 44, 45];
    let read = |marker: u8| {
        let mut bytes = vec![0; FRAME + 11];
        write_indexed_header(&mut bytes, *b"415", 90);
        let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
        put(symmetric::PREFIX_CONSTANT, &1_u32.to_le_bytes());
        put(symmetric::OPERATION_PREFIX_MARKER, &[marker]);
        for (field, value) in [
            (fields::OPERATION, 1_u32),
            (fields::DIRECTION, 3),
            (fields::FACE_EXTEND, 2),
        ] {
            put(OPERATION + field, &value.to_le_bytes());
        }
        put(OPERATION + fields::GEOMETRY_KIND, &[1]);
        put(
            OPERATION + fields::PROFILE_NORMAL + 16,
            &1.0_f64.to_le_bytes(),
        );
        let mut slot = OPERATION + fields::LEN;
        for target in [None, Some(41), Some(42), Some(43), None, Some(44), None] {
            let Some(target) = target else {
                slot += 1;
                continue;
            };
            put(slot, &[1]);
            put(slot + 1, &u32::to_le_bytes(target));
            slot += 11;
        }
        assert_eq!(slot, symmetric::FIRST_SIDE_EXTENT);
        put(symmetric::FIRST_SIDE_EXTENT, &1_u32.to_le_bytes());
        put(symmetric::SECOND_SIDE_EXTENT, &1_u32.to_le_bytes());
        exact_extrude_prologue_with_canonical_length(
            &bytes,
            0,
            FRAME,
            "415",
            "265",
            symmetric::REFERENCE_COUNT,
            &members,
        )
    };
    assert!(read(1).is_ok());
    let loss = read(0).expect_err("another prefix marker").loss();
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureExtrudePrologueUnparsed.kind()
    );
    assert!(
        loss.message.contains("447-byte frame of class 415/265")
            && loss.message.contains("padding of the frame"),
        "{}",
        loss.message
    );
}
