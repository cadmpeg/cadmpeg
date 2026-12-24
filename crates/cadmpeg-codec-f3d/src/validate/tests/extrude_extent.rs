// SPDX-License-Identifier: Apache-2.0
//! Extrude extents carried by fixed scalar lanes.

use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use crate::records::feature::fixed_parameters::{
    DesignFixedExtrudeDistance, DesignFixedExtrudeParameters, DesignFixedExtrudeScalar,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const CONFLICT: &str =
    "Fusion Design Extrude start or extent conflicts with its parameters and face operands";

fn distance(
    value: f64,
    record_index: u32,
) -> DesignFixedExtrudeScalar<cadmpeg_ir::scalar::NonZeroReal> {
    DesignFixedExtrudeScalar {
        value: cadmpeg_ir::scalar::NonZeroReal::new(value).unwrap(),
        record_index,
        value_offset: u64::from(record_index) * 100,
    }
}

/// A new-body distance Extrude without indexed parameters whose fixed lanes
/// are `fixed`.
fn fixed_extrude(
    extent: DesignExtrudeExtent,
    fixed: DesignFixedExtrudeParameters,
) -> crate::native::F3dNative {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Extrude,
        10,
    );
    if let crate::records::feature::scope::DesignScopePayloadMut::Extrude(slot) =
        scope.payload_mut()
    {
        let extrude = slot.get_or_insert_with(Default::default);
        extrude.extrude_prologue = Some(DesignExtrudePrologue::ReferenceAware {
            reference: None,
            operation: DesignExtrudeOperation::NewBody,
            operation_offset: 28,
            direction_face_extend_values: [2, 0],
            side_extent_discriminators: [1, 1],
            side_extent_discriminator_offsets: [77, 90],
            first_side_target_ordinal: None,
            distance_tail: None,
            opaque_distance_word: None,
            extent,
            direction_face_extend_offsets: [32, 36],
            direction_reversed: false,
            direction_reversed_offset: 40,
            solid_operation: true,
            solid_operation_offset: 41,
            start: DesignExtrudeStart::ProfilePlane,
            start_offset: 42,
        });
        extrude.fixed_extrude_parameters = Some(fixed);
    }
    crate::native::F3dNative {
        design_parameter_scopes: vec![scope],
        ..Default::default()
    }
}

fn conflicts(native: &crate::native::F3dNative) -> bool {
    super::findings_of(
        native,
        super::super::extrude_operands::validate_extrude_parameter_operands,
    )
    .iter()
    .any(|finding| finding.message == CONFLICT)
}

#[test]
fn geometry_depth_does_not_require_omitted_extrude_face_groups() {
    let native = fixed_extrude(
        DesignExtrudeExtent::OneSidedToFace,
        DesignFixedExtrudeParameters {
            along_distance: None,
            taper_angle: None,
            against_distance: None,
            side_two_taper_angle: None,
            profile_offset: None,
            side_one_offset: None,
            ..Default::default()
        },
    );
    assert!(conflicts(&native));
    crate::test_support::with_decode_context(|decode| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.set_scope(cadmpeg_core::decode::DecodeDepth::Geometry.scope());
        let ctx = super::validation_ctx(&ir, &native, decode);
        let mut findings = Vec::new();
        super::super::extrude_operands::validate_extrude_parameter_operands(&ctx, &mut findings);
        assert!(!findings.iter().any(|finding| finding.message == CONFLICT));
    });
}

/// Fixed first-side and second-side distance lanes carry a two-sided distance
/// Extrude. Without the second-side lane the extent has no second distance.
#[test]
fn two_sided_distance_extrude_accepts_fixed_distance_lanes() {
    let lanes = |against_distance| DesignFixedExtrudeParameters {
        along_distance: Some(DesignFixedExtrudeDistance::FixedScalar(distance(4.3, 11))),
        taper_angle: None,
        against_distance,
        side_two_taper_angle: None,
        profile_offset: None,
        side_one_offset: None,
        ..Default::default()
    };
    assert!(!conflicts(&fixed_extrude(
        DesignExtrudeExtent::TwoSidedDistance,
        lanes(Some(distance(0.2, 17))),
    )));
    assert!(conflicts(&fixed_extrude(
        DesignExtrudeExtent::TwoSidedDistance,
        lanes(None),
    )));
}

