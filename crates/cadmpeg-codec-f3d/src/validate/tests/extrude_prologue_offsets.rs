// SPDX-License-Identifier: Apache-2.0
//! Operation offsets and extent-slot spans of reference-aware Extrude scopes.

use super::super::parameter_scopes::{
    direct_extrude_operation_valid, extent_slot_expansion_valid, typed_extrude_anchor_valid,
};
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::extrude::{
    DesignExtrudeDistanceTail, DesignExtrudeExtent, DesignExtrudeMeasurement,
    DesignExtrudeOpaqueDistanceWord, DesignExtrudeOperation, DesignExtrudePrologue,
    DesignExtrudeStart,
};
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};
use crate::records::identity::ReferenceRun;
use crate::test_support::native_fixture::f3d_native_mut;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE_ID: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#0";

#[test]
fn plain_scope_starts_its_operation_at_23_24_26_27_or_28() {
    for operation in [123, 124, 126, 127, 128] {
        assert!(direct_extrude_operation_valid(100, false, operation));
    }
    for operation in [121, 122, 125, 129] {
        assert!(!direct_extrude_operation_valid(100, false, operation));
    }
}

#[test]
fn an_operation_can_follow_a_colour_block() {
    for operation in [320, 321, 322] {
        assert!(direct_extrude_operation_valid(100, false, operation));
    }
    assert!(direct_extrude_operation_valid(100, true, 320));
    for (typed, operation) in [(false, 319), (false, 323), (true, 321), (true, 322)] {
        assert!(!direct_extrude_operation_valid(100, typed, operation));
    }
}

#[test]
fn a_typed_prologue_reference_fixes_the_operation() {
    assert!(typed_extrude_anchor_valid(100, 126, 176));
    assert!(typed_extrude_anchor_valid(100, 122, 172));
    assert!(!typed_extrude_anchor_valid(100, 122, 176));
    assert!(!typed_extrude_anchor_valid(100, 126, 172));
}

/// A plain reference-aware Extrude scope whose operation fields start at
/// `operation_offset`, with seven absent extent slots and a one-sided
/// distance extent.
fn plain_one_sided_scope(operation_offset: u64) -> DesignParameterScope {
    let first_side = operation_offset + 49;
    let mut scope = DesignParameterScope::empty(SCOPE_ID, DesignFeatureKind::Extrude, 3970);
    scope.class_tag = "375".to_owned().try_into().unwrap();
    scope.paired_class_tag = "260".to_owned().try_into().unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 400;
            draft.paired_byte_offset = 400;
            draft.reference_count_offset = 200;
            draft.reference_members = ReferenceRun::from_columns(
                vec![11, 22, 33],
                vec![205, 216, 227],
                "reference_members",
            )
            .unwrap();
            draft.kind_offset = 245;
            draft.feature_ordinal_offset = 258;
            draft.payload = DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                extrude_prologue: Some(DesignExtrudePrologue::ReferenceAware {
                    reference: None,
                    operation: DesignExtrudeOperation::Join,
                    operation_offset,
                    direction_face_extend_values: [1, 2],
                    side_extent_discriminators: [1, 0],
                    side_extent_discriminator_offsets: [first_side, first_side + 13],
                    first_side_target_ordinal: None,
                    distance_tail: None,
                    opaque_distance_word: None,
                    extent: DesignExtrudeExtent::OneSidedDistance,
                    direction_face_extend_offsets: [operation_offset + 4, operation_offset + 8],
                    direction_reversed: false,
                    direction_reversed_offset: operation_offset + 12,
                    solid_operation: true,
                    solid_operation_offset: operation_offset + 13,
                    start: DesignExtrudeStart::ProfilePlane,
                    start_offset: operation_offset + 14,
                }),
                ..DesignExtrudeScope::default()
            }));
        })
        .unwrap();
    scope
}

