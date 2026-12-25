// SPDX-License-Identifier: Apache-2.0
//! Typed-reference parameter scope tails and reference tables.

use crate::test_support::lp_utf16;
use crate::test_support::typed_reference_scopes::{parse, typed_reference, typed_scope_frame};
use cadmpeg_core::serde_erase::json;

#[test]
fn typed_scope_reads_the_wide_reference_table_and_196_byte_tail() {
    let scope = parse(&typed_scope_frame(5, "Sketch")).expect("typed scope");
    assert_eq!(
        scope.kind(),
        crate::records::feature::scope::DesignFeatureKind::Sketch
    );
    assert_eq!(
        scope.reference_members().values().collect::<Vec<_>>(),
        [&222, &234]
    );
    assert_eq!(scope.history_state_id(), Some(7));
    assert_eq!(scope.previous_history_state_id(), Some(5));
}

#[test]
fn typed_scope_tail_requires_its_typed_references() {
    let mut bytes = typed_scope_frame(5, "Sketch");
    let tail_reference = bytes.len() - 11 - 2 - 51;
    bytes[tail_reference + 9] = 35;
    assert!(parse(&bytes).is_none());
}

/// `frame` with a typed reference in the null reference slot that ends its
/// tail.
fn with_closing_reference(mut frame: Vec<u8>) -> Vec<u8> {
    let mut closing = Vec::new();
    typed_reference(&mut closing, 225);
    let slot = frame.len() - 11 - 2;
    frame.splice(slot..=slot, closing);
    frame
}

#[test]
fn a_typed_base_feature_tail_can_end_with_a_reference_to_its_paste_object() {
    let frame = with_closing_reference(typed_scope_frame(5, "Base Feature"));
    let scope = parse(&frame).expect("a typed Base Feature scope");
    assert_eq!(
        scope.kind(),
        crate::records::feature::scope::DesignFeatureKind::BaseFeature
    );
    assert_eq!(scope.history_state_id(), Some(7));
    assert_eq!(scope.previous_history_state_id(), Some(5));
    let flags = scope.tail_flags.expect("the timeline state");
    assert!(!flags.no_result && !flags.rolled_back);

    // The tail ends with a zero byte after the reference.
    let mut open = frame.clone();
    let last = open.len() - 11 - 1;
    open[last] = 1;
    assert!(parse(&open).is_none());
    // A tail of this length without a typed reference in the slot.
    let mut untyped = frame;
    let slot = untyped.len() - 11 - 1 - 51;
    untyped[slot] = 0;
    assert!(parse(&untyped).is_none());
    assert!(parse(&with_closing_reference(typed_scope_frame(5, "Sketch"))).is_none());
}