/// Give the scope of `native` a `ProfileOffset` parameter whose owner is at
/// record 17.
fn own_profile_offset(native: &mut crate::native::F3dNative) {
    use crate::records::{
        identity::RecordedValue,
        parameters::{
            DesignParameter, DesignParameterDraft, DesignParameterOwner, DesignParameterOwnerWire,
            DesignParameterSource,
        },
    };
    let base = 20_000;
    native.design_parameters.push(
        DesignParameter::try_from(DesignParameterDraft {
            id: "f3d:Design/BulkStream.dat:design-parameter#19".into(),
            byte_offset: base,
            class_tag: "305".to_owned().try_into().unwrap(),
            record_index: 19,
            source_ordinal: 0,
            source: DesignParameterSource::new("ProfileOffset".to_owned(), Some(17), None).unwrap(),
            expression: "5 mm".into(),
            expression_offset: base + 12,
            source_kind_offset: base + 32,
            unit: Some(RecordedValue {
                value: "mm".into(),
                offset: base + 52,
            }),
            name: "d1".into(),
            name_offset: base + 62,
            evaluated_value: 0.5,
            evaluated_value_offset: base + 72,
        })
        .unwrap(),
    );
    native.design_parameter_owners.push(
        DesignParameterOwner::try_from(DesignParameterOwnerWire {
            id: "f3d:Design/BulkStream.dat:design-parameter-owner#17".into(),
            byte_offset: 1_700,
            frame_length: 99,
            class_tag: "268".to_owned().try_into().unwrap(),
            record_index: 17,
            scope_record_index: 10,
            local_ordinal: 0,
            evaluated_value: 0.5,
            evaluated_value_offset: 1_740,
            parameter_record_index: 19,
            owned_ordinal: 0,
            variant: None,
            companion_record_index: 18,
        })
        .unwrap(),
    );
}

/// An offset-start distance Extrude whose start-offset lane is also the
/// `ProfileOffset` parameter owner has one start-offset carrier.
#[test]
fn offset_start_lane_that_is_also_the_parameter_owner_counts_once() {
    let lane = |record_index| DesignFixedExtrudeScalar {
        value: crate::test_support::real(0.5),
        record_index,
        value_offset: u64::from(record_index) * 100,
    };
    let native = |owned: bool| {
        let mut native = fixed_extrude(
            DesignExtrudeExtent::OneSidedDistance,
            DesignFixedExtrudeParameters {
                along_distance: Some(DesignFixedExtrudeDistance::FixedScalar(distance(4.3, 11))),
                taper_angle: Some(lane(14)),
                against_distance: None,
                side_two_taper_angle: None,
                profile_offset: Some(lane(17)),
                side_one_offset: None,
                ..Default::default()
            },
        );
        if let crate::records::feature::scope::DesignScopePayloadMut::Extrude(Some(extrude)) =
            native.design_parameter_scopes[0].payload_mut()
        {
            if let Some(DesignExtrudePrologue::ReferenceAware { start, .. }) =
                &mut extrude.extrude_prologue
            {
                *start = DesignExtrudeStart::OffsetProfilePlane;
            }
        }
        if owned {
            own_profile_offset(&mut native);
        }
        native
    };
    assert!(!conflicts(&native(false)));
    assert!(!conflicts(&native(true)));
}

