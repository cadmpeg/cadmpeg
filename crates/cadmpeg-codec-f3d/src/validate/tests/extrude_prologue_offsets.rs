// SPDX-License-Identifier: Apache-2.0
//! Operation offsets and extent-slot spans of reference-aware Extrude scopes.

use crate::test_support::extrusion::{group, owner, parameter};
use crate::test_support::native_fixture::f3d_native_mut;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE_ID: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#0";

fn plain_one_sided_scope(operation_offset: u64) -> DesignParameterScope {
    let first_side = operation_offset + 49;
    let mut scope =
        DesignParameterScope::try_empty(SCOPE_ID, DesignFeatureKind::Extrude, 3970).unwrap();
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
            draft.feature_ordinal_offset = 322;
            draft.payload = DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                extrude_prologue: Some(DesignExtrudePrologue::ReferenceAware {
                    reference: None,
                    common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                        operation: DesignExtrudeOperation::Join,
                        operation_offset,
                        direction_face_extend_values: [1, 2],
                        side_extent_discriminators: [1, 0],
                        side_extent_discriminator_offsets: [first_side, first_side + 13],
                        direction_face_extend_offsets: [operation_offset + 4, operation_offset + 8],
                        direction_reversed: false,
                        direction_reversed_offset: operation_offset + 12,
                        solid_operation: true,
                        solid_operation_offset: operation_offset + 13,
                        start: DesignExtrudeStart::ProfilePlane,
                        start_offset: operation_offset + 14,
                    },
                    first_side_target_ordinal: None,
                    distance_tail: None,
                    opaque_distance_word: None,
                    extent: DesignExtrudeExtent::OneSidedDistance,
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
                && finding
                    .message
                    .starts_with("Fusion Design parameter scope has an invalid paired frame")
        })
}

#[test]
fn paired_frame_finding_names_the_failing_check() {
    let scope = plain_one_sided_scope(28);
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    f3d_native_mut(&mut ir).design_parameter_scopes.push(scope);
    let findings =
        crate::test_support::with_decode_context(|ctx| crate::validate::validate_native(ctx, &ir))
            .unwrap();
    let finding = findings
        .iter()
        .find(|finding| finding.entity.as_deref() == Some(SCOPE_ID))
        .expect("expected finding for missing scope header");
    assert!(
        finding.message.contains("scope_header"),
        "finding message must name the failing check, got: {}",
        finding.message
    );
}

#[test]
fn scope_frame_rejects_an_opposed_normal_at_another_offset() {
    use cadmpeg_f3d_native::records::feature::extrude::opposed_normal::DesignExtrudeOpposedNormal;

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

fn early_scope(
    reference_count_offset: u64,
    against_reference_offset: Option<u64>,
) -> DesignParameterScope {
    let mut scope = plain_one_sided_scope(28);
    scope
        .try_edit(|draft| {
            let frame = reference_count_offset + 200;
            draft.frame_length = frame;
            draft.paired_byte_offset = frame;
            draft.reference_count_offset = reference_count_offset;
            draft.reference_members = ReferenceRun::from_columns(
                vec![11, 22, 33],
                [5, 16, 27]
                    .map(|entry| reference_count_offset + entry)
                    .to_vec(),
                "reference_members",
            )
            .unwrap();
            draft.kind_offset = reference_count_offset + 45;
            draft.feature_ordinal_offset = reference_count_offset + 122;
            draft.payload = DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                extrude_prologue: Some(DesignExtrudePrologue::LegacyDistance {
                    prefix_zero_offset: None,
                    operation: DesignExtrudeOperation::Join,
                    operation_offset: 21,
                    extent_kind_offset: 25,
                    direction_reversed: false,
                    direction_reversed_offset: 29,
                    solid_operation: true,
                    solid_operation_offset: 30,
                    against_reference_offset,
                }),
                ..DesignExtrudeScope::default()
            }));
        })
        .unwrap();
    scope
}

#[test]
fn an_early_extrude_frame_grows_by_a_second_distance_and_by_whole_body_references() {
    for (reference_count, against, invalid) in [
        (208, None, false),
        (219, None, false),
        (218, Some(57), false),
        (229, Some(57), false),
        (218, None, true),
        (208, Some(57), true),
        (218, Some(58), true),
    ] {
        assert_eq!(
            has_invalid_frame(early_scope(reference_count, against)),
            invalid,
            "{reference_count} {against:?}"
        );
    }
}

fn extent_conflicts(parameters: &[&str], direction_reversed: bool) -> bool {
    let mut scope = plain_one_sided_scope(28);
    let extrude = scope.extrude_mut().expect("an Extrude scope");
    let Some(DesignExtrudePrologue::ReferenceAware { common, extent, .. }) =
        extrude.extrude_prologue.as_mut()
    else {
        panic!("reference-aware prologue");
    };
    common.operation = DesignExtrudeOperation::NewBody;
    common.direction_face_extend_values = [2, 0];
    common.side_extent_discriminators = [4, 1];
    common.direction_reversed = direction_reversed;
    *extent = DesignExtrudeExtent::TwoSidedThroughAllDistance;
    conflicts(scope, parameters, Vec::new())
}