/// A typed-reference Extrude prologue: operation fields at offset 22, the
/// unit profile normal at offset 40, extent slots holding typed references,
/// and the one-sided distance extent pair.
#[test]
fn typed_extrude_prologue_reads_operation_at_22_and_wide_extent_slots() {
    use crate::records::feature::extrude::{
        DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue,
    };
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"320");
    bytes.extend_from_slice(&652u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 11]);
    for value in [2u32, 1, 2] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
    assert_eq!(bytes.len(), 40);
    for value in [0.0f64, 1.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 0]);
    typed_reference(&mut bytes, 701);
    typed_reference(&mut bytes, 702);
    bytes.push(0);
    typed_reference(&mut bytes, 703);
    bytes.push(0);
    let option_offset = bytes.len() + 9;
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let reference_count_at = bytes.len();
    let members = [701, 702, 703];
    let prologue = crate::design::decode::scopes::extrude::exact_typed_extrude_prologue(
        &bytes,
        0,
        reference_count_at,
        &members,
    )
    .expect("typed extrude prologue");
    let DesignExtrudePrologue::ReferenceAware {
        operation,
        operation_offset,
        extent,
        reference,
        ..
    } = prologue
    else {
        panic!("typed prologue is reference-aware");
    };
    assert_eq!(operation, DesignExtrudeOperation::Cut);
    assert_eq!(operation_offset, 22);
    assert_eq!(extent, DesignExtrudeExtent::OneSidedDistance);
    assert!(reference.is_none());
    assert_eq!(prologue.opaque_distance_word(), None);

    let parse_prologue = |bytes: &[u8]| {
        crate::design::decode::scopes::extrude::exact_typed_extrude_prologue(
            bytes,
            0,
            bytes.len(),
            &members,
        )
    };
    let mut opaque = bytes.clone();
    let word = 0x1234_abcd_u32;
    opaque[option_offset..option_offset + 4].copy_from_slice(&word.to_le_bytes());
    let prologue = parse_prologue(&opaque).expect("typed distance with an opaque word");
    assert_eq!(
        prologue.extent(),
        Some(DesignExtrudeExtent::OneSidedDistance)
    );
    let evidence = prologue.opaque_distance_word().unwrap();
    assert_eq!(evidence.value.get(), word);
    assert_eq!(evidence.byte_offset, u64::try_from(option_offset).unwrap());
    let mut wire = json::to_value(prologue).unwrap();
    assert_eq!(
        json::from_value::<DesignExtrudePrologue>(wire.clone()).unwrap(),
        prologue
    );
    wire["opaque_distance_word"]["value"] = cadmpeg_core::json!(0);
    assert!(json::from_value::<DesignExtrudePrologue>(wire).is_err());

    for (offset, value) in [(26, 2), (30, 1), (35, 0), (36, 1), (option_offset + 4, 1)] {
        let mut different = opaque.clone();
        different[offset] = value;
        assert!(parse_prologue(&different).is_none());
    }

    // The shifted form stores four more bytes before the operation.
    let mut shifted = opaque.clone();
    shifted.splice(20..22, [1, 0, 0, 0, 0, 0]);
    let prologue = parse_prologue(&shifted).expect("shifted typed distance with an opaque word");
    assert_eq!(
        prologue.extent(),
        Some(DesignExtrudeExtent::OneSidedDistance)
    );
    let evidence = prologue.opaque_distance_word().unwrap();
    assert_eq!(evidence.value.get(), word);
    assert_eq!(
        evidence.byte_offset,
        u64::try_from(option_offset + 4).unwrap()
    );
    for (offset, value) in [(30, 2), (34, 1), (39, 0), (40, 1), (option_offset + 8, 1)] {
        let mut different = shifted.clone();
        different[offset] = value;
        assert!(parse_prologue(&different).is_none());
    }

    // A plain eleven-byte slot reference is not admitted in the typed form.
    let mut plain_slot = bytes.clone();
    plain_slot[66 + 9] = 0;
    assert!(
        crate::design::decode::scopes::extrude::exact_typed_extrude_prologue(
            &plain_slot,
            0,
            reference_count_at,
            &members
        )
        .is_none()
    );

    // The shifted typed form stores u32 1 at offset 20 and moves the
    // operation fields to offset 26.
    let mut shifted = bytes[..20].to_vec();
    shifted.extend_from_slice(&1u32.to_le_bytes());
    shifted.extend_from_slice(&[0, 0]);
    shifted.extend_from_slice(&bytes[22..]);
    let prologue = crate::design::decode::scopes::extrude::exact_typed_extrude_prologue(
        &shifted,
        0,
        reference_count_at + 4,
        &members,
    )
    .expect("shifted typed extrude prologue");
    let DesignExtrudePrologue::ReferenceAware {
        operation,
        operation_offset,
        extent,
        ..
    } = prologue
    else {
        panic!("shifted typed prologue is reference-aware");
    };
    assert_eq!(operation, DesignExtrudeOperation::Cut);
    assert_eq!(operation_offset, 26);
    assert_eq!(extent, DesignExtrudeExtent::OneSidedDistance);
    shifted[20] = 2;
    assert!(
        crate::design::decode::scopes::extrude::exact_typed_extrude_prologue(
            &shifted,
            0,
            reference_count_at + 4,
            &members
        )
        .is_none()
    );
}