#[test]
fn two_sided_through_all_requires_absent_distance_lanes() {
    use crate::layout::class_349_two_sided_through_all_extrude_frame as layout;
    use crate::records::identity::{RecordedValue, ReferenceRun};
    use crate::records::parameters::{
        DesignParameter, DesignParameterDraft, DesignParameterOwner, DesignParameterOwnerWire,
        DesignParameterSource,
    };
    let mut native = fixed_extrude(
        DesignExtrudeExtent::TwoSidedThroughAll,
        DesignFixedExtrudeParameters::default(),
    );
    if let crate::records::feature::scope::DesignScopePayloadMut::Extrude(Some(extrude)) =
        native.design_parameter_scopes[0].payload_mut()
    {
        extrude.fixed_extrude_parameters = None;
    }
    native.design_parameter_scopes[0]
        .try_edit(|draft| {
            draft.frame_length = cadmpeg_core::decode::u64_from_index(layout::LEN);
            draft.paired_byte_offset = draft.frame_length;
            draft.reference_count_offset =
                cadmpeg_core::decode::u64_from_index(layout::REFERENCE_COUNT);
            draft.reference_members = ReferenceRun::unlocated(vec![
                101, 102, 103, 104, 105, 106, 131, 108, 109, 134, 111,
            ]);
            draft.layout_fixture_references();
            draft.feature_ordinal_offset =
                cadmpeg_core::decode::u64_from_index(layout::FEATURE_ORDINAL);
        })
        .unwrap();
    for (local_ordinal, record, kind) in [(0u32, 131u32, "TaperAngle"), (1, 134, "Side2TaperAngle")]
    {
        let base = 20_000 + u64::from(record) * 200;
        native.design_parameters.push(
            DesignParameter::try_from(DesignParameterDraft {
                id: format!("f3d:Design/BulkStream.dat:design-parameter#{}", record + 1),
                byte_offset: base,
                class_tag: "305".to_owned().try_into().unwrap(),
                record_index: record + 1,
                source_ordinal: local_ordinal,
                source: DesignParameterSource::new(kind.to_owned(), Some(record), None).unwrap(),
                expression: "0 rad".into(),
                expression_offset: base + 12,
                source_kind_offset: base + 40,
                unit: Some(RecordedValue {
                    value: "rad".into(),
                    offset: base + 100,
                }),
                name: format!("d{local_ordinal}"),
                name_offset: base + 120,
                evaluated_value: 0.0,
                evaluated_value_offset: base + 160,
            })
            .unwrap(),
        );
        let owner_base = u64::from(record) * 100;
        native.design_parameter_owners.push(
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{record}"),
                byte_offset: owner_base,
                frame_length: 103,
                class_tag: "268".to_owned().try_into().unwrap(),
                record_index: record,
                scope_record_index: 10,
                local_ordinal,
                evaluated_value: 0.0,
                evaluated_value_offset: owner_base + 40,
                parameter_record_index: record + 1,
                owned_ordinal: local_ordinal,
                variant: None,
                companion_record_index: record + 2,
            })
            .unwrap(),
        );
    }
    assert!(!conflicts(&native));
    let last = native.design_parameter_owners.pop().unwrap();
    assert!(conflicts(&native));
    native.design_parameter_owners.push(last);
    assert!(!conflicts(&native));
    let with_distance = fixed_extrude(
        DesignExtrudeExtent::TwoSidedThroughAll,
        DesignFixedExtrudeParameters {
            along_distance: Some(DesignFixedExtrudeDistance::FixedScalar(distance(4.3, 11))),
            ..Default::default()
        },
    );
    assert!(conflicts(&with_distance));
    assert!(conflicts(&fixed_extrude(
        DesignExtrudeExtent::TwoSidedDistance,
        DesignFixedExtrudeParameters::default(),
    )));
}

/// DR-322: start-support byte 2 with a `ProfileOffset` and no face group.
#[test]
fn a_new_body_distance_extrude_can_store_a_selected_face_start_without_a_group() {
    let native = |operation: DesignExtrudeOperation, offset: bool| {
        let lane = DesignFixedExtrudeScalar {
            value: crate::test_support::real(0.5),
            record_index: 17,
            value_offset: 1_700,
        };
        let mut native = fixed_extrude(
            DesignExtrudeExtent::OneSidedDistance,
            DesignFixedExtrudeParameters {
                along_distance: Some(DesignFixedExtrudeDistance::FixedScalar(distance(4.3, 11))),
                profile_offset: offset.then_some(lane),
                ..Default::default()
            },
        );
        if let crate::records::feature::scope::DesignScopePayloadMut::Extrude(Some(extrude)) =
            native.design_parameter_scopes[0].payload_mut()
        {
            if let Some(DesignExtrudePrologue::ReferenceAware {
                start,
                operation: stored,
                ..
            }) = &mut extrude.extrude_prologue
            {
                *start = DesignExtrudeStart::FromFace;
                *stored = operation;
            }
        }
        native
    };
    assert!(!conflicts(&native(DesignExtrudeOperation::NewBody, true)));
    // Other operations still need the start group, and the offset stays required.
    assert!(conflicts(&native(DesignExtrudeOperation::Join, true)));
    assert!(conflicts(&native(DesignExtrudeOperation::NewBody, false)));
}