fn conflicts(
    scope: DesignParameterScope,
    parameters: &[&str],
    groups: Vec<DesignConstructionOperandGroup>,
) -> bool {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    {
        let mut native = f3d_native_mut(&mut ir);
        for (record, role) in (11..).step_by(11).zip(parameters) {
            native
                .design_parameter_owners
                .push(owner(scope.record_index, record));
            native
                .design_parameters
                .push(parameter(record + 1, role, "mm", 0.2));
        }
        native.design_construction_operand_groups.extend(groups);
        native.design_parameter_scopes.push(scope);
    }
    crate::test_support::with_decode_context(|ctx| crate::validate::validate_native(ctx, &ir))
        .unwrap()
        .iter()
        .any(|finding| {
            finding
                .message
                .contains("Extrude start or extent conflicts")
        })
}

#[test]
fn a_cut_from_a_face_without_a_start_group_holds_its_profile_and_bodies() {
    use DesignConstructionOperandRole::{ExtrudeBodiesA, ExtrudeProfile};

    for (bodies, conflicting) in [(true, false), (false, true)] {
        let mut scope = plain_one_sided_scope(28);
        let record = scope.record_index;
        let extrude = scope.extrude_mut().expect("an Extrude scope");
        let Some(DesignExtrudePrologue::ReferenceAware { common, .. }) =
            extrude.extrude_prologue.as_mut()
        else {
            panic!("reference-aware prologue");
        };
        common.operation = DesignExtrudeOperation::Cut;
        common.start = DesignExtrudeStart::FromFace;
        let groups = std::iter::once(group(record, 95, &[96], ExtrudeProfile))
            .chain(bodies.then(|| group(record, 97, &[98], ExtrudeBodiesA)))
            .collect();
        let parameters = ["ProfileOffset", "AlongDistance"];
        assert_eq!(conflicts(scope, &parameters, groups), conflicting);
    }
}

#[test]
fn a_through_all_side_and_a_distance_take_one_second_distance() {
    for reversed in [false, true] {
        assert!(!extent_conflicts(&["AgainstDistance"], reversed));
    }
    for parameters in [
        &[][..],
        &["AlongDistance"],
        &["AgainstDistance", "AlongDistance"],
        &["AgainstDistance", "Side1Offset"],
        &["AgainstDistance", "Side2Offset"],
    ] {
        assert!(extent_conflicts(parameters, false), "{parameters:?}");
    }
}

#[test]
fn a_two_sided_extrude_can_lack_the_target_group_of_its_first_side() {
    use cadmpeg_f3d_native::records::topology::extrude_selection::{
        DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
    };

    let extents = [
        DesignExtrudeExtent::TwoSidedToFaces,
        DesignExtrudeExtent::TwoSidedToTargetsOptionZero,
        DesignExtrudeExtent::TwoSidedToTargetsOptionTwo,
    ];
    for (first_absent, ends, conflicting, form) in [
        (true, 1, false),
        (false, 1, true),
        (false, 2, false),
        (true, 2, true),
    ]
    .into_iter()
    .flat_map(|(absent, ends, conflicting)| extents.map(|form| (absent, ends, conflicting, form)))
    {
        let mut scope = plain_one_sided_scope(28);
        let record = scope.record_index;
        let extrude = scope.extrude_mut().expect("an Extrude scope");
        extrude.extrude_first_target_absent = first_absent;
        let Some(DesignExtrudePrologue::ReferenceAware { common, extent, .. }) =
            extrude.extrude_prologue.as_mut()
        else {
            panic!("reference-aware prologue");
        };
        common.operation = DesignExtrudeOperation::NewBody;
        common.start = DesignExtrudeStart::FromFace;
        common.direction_face_extend_values = [2, 0];
        common.side_extent_discriminators = [2, 0];
        *extent = form;
        let faces = |record_index, usage| {
            let role = DesignConstructionOperandRole::ExtrudeFaces {
                encoding: DesignExtrudeFaceEncoding::Faces,
                usage,
            };
            group(record, record_index, &[record_index + 1], role)
        };
        let mut groups = vec![faces(95, DesignExtrudeFaceRole::Start)];
        groups.extend(
            [97, 99]
                .into_iter()
                .take(ends)
                .map(|record| faces(record, DesignExtrudeFaceRole::Termination)),
        );
        let parameters = ["ProfileOffset", "Side1Offset", "Side2Offset"];
        assert_eq!(
            conflicts(scope, &parameters, groups),
            conflicting,
            "{first_absent} {ends} {form:?}"
        );
    }
}