/// A typed-reference zero-body Base Feature: the class-409 zero-body prefix
/// with a typed shared-metadata reference at offset 32, the null GUID, the
/// one-entry typed reference table, and the 196-byte typed tail.
fn typed_zero_body_base_feature_frame() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"364");
    bytes.extend_from_slice(&226u32.to_le_bytes());
    bytes.resize(20, 0);
    bytes.push(1);
    bytes.resize(32, 0);
    typed_reference(&mut bytes, 342);
    bytes.resize(95, 0);
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    typed_reference(&mut bytes, 342);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    lp_utf16(&mut bytes, "Base Feature");
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 15]);
    typed_reference(&mut bytes, 341);
    bytes.extend_from_slice(&5u32.to_le_bytes());
    bytes.extend_from_slice(&64u32.to_le_bytes());
    bytes.extend_from_slice(&0.25f64.to_le_bytes());
    bytes.extend_from_slice(&64u32.to_le_bytes());
    typed_reference(&mut bytes, 340);
    bytes.extend_from_slice(&[0; 2]);
    typed_reference(&mut bytes, 339);
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"257");
    bytes.extend_from_slice(&226u32.to_le_bytes());
    bytes
}

#[test]
fn typed_zero_body_base_feature_reads_its_typed_metadata_reference() {
    use crate::records::feature::base_feature::DesignBaseFeatureConstruction;

    let bytes = typed_zero_body_base_feature_frame();
    let scope = parse(&bytes).expect("typed Base Feature scope");
    assert_eq!(scope.kind_offset(), 237);
    let construction = super::super::base_feature::exact_base_feature_construction(&bytes, &scope)
        .unwrap()
        .expect("typed zero-body Base Feature");
    let DesignBaseFeatureConstruction::ResultBodies {
        bodies,
        metadata_record,
        ..
    } = construction
    else {
        panic!("zero-body result form");
    };
    assert_eq!(metadata_record, 342);
    assert_eq!(bodies.iter().count(), 0);

    // A nonzero byte before the null GUID is not the zero-body form.
    let mut padded = bytes.clone();
    padded[90] = 1;
    let scope = parse(&padded).expect("typed Base Feature scope");
    assert!(
        super::super::base_feature::exact_base_feature_construction(&padded, &scope)
            .unwrap()
            .is_none()
    );
}

/// A symmetric typed-reference distance prologue whose tail holds
/// `measurement`, with or without a side-two taper reference, with the target
/// option `option`.
fn symmetric_typed_prologue(taper: bool, option: u32, measurement: u32) -> (Vec<u8>, usize) {
    typed_distance_prologue(22, [3, 2, 0], option, taper, measurement)
}

/// A typed-reference distance prologue with its operation at offset
/// `operation`, 22 or 26, and with `target_option` and a tail that ends with
/// `last`.
fn typed_distance_prologue(
    operation: usize,
    [direction, face_extend, second_side]: [u32; 3],
    target_option: u32,
    taper: bool,
    last: u32,
) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"320");
    bytes.extend_from_slice(&652u32.to_le_bytes());
    if operation == 26 {
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    } else {
        bytes.extend_from_slice(&[0; 11]);
    }
    assert_eq!(bytes.len(), operation);
    for value in [4u32, direction, face_extend] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
    for value in [0.0f64, 1.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 0]);
    typed_reference(&mut bytes, 701);
    typed_reference(&mut bytes, 702);
    bytes.push(0);
    typed_reference(&mut bytes, 703);
    bytes.push(0);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 5]);
    bytes.extend_from_slice(&target_option.to_le_bytes());
    bytes.extend_from_slice(&second_side.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    if taper {
        typed_reference(&mut bytes, 704);
    } else {
        bytes.push(0);
    }
    bytes.push(0);
    let last_offset = bytes.len();
    bytes.extend_from_slice(&last.to_le_bytes());
    (bytes, last_offset)
}