/// DR-322: start-support byte 2 beside a through-all side that holds the one
/// role-`5` group of the scope.
#[test]
fn a_through_all_extrude_can_store_a_selected_face_start_without_a_group() {
    use crate::records::topology::construction::DesignConstructionOperandRole as Role;
    use crate::records::topology::extrude_selection::{
        DesignExtrudeFaceEncoding, DesignExtrudeFaceRole, DesignOperandRole,
    };
    let encoded = |encoding, usage| Role::ExtrudeFaces { encoding, usage };
    let faces = |usage| encoded(DesignExtrudeFaceEncoding::SelectedStart, usage);
    let native = |role: Option<Role>| {
        let mut native = fixed_extrude(
            DesignExtrudeExtent::OneSidedThroughAll,
            DesignFixedExtrudeParameters::default(),
        );
        own_profile_offset(&mut native);
        if let crate::records::feature::scope::DesignScopePayloadMut::Extrude(Some(extrude)) =
            native.design_parameter_scopes[0].payload_mut()
        {
            extrude.fixed_extrude_parameters = None;
            if let Some(DesignExtrudePrologue::ReferenceAware { start, .. }) =
                &mut extrude.extrude_prologue
            {
                *start = DesignExtrudeStart::FromFace;
            }
        }
        native.design_construction_operand_groups = role
            .map(|role| crate::test_support::extrusion::group(10, 100, &[101], role))
            .into_iter()
            .collect();
        native.design_body_recipe_operands = vec![super::boundary_fill_path_members::operand()];
        native
    };
    for (role, conflict) in [
        (Some(Role::Other(DesignOperandRole::ROLE_0X5)), false),
        (Some(faces(DesignExtrudeFaceRole::Termination)), false),
        (Some(faces(DesignExtrudeFaceRole::Start)), false),
        (
            Some(encoded(
                DesignExtrudeFaceEncoding::Faces,
                DesignExtrudeFaceRole::Termination,
            )),
            true,
        ),
        (None, true),
    ] {
        assert_eq!(conflicts(&native(role)), conflict, "{role:?}");
    }
}

/// DR-360: a one-sided face target whose roster stores every expected group
/// except its termination group.
#[test]
fn a_one_sided_face_target_can_lack_only_its_termination_group() {
    use crate::records::topology::extrude_selection::DesignExtrudeFaceRole::{Start, Termination};
    use crate::validate::extrude_operands::one_sided_face_target_lacks_only_its_termination as lacks;
    use DesignExtrudeExtent::{OneSidedToFace, TwoSidedDistanceToFace, TwoSidedToFaces};
    assert!(lacks(
        OneSidedToFace,
        &[Start, Termination],
        [Some(Start)].into_iter()
    ));
    assert!(lacks(OneSidedToFace, &[Termination], [].into_iter()));
    assert!(!lacks(
        OneSidedToFace,
        &[Start, Termination],
        [].into_iter()
    ));
    assert!(!lacks(
        OneSidedToFace,
        &[Start, Termination],
        [Some(Start), Some(Termination)].into_iter()
    ));
    assert!(!lacks(OneSidedToFace, &[Start], [Some(Start)].into_iter()));
    // Two-sided face targets keep their termination rule.
    assert!(!lacks(
        TwoSidedToFaces,
        &[Termination, Termination],
        [].into_iter()
    ));
    assert!(!lacks(
        TwoSidedToFaces,
        &[Termination, Termination],
        [Some(Termination)].into_iter()
    ));
    assert!(!lacks(
        TwoSidedDistanceToFace,
        &[Start, Termination],
        [Some(Start)].into_iter()
    ));
}