fn has_invalid_frame(scope: DesignParameterScope) -> bool {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    {
        let mut native = f3d_native_mut(&mut ir);
        for record_index in scope
            .reference_members()
            .values()
            .copied()
            .chain(std::iter::once(scope.record_index))
        {
            native.design_record_headers.push(DesignRecordHeader {
                id: format!("{STREAM}:design-record-header#{record_index}"),
                record_index,
                class_tag: scope.class_tag.clone(),
                byte_offset: 0,
            });
        }
        native.design_parameter_scopes.push(scope);
    }
    crate::test_support::with_decode_context(|ctx| crate::validate::validate_native(ctx, &ir))
        .unwrap()
        .iter()
        .any(|finding| {
            finding.entity.as_deref() == Some(SCOPE_ID)
                && finding.message == "Fusion Design parameter scope has an invalid paired frame"
        })
}

#[test]
fn plain_scope_frame_rejects_operation_at_22_or_25() {
    assert!(!has_invalid_frame(plain_one_sided_scope(24)));
    assert!(!has_invalid_frame(plain_one_sided_scope(28)));
    for operation_offset in [22, 25] {
        assert!(has_invalid_frame(plain_one_sided_scope(operation_offset)));
    }
}

/// The opaque-word rule of the decoder also decides which frames are valid.
#[test]
fn plain_scope_frame_rejects_an_opaque_distance_word_at_23_only() {
    use crate::layout::current_extrude_non_target_extent_pair as pair;

    for (operation_offset, invalid) in [
        (23, true),
        (24, false),
        (26, false),
        (27, false),
        (28, false),
    ] {
        assert!(!has_invalid_frame(plain_one_sided_scope(operation_offset)));
        let mut scope = plain_one_sided_scope(operation_offset);
        scope
            .try_edit(|draft| {
                if let DesignScopePayload::Extrude(Some(extrude)) = &mut draft.payload {
                    if let Some(DesignExtrudePrologue::ReferenceAware {
                        opaque_distance_word,
                        side_extent_discriminator_offsets,
                        ..
                    }) = &mut extrude.extrude_prologue
                    {
                        *opaque_distance_word = Some(DesignExtrudeOpaqueDistanceWord {
                            value: std::num::NonZeroU32::new(0x1234_abcd).unwrap(),
                            byte_offset: side_extent_discriminator_offsets[0]
                                + cadmpeg_core::decode::u64_from_index(pair::TARGET_OPTION),
                        });
                    }
                }
            })
            .unwrap();
        assert_eq!(
            has_invalid_frame(scope),
            invalid,
            "operation at {operation_offset}"
        );
    }
}

/// A typed-reference Extrude scope with a distance prologue of direction and
/// face extension, side extents, extent, opaque word, and tail measurement.
fn typed_distance_scope(
    direction_face_extend: [u32; 2],
    side_extents: [u32; 2],
    form: DesignExtrudeExtent,
    word: u32,
    tail_measurement: Option<DesignExtrudeMeasurement>,
) -> DesignParameterScope {
    use crate::layout::current_extrude_non_target_extent_pair as pair;
    let mut scope = plain_one_sided_scope(24);
    let typed_operation = 22;
    let first_side = typed_operation + 49;
    let option_offset = first_side + cadmpeg_core::decode::u64_from_index(pair::TARGET_OPTION);
    scope
        .try_edit(|draft| {
            draft.frame_length = 1000;
            draft.paired_byte_offset = 1000;
            draft.reference_count_offset = 500;
            draft.reference_members = ReferenceRun::from_columns(
                vec![11, 22, 33],
                vec![505, 556, 607],
                "reference_members",
            )
            .unwrap();
            draft.kind_offset = 665;
            draft.feature_ordinal_offset = 1000
                - cadmpeg_core::decode::u64_from_index(
                    crate::layout::typed_reference_parameter_scope_tail::LEN,
                );
            draft.payload = DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                extrude_prologue: Some(DesignExtrudePrologue::ReferenceAware {
                    reference: None,
                    operation: DesignExtrudeOperation::Join,
                    operation_offset: typed_operation,
                    direction_face_extend_values: direction_face_extend,
                    side_extent_discriminators: side_extents,
                    side_extent_discriminator_offsets: [first_side, first_side + 13],
                    first_side_target_ordinal: None,
                    distance_tail: tail_measurement.map(|measurement| DesignExtrudeDistanceTail {
                        target_option: word,
                        target_option_offset: option_offset,
                        measurement,
                        measurement_offset: first_side + 25,
                    }),
                    opaque_distance_word: std::num::NonZeroU32::new(word).map(|value| {
                        DesignExtrudeOpaqueDistanceWord {
                            value,
                            byte_offset: option_offset,
                        }
                    }),
                    extent: form,
                    direction_face_extend_offsets: [typed_operation + 4, typed_operation + 8],
                    direction_reversed: false,
                    direction_reversed_offset: typed_operation + 12,
                    solid_operation: true,
                    solid_operation_offset: typed_operation + 13,
                    start: DesignExtrudeStart::ProfilePlane,
                    start_offset: typed_operation + 14,
                }),
                ..DesignExtrudeScope::default()
            }));
        })
        .unwrap();
    scope
}