fn read_typed_prologue(
    bytes: &[u8],
    members: &[u32],
) -> Option<crate::records::feature::extrude::DesignExtrudePrologue> {
    crate::design::decode::scopes::extrude::exact_typed_extrude_prologue(
        bytes,
        0,
        bytes.len(),
        members,
    )
}

#[test]
fn typed_symmetric_extrude_prologue_reads_its_measurement_word() {
    use crate::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeMeasurement};
    let members = [701, 702, 703, 704];
    for taper in [false, true] {
        for (word, expected) in [
            (1, Some(DesignExtrudeMeasurement::WholeTravel)),
            (2, Some(DesignExtrudeMeasurement::EachSide)),
            (0, None),
            (3, None),
        ] {
            let (bytes, measurement_offset) = symmetric_typed_prologue(taper, 0, word);
            let prologue = crate::design::decode::scopes::extrude::exact_typed_extrude_prologue(
                &bytes,
                0,
                bytes.len(),
                &members,
            )
            .expect("symmetric typed extrude prologue");
            assert_eq!(
                prologue.extent(),
                Some(DesignExtrudeExtent::SymmetricDistance)
            );
            let tail = prologue.distance_tail();
            assert_eq!(tail.map(|tail| tail.measurement), expected);
            if let Some(tail) = tail {
                assert_eq!(
                    tail.measurement_offset,
                    u64::try_from(measurement_offset).unwrap()
                );
            }
        }
    }
}

#[test]
fn typed_symmetric_extrude_prologue_keeps_target_option_one_as_an_opaque_word() {
    use crate::records::feature::extrude::{DesignExtrudeMeasurement, DesignExtrudePrologue};
    for taper in [false, true] {
        for (last, measurement) in [
            (1, Some(DesignExtrudeMeasurement::WholeTravel)),
            (2, Some(DesignExtrudeMeasurement::EachSide)),
            (0, None),
            (3, None),
        ] {
            let (bytes, _) = symmetric_typed_prologue(taper, 1, last);
            let prologue = read_typed_prologue(&bytes, &[701, 702, 703, 704]);
            assert_eq!(
                prologue
                    .and_then(DesignExtrudePrologue::distance_tail)
                    .map(|tail| (tail.target_option, tail.measurement)),
                measurement.map(|measurement| (1, measurement))
            );
            assert_eq!(
                prologue
                    .and_then(DesignExtrudePrologue::opaque_distance_word)
                    .map(|word| word.value.get()),
                measurement.map(|_| 1)
            );
            assert_eq!(prologue.is_some(), measurement.is_some());
        }
    }
}

#[test]
fn a_typed_two_sided_distance_keeps_a_nonzero_target_option_or_last_word() {
    use crate::records::feature::extrude::DesignExtrudeExtent;
    let members = [701, 702, 703, 704];
    for operation in [22, 26] {
        let (bytes, last_offset) = typed_distance_prologue(operation, [2, 2, 1], 2, true, 2);
        let prologue = read_typed_prologue(&bytes, &members).expect("two-sided typed prologue");
        assert_eq!(
            prologue.extent(),
            Some(DesignExtrudeExtent::TwoSidedDistance)
        );
        assert!(prologue.distance_tail().is_none());
        let word = prologue.opaque_distance_word().expect("target option 2");
        assert_eq!(word.value.get(), 2);
        // Second-side value, six zeros, taper reference, and one zero.
        let target_option_offset = last_offset - (4 + 4 + 6 + 51 + 1);
        assert_eq!(
            word.byte_offset,
            u64::try_from(target_option_offset).unwrap()
        );

        for (face_extend, target_option, last) in [
            (2, 2, 0),
            (2, 2, 1),
            (2, 2, 3),
            (2, 3, 2),
            (2, 3, 3),
            (0, 2, 2),
        ] {
            let (bytes, _) =
                typed_distance_prologue(operation, [2, face_extend, 1], target_option, true, last);
            assert!(
                read_typed_prologue(&bytes, &members).is_none(),
                "face extend {face_extend}, target option {target_option}, last word {last}"
            );
        }
        assert!(
            read_typed_prologue(&bytes, &members[..3]).is_none(),
            "a taper outside the scope"
        );

        for (face_extend, taper, last) in [
            (0, true, 0),
            (0, false, 0),
            (2, true, 0),
            (0, true, 1),
            (0, false, 2),
            (2, true, 2),
            (2, false, 0x7a31_0c55),
        ] {
            let (bytes, last_offset) =
                typed_distance_prologue(operation, [2, face_extend, 1], 0, taper, last);
            let prologue = read_typed_prologue(&bytes, &members).expect("target option 0");
            assert_eq!(
                prologue.extent(),
                Some(DesignExtrudeExtent::TwoSidedDistance)
            );
            assert_eq!(
                prologue
                    .opaque_distance_word()
                    .map(|word| (word.value.get(), word.byte_offset)),
                (last != 0).then_some((last, u64::try_from(last_offset).unwrap()))
            );
        }
        let (bytes, _) = typed_distance_prologue(operation, [2, 0, 1], 0, true, 1);
        let prologue =
            read_typed_prologue(&bytes, &members[..3]).expect("a taper outside the scope");
        assert!(prologue.opaque_distance_word().is_none());
    }
}