#[test]
fn localized_extrude_scopes_validate_by_canonical_name_frame_length() {
    use crate::records::decal::DesignRecordHeader;
    use crate::records::identity::ReferenceRun;
    let stream = "f3d:Design/BulkStream.dat";

    let mut scope = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#10"),
        DesignFeatureKind::Extrude,
        10,
    );
    scope.class_tag = "357".to_owned().try_into().unwrap();
    scope.paired_class_tag = "258".to_owned().try_into().unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 100;
            draft.reference_count_offset = 392;
            draft.reference_members = ReferenceRun::unlocated((101..=113).collect());
            draft.layout_fixture_references();
            // Canonical class 357 length is 538; "Extrudieren" adds 8 UTF-16 bytes.
            draft.frame_length = 546;
            draft.paired_byte_offset = 646;
            draft.feature_ordinal_offset = draft.kind_offset + 22;
            draft.payload = crate::records::feature::scope::DesignScopePayload::Extrude(Some(
                crate::records::feature::scope::DesignExtrudeScope {
                    extrude_prologue: Some(DesignExtrudePrologue::ShiftedReferenceAware {
                        operation: DesignExtrudeOperation::NewBody,
                        operation_offset: 127,
                        direction_face_extend_values: [2, 1],
                        side_extent_discriminators: [2, 0],
                        side_extent_discriminator_offsets: [216, 388],
                        extent: DesignExtrudeExtent::TwoSidedToFaces,
                        direction_face_extend_offsets: [131, 135],
                        direction_reversed: false,
                        direction_reversed_offset: 139,
                        solid_operation: true,
                        solid_operation_offset: 140,
                        start: DesignExtrudeStart::ProfilePlane,
                        start_offset: 141,
                    }),
                    ..Default::default()
                },
            ));
        })
        .unwrap();
    scope.source_kind = Some("Extrudieren".to_owned());

    let mut native = crate::native::F3dNative::default();
    for record_index in std::iter::once(10).chain(101..=113) {
        native.design_record_headers.push(DesignRecordHeader {
            id: format!("{stream}:design-record-header#{record_index}"),
            record_index,
            class_tag: "256".to_owned().try_into().unwrap(),
            byte_offset: u64::from(record_index),
        });
    }
    native.design_parameter_scopes.push(scope);

    let findings = super::findings_of(&native, |ctx, findings| {
        super::super::parameter_scopes::validate_parameter_scopes(ctx, findings).unwrap();
    });
    assert!(findings.is_empty(), "{findings:?}");
}

/// A legacy prologue that stores its operation at the frame offset `operation`.
fn legacy_shifted(
    operation: u64,
    direction_face_extend_values: [u32; 2],
    side_extents: [u64; 2],
    side_extent_discriminators: [u32; 2],
    extent: DesignExtrudeExtent,
) -> DesignExtrudePrologue {
    let operation = FRAME_START + operation;
    DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None,
        operation: DesignExtrudeOperation::Cut,
        operation_offset: operation,
        direction_face_extend_values,
        side_extent_discriminators,
        side_extent_discriminator_offsets: side_extents.map(|offset| FRAME_START + offset),
        extent: Some(extent),
        distance_tail: None,
        direction_face_extend_offsets: [operation + 4, operation + 8],
        direction_reversed: false,
        direction_reversed_offset: operation + 12,
        solid_operation: true,
        solid_operation_offset: operation + 13,
        start: DesignExtrudeStart::ProfilePlane,
        start_offset: operation + 14,
    }
}

const FRAME_START: u64 = 100;

/// Whether the native check accepts an Extrude scope of these classes that
/// stores `prologue` and a table of `references` at the offset `reference_count`.
fn frame_is_valid(
    [class_tag, paired_class_tag]: [&str; 2],
    reference_count: u64,
    references: u32,
    prologue: DesignExtrudePrologue,
) -> bool {
    use crate::records::decal::DesignRecordHeader;
    use crate::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};
    use crate::records::identity::ReferenceRun;

    const RECORD: u32 = 10;
    let stream = "f3d:Design/BulkStream.dat";
    let members = (101..=100 + references).collect::<Vec<_>>();
    let mut scope = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#{RECORD}"),
        DesignFeatureKind::Extrude,
        RECORD,
    );
    scope.class_tag = class_tag.to_owned().try_into().unwrap();
    scope.paired_class_tag = paired_class_tag.to_owned().try_into().unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = FRAME_START;
            draft.reference_count_offset = FRAME_START + reference_count;
            draft.reference_members = ReferenceRun::unlocated(members.clone());
            draft.layout_fixture_references();
            draft.frame_length = reference_count + u64::from(references) * 11 + 103;
            draft.paired_byte_offset = FRAME_START + draft.frame_length;
            draft.feature_ordinal_offset = draft.paired_byte_offset - 77;
            draft.payload = DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                extrude_prologue: Some(prologue),
                ..DesignExtrudeScope::default()
            }));
        })
        .unwrap();
    let mut native = crate::native::F3dNative::default();
    for record_index in std::iter::once(RECORD).chain(members) {
        native.design_record_headers.push(DesignRecordHeader {
            id: format!("{stream}:design-record-header#{record_index}"),
            record_index,
            class_tag: "256".to_owned().try_into().unwrap(),
            byte_offset: u64::from(record_index),
        });
    }
    native.design_parameter_scopes.push(scope);
    super::findings_of(&native, |ctx, findings| {
        super::super::parameter_scopes::validate_parameter_scopes(ctx, findings).unwrap();
    })
    .iter()
    .all(|finding| finding.message != "Fusion Design parameter scope has an invalid paired frame")
}