#[test]
fn typed_scope_frame_takes_the_opaque_distance_words_of_the_decoder() {
    use DesignExtrudeExtent::{SymmetricDistance, TwoSidedDistance};
    use DesignExtrudeMeasurement::EachSide;
    const WORD: u32 = 0x1234_abcd;
    for (direction_face_extend, side_extents, form, word, tail_measurement, invalid) in [
        ([2, 2], [1, 1], TwoSidedDistance, 0, None, false),
        ([2, 2], [1, 1], TwoSidedDistance, 2, None, false),
        ([2, 2], [1, 1], TwoSidedDistance, 3, None, true),
        ([2, 0], [1, 1], TwoSidedDistance, 2, None, true),
        (
            [3, 2],
            [1, 0],
            SymmetricDistance,
            WORD,
            Some(EachSide),
            false,
        ),
        (
            [3, 2],
            [1, 1],
            SymmetricDistance,
            WORD,
            Some(EachSide),
            false,
        ),
        ([3, 2], [1, 0], SymmetricDistance, WORD, None, true),
    ] {
        assert_eq!(
            has_invalid_frame(typed_distance_scope(
                direction_face_extend,
                side_extents,
                form,
                word,
                tail_measurement,
            )),
            invalid,
            "{direction_face_extend:?} {side_extents:?} word {word}"
        );
    }
}

#[test]
fn typed_scope_frame_takes_an_opaque_word_at_the_end_of_a_distance() {
    use DesignExtrudeExtent::{OneSidedDistance, SymmetricDistance, TwoSidedDistance};
    let two_sided = ([2, 0], [1, 1], TwoSidedDistance);
    for ((direction_face_extend, side_extents, form), place, invalid) in [
        (two_sided, 25, false),
        (two_sided, 75, false),
        (two_sided, 24, true),
        (two_sided, 76, true),
        (([2, 2], [1, 1], TwoSidedDistance), 25, false),
        (([1, 2], [1, 0], OneSidedDistance), 25, false),
        (([1, 0], [1, 0], OneSidedDistance), 25, false),
        (([1, 2], [1, 0], OneSidedDistance), 24, true),
        (([3, 2], [1, 1], SymmetricDistance), 25, true),
    ] {
        let mut scope = typed_distance_scope(direction_face_extend, side_extents, form, 0, None);
        scope
            .try_edit(|draft| {
                if let DesignScopePayload::Extrude(Some(extrude)) = &mut draft.payload {
                    if let Some(DesignExtrudePrologue::ReferenceAware {
                        side_extent_discriminator_offsets: [first_side, _],
                        opaque_distance_word,
                        ..
                    }) = &mut extrude.extrude_prologue
                    {
                        *opaque_distance_word = Some(DesignExtrudeOpaqueDistanceWord {
                            value: std::num::NonZeroU32::MIN,
                            byte_offset: *first_side + place,
                        });
                    }
                }
            })
            .unwrap();
        assert_eq!(
            has_invalid_frame(scope),
            invalid,
            "{direction_face_extend:?} {side_extents:?} place {place}"
        );
    }
}

