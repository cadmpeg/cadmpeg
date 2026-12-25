// SPDX-License-Identifier: Apache-2.0
//! Operation offsets and extent-slot spans of reference-aware Extrude scopes.

use super::super::parameter_scopes::direct_extrude_operation_valid;
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};
use crate::records::identity::ReferenceRun;
use crate::test_support::native_fixture::f3d_native_mut;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE_ID: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#0";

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
fn operation_offset_overflow_is_refused() {
    assert!(!direct_extrude_operation_valid(u64::MAX, false, 27));
    assert!(!direct_extrude_operation_valid(u64::MAX, true, 21));
}