#[test]
fn every_class_pair_of_the_two_face_target_frame_is_valid() {
    let prologue = DesignExtrudePrologue::ShiftedReferenceAware {
        operation: DesignExtrudeOperation::Join,
        operation_offset: 127,
        direction_face_extend_values: [2, 1],
        side_extent_discriminators: [2, 0],
        side_extent_discriminator_offsets: [216, 388],
        extent: DesignExtrudeExtent::TwoSidedToFaces,
        direction_face_extend_offsets: [131, 135],
        direction_reversed: false,
        direction_reversed_offset: 139,
        solid_operation: true,
        solid_operation_offset: 140,
        start: DesignExtrudeStart::ProfilePlane,
        start_offset: 141,
    };
    for classes in [
        ["357", "258"],
        ["275", "262"],
        ["361", "262"],
        ["397", "262"],
        ["349", "266"],
    ] {
        assert!(frame_is_valid(classes, 292, 13, prologue), "{classes:?}");
        assert!(!frame_is_valid(classes, 292, 12, prologue), "{classes:?}");
        assert!(!frame_is_valid(classes, 291, 13, prologue), "{classes:?}");
    }
    assert!(!frame_is_valid(["397", "258"], 292, 13, prologue));
}

#[test]
fn the_class_338_frame_shifts_its_two_side_extents_by_ten_bytes() {
    let prologue = |sides| {
        legacy_shifted(
            27,
            [2, 0],
            sides,
            [1, 1],
            DesignExtrudeExtent::TwoSidedDistance,
        )
    };
    assert!(frame_is_valid(
        ["338", "262"],
        282,
        10,
        prologue([165, 188])
    ));
    assert!(!frame_is_valid(
        ["338", "261"],
        282,
        10,
        prologue([165, 188])
    ));
    assert!(!frame_is_valid(
        ["338", "262"],
        282,
        9,
        prologue([165, 188])
    ));
}

#[test]
fn a_compact_distance_frame_can_hold_any_number_of_its_seven_slots() {
    let prologue = |first| {
        legacy_shifted(
            26,
            [1, 2],
            [first, first + 4],
            [1, 0],
            DesignExtrudeExtent::OneSidedDistance,
        )
    };
    for present in 0..=7 {
        let first = 75 + 10 * present;
        assert!(
            frame_is_valid(["304", "261"], first + 146, 8, prologue(first)),
            "{present} slots"
        );
    }
    assert!(!frame_is_valid(["304", "261"], 80 + 146, 8, prologue(80)));
    assert!(!frame_is_valid(["304", "261"], 155 + 146, 8, prologue(155)));
}

#[test]
fn a_shifted_frame_takes_the_extents_after_each_run_of_present_slots() {
    let valid = |reference_count, sides| {
        frame_is_valid(
            ["304", "261"],
            reference_count,
            8,
            legacy_shifted(
                27,
                [1, 2],
                sides,
                [1, 0],
                DesignExtrudeExtent::OneSidedDistance,
            ),
        )
    };
    for sides in [[106, 110], [116, 130], [126, 140]] {
        assert!(valid(262, sides), "{sides:?}");
        assert!(!valid(261, sides), "{sides:?}");
    }
    assert!(!valid(262, [126, 139]));
    assert!(!valid(262, [136, 150]));
}

#[test]
fn a_two_sided_shifted_frame_takes_each_extent_of_the_decoder() {
    for (sides, extent) in [
        ([1, 1], DesignExtrudeExtent::TwoSidedDistance),
        ([1, 4], DesignExtrudeExtent::TwoSidedDistanceThroughAll),
        ([4, 4], DesignExtrudeExtent::TwoSidedThroughAll),
        ([2, 0], DesignExtrudeExtent::TwoSidedToFaces),
    ] {
        for (offsets, reference_count, valid) in [
            ([155, 178], 300, true),
            ([155, 178], 283, true),
            ([166, 181], 283, true),
            ([166, 181], 300, false),
        ] {
            assert_eq!(
                frame_is_valid(
                    ["304", "261"],
                    reference_count,
                    9,
                    legacy_shifted(27, [2, 0], offsets, sides, extent),
                ),
                valid,
                "{sides:?} at {offsets:?} before the table at {reference_count}"
            );
        }
    }
}