/// An eleven-byte-reference scope takes the word of a symmetric distance only
/// with two side extents.
#[test]
fn plain_scope_frame_takes_an_opaque_word_of_a_symmetric_distance_with_two_extents() {
    use crate::layout::current_extrude_non_target_extent_pair as pair;
    for (word, second_extent, invalid) in [
        (None, 0, false),
        (Some(0x1234_abcd), 0, true),
        (Some(0x1234_abcd), 1, false),
    ] {
        let mut scope = plain_one_sided_scope(24);
        scope
            .try_edit(|draft| {
                if let DesignScopePayload::Extrude(Some(extrude)) = &mut draft.payload {
                    if let Some(DesignExtrudePrologue::ReferenceAware {
                        direction_face_extend_values,
                        side_extent_discriminators,
                        side_extent_discriminator_offsets,
                        distance_tail,
                        opaque_distance_word,
                        extent,
                        ..
                    }) = &mut extrude.extrude_prologue
                    {
                        let first_side = side_extent_discriminator_offsets[0];
                        let option_offset =
                            first_side + cadmpeg_core::decode::u64_from_index(pair::TARGET_OPTION);
                        *direction_face_extend_values = [3, 2];
                        side_extent_discriminators[1] = second_extent;
                        *extent = DesignExtrudeExtent::SymmetricDistance;
                        *distance_tail = Some(DesignExtrudeDistanceTail {
                            target_option: 0,
                            target_option_offset: option_offset,
                            measurement: DesignExtrudeMeasurement::EachSide,
                            measurement_offset: first_side + 25,
                        });
                        *opaque_distance_word =
                            word.and_then(std::num::NonZeroU32::new).map(|value| {
                                DesignExtrudeOpaqueDistanceWord {
                                    value,
                                    byte_offset: option_offset,
                                }
                            });
                    }
                }
            })
            .unwrap();
        assert_eq!(has_invalid_frame(scope), invalid);
    }
}

#[test]
fn scope_frame_rejects_side_controls_that_its_extents_cannot_store() {
    use crate::records::feature::extrude::DesignExtrudeSideControls;

    let with = |extent: DesignExtrudeExtent, value: u32, first: u32| {
        let mut scope = plain_one_sided_scope(28);
        let Some(DesignExtrudePrologue::ReferenceAware {
            side_extent_discriminators,
            extent: stored,
            ..
        }) = scope.extrude_prologue_mut()
        else {
            panic!("a reference-aware prologue");
        };
        *side_extent_discriminators = [value, 0];
        *stored = extent;
        scope
            .extrude_mut()
            .expect("an Extrude scope")
            .extrude_side_controls = Some(DesignExtrudeSideControls {
            first,
            ..DesignExtrudeSideControls::default()
        });
        scope
    };
    let through_all = DesignExtrudeExtent::OneSidedThroughAll;
    assert!(!has_invalid_frame(with(through_all, 4, 2)));
    assert!(has_invalid_frame(with(through_all, 4, 3)));
    assert!(has_invalid_frame(with(
        DesignExtrudeExtent::OneSidedDistance,
        1,
        2
    )));
}

#[test]
fn scope_frame_rejects_a_target_word_on_a_side_without_a_target() {
    use crate::records::feature::extrude::DesignExtrudeTargetWords;

    for (first_extent, extent, invalid) in [
        (2, DesignExtrudeExtent::OneSidedToFace, false),
        (1, DesignExtrudeExtent::OneSidedDistance, true),
    ] {
        let mut scope = plain_one_sided_scope(28);
        let terminal_extent = scope.reference_count_offset() - 4;
        let Some(DesignExtrudePrologue::ReferenceAware {
            side_extent_discriminators,
            side_extent_discriminator_offsets,
            extent: stored,
            ..
        }) = scope.extrude_prologue_mut()
        else {
            panic!("a reference-aware prologue");
        };
        *side_extent_discriminators = [first_extent, 0];
        if first_extent == 2 {
            side_extent_discriminator_offsets[1] = terminal_extent;
        }
        *stored = extent;
        let extrude = scope.extrude_mut().expect("an Extrude scope");
        extrude.extrude_target_words = Some(DesignExtrudeTargetWords {
            first: Some(2),
            second: None,
        });
        assert_eq!(has_invalid_frame(scope), invalid);
    }
}