#[test]
fn a_typed_one_sided_distance_keeps_a_nonzero_target_option_or_last_word() {
    use crate::records::feature::extrude::DesignExtrudeExtent;
    let members = [701, 702, 703];
    for operation in [22, 26] {
        for (face_extend, target_option, last, kept) in [
            (2, 0, 0, None),
            (2, 0, 2, Some((2, false))),
            (0, 0, 2, Some((2, false))),
            (2, 0, 0x7a31_0c55, Some((0x7a31_0c55, false))),
            (2, 868_581_616, 2, Some((868_581_616, true))),
        ] {
            let (bytes, last_offset) =
                typed_distance_prologue(operation, [1, face_extend, 0], target_option, false, last);
            let prologue = read_typed_prologue(&bytes, &members).expect("one-sided typed prologue");
            assert_eq!(
                prologue.extent(),
                Some(DesignExtrudeExtent::OneSidedDistance)
            );
            // Second-side value, six zeros, an absent taper slot, and one zero.
            let target_option_offset = last_offset - (4 + 4 + 6 + 1 + 1);
            assert_eq!(
                prologue
                    .opaque_distance_word()
                    .map(|word| (word.value.get(), word.byte_offset)),
                kept.map(|(value, in_target_option)| {
                    let at = if in_target_option {
                        target_option_offset
                    } else {
                        last_offset
                    };
                    (value, u64::try_from(at).unwrap())
                })
            );
        }
    }
}

#[test]
fn a_typed_symmetric_distance_keeps_an_opaque_word_beside_its_measurement() {
    use crate::records::feature::extrude::{
        DesignExtrudeExtent, DesignExtrudeMeasurement, DesignExtrudePrologue,
    };
    const WORD: u32 = 0x7a31_0c55;
    let members = [701, 702, 703, 704];
    for operation in [22, 26] {
        for (second_side, taper) in [(0, false), (1, true)] {
            for (last, measurement) in [
                (1, Some(DesignExtrudeMeasurement::WholeTravel)),
                (2, Some(DesignExtrudeMeasurement::EachSide)),
                (0, None),
                (3, None),
            ] {
                let (bytes, _) =
                    typed_distance_prologue(operation, [3, 2, second_side], WORD, taper, last);
                let prologue = read_typed_prologue(&bytes, &members);
                assert_eq!(
                    prologue
                        .and_then(DesignExtrudePrologue::distance_tail)
                        .map(|tail| tail.measurement),
                    measurement
                );
                assert_eq!(
                    prologue
                        .and_then(DesignExtrudePrologue::opaque_distance_word)
                        .map(|word| word.value.get()),
                    measurement.map(|_| WORD)
                );
                assert_eq!(
                    prologue.and_then(DesignExtrudePrologue::extent),
                    measurement.map(|_| DesignExtrudeExtent::SymmetricDistance)
                );
            }
        }
    }
}