#[test]
fn scope_frame_rejects_an_opposed_normal_at_another_offset() {
    use crate::records::feature::extrude::opposed_normal::DesignExtrudeOpposedNormal;

    for (behind_operation, invalid) in [(18, false), (17, true)] {
        let mut scope = plain_one_sided_scope(28);
        let operation = scope
            .extrude_prologue()
            .expect("an Extrude prologue")
            .operation_offset();
        let extrude = scope.extrude_mut().expect("an Extrude scope");
        extrude.extrude_opposed_normal = Some(DesignExtrudeOpposedNormal {
            normal: cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0),
            normal_offset: operation + behind_operation,
            caps: None,
        });
        assert_eq!(has_invalid_frame(scope), invalid);
    }
}

#[test]
fn typed_scope_starts_its_operation_at_22_or_26() {
    assert!(direct_extrude_operation_valid(100, true, 122));
    assert!(direct_extrude_operation_valid(100, true, 126));
    for operation in [121, 123, 125, 127, 128] {
        assert!(!direct_extrude_operation_valid(100, true, operation));
    }
}

#[test]
fn operation_offset_overflow_is_refused() {
    assert!(!direct_extrude_operation_valid(u64::MAX, false, 27));
    assert!(!direct_extrude_operation_valid(u64::MAX, true, 21));
}

#[test]
fn plain_slots_widen_the_span_by_ten_bytes() {
    for slots in 0..=7 {
        assert!(extent_slot_expansion_valid(false, 10 * slots));
    }
    assert!(!extent_slot_expansion_valid(false, 80));
    assert!(!extent_slot_expansion_valid(false, 5));
    assert!(!extent_slot_expansion_valid(false, 50 + 1));
}

#[test]
fn typed_slots_widen_the_span_by_fifty_bytes() {
    for slots in 0..=7 {
        assert!(extent_slot_expansion_valid(true, 50 * slots));
    }
    assert!(!extent_slot_expansion_valid(true, 400));
    assert!(!extent_slot_expansion_valid(true, 10));
    assert!(!extent_slot_expansion_valid(true, 149));
}

#[test]
fn class_349_reference_aware_prefix_keeps_its_frame_rule() {
    use crate::layout::class_349_two_sided_through_all_extrude_frame as layout;
    use crate::records::feature::extrude::DesignExtrudePrologueReference;

    let mut scope = plain_one_sided_scope(37);
    scope.class_tag = "349".to_owned().try_into().unwrap();
    scope.paired_class_tag = "262".to_owned().try_into().unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = cadmpeg_core::decode::u64_from_index(layout::LEN);
            draft.paired_byte_offset = draft.frame_length;
            draft.reference_count_offset =
                cadmpeg_core::decode::u64_from_index(layout::REFERENCE_COUNT);
            draft.reference_members =
                ReferenceRun::unlocated(vec![11, 22, 33, 44, 55, 66, 77, 88, 99, 111, 122]);
            draft.layout_fixture_references();
            draft.feature_ordinal_offset =
                cadmpeg_core::decode::u64_from_index(layout::FEATURE_ORDINAL);
            if let DesignScopePayload::Extrude(Some(extrude)) = &mut draft.payload {
                if let Some(DesignExtrudePrologue::ReferenceAware {
                    reference,
                    start,
                    side_extent_discriminator_offsets,
                    ..
                }) = &mut extrude.extrude_prologue
                {
                    *reference = Some(DesignExtrudePrologueReference {
                        record_index: 11,
                        record_index_offset: 26,
                        type_guid: None,
                        trailing_zero_count: 7,
                        operation_prefix_marker_offset: None,
                    });
                    *start = DesignExtrudeStart::FromFace;
                    *side_extent_discriminator_offsets = [126, 139];
                }
            }
        })
        .unwrap();
    assert!(!has_invalid_frame(scope));
}
