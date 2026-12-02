// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::scope::DesignFeatureKind;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::records::feature::surface_ops::DesignPatchContinuity;
use crate::records::feature::surface_ops::DesignSurfacePatchBoundary;
use crate::records::feature::surface_ops::DesignSurfacePatchSelection;
use crate::records::identity::Located;
use crate::records::identity::ReferenceRun;
use crate::records::references::DesignClassTag;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::construction::DesignConstructionOperandGroupDraft;
use crate::records::topology::construction::DesignConstructionOperandGroupFrame;
use crate::records::topology::construction::DesignConstructionOperandGroupFrameDraft;
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::surface_inputs::FilledSurfaceBoundaryCondition;
use cadmpeg_ir::features::surface_inputs::SurfaceBoundary;
use cadmpeg_ir::features::FeatureDefinition;
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::report::loss::LossNote;

const STREAM: &str = "f3d:test/Design/BulkStream.dat";

fn group(
    record_index: u32,
    scope_reference_ordinal: u32,
    members: &[u32],
    role: DesignOperandRole,
) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: format!("{STREAM}:design-construction-operand-group#{record_index}"),
        scope_record_index: 50,
        scope_reference_ordinal,
        record_index,
        byte_offset: 0,
        class_tag: DesignClassTag::try_from("000".to_owned()).unwrap(),
        members: (0_u64..)
            .zip(members)
            .map(|(ordinal, value)| Located {
                value: *value,
                offset: 100 + 11 * ordinal,
            })
            .collect(),
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 0,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: Vec::new(),
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                opaque_index: 1,
                opaque_index_offset: 18,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 22,
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap(),
        operand_role: DesignConstructionOperandRole::Other(role),
        role_offset: 0,
        paired_class_tag: DesignClassTag::try_from("000".to_owned()).unwrap(),
        paired_byte_offset: 0,
    })
    .unwrap()
}

fn interior_scope(references: Vec<u32>, interior_groups: Vec<u32>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#50"),
        DesignFeatureKind::SurfacePatch,
        50,
    );
    let settings_ordinal = references
        .iter()
        .position(|record| *record == 107)
        .and_then(|ordinal| u32::try_from(ordinal).ok())
        .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(references);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let DesignScopePayloadMut::SurfacePatch(patch) = scope.payload_mut() {
        patch.boundaries = vec![DesignSurfacePatchBoundary {
            scope_reference_ordinal: settings_ordinal,
            record_index: 107,
            is_seed_selection: true,
            continuity: DesignPatchContinuity::Tangent,
            flip: 2,
            scale: crate::test_support::real(-1.0),
            model_reference: 105,
        }];
        patch.selection = Some(DesignSurfacePatchSelection {
            settings: vec![107],
            interior_groups,
            tool_body: 104,
        });
    }
    scope
}

fn interior_groups(
    interior_ordinal: u32,
    boundary_ordinal: u32,
) -> Vec<DesignConstructionOperandGroup> {
    vec![
        group(
            101,
            interior_ordinal,
            &[102, 103],
            DesignOperandRole::ROLE_0X21,
        ),
        group(105, boundary_ordinal, &[106], DesignOperandRole::BODIES_A),
    ]
}

fn project(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
) -> (Option<FeatureDefinition>, Vec<LossNote>) {
    let mut losses = Vec::new();
    let mut ordered = groups.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|group| group.scope_reference_ordinal);
    let projected = crate::test_support::with_decode_context(|ctx| {
        crate::design::patch::read(ctx, scope, &ordered, &mut losses).unwrap();
        crate::design::feature_project::surface_patch::project_surface_patch(
            ctx,
            scope,
            groups,
            &[],
            &[],
            &[],
        )
    })
    .unwrap();
    (projected, losses)
}

#[test]
fn interior_group_form_projects_boundary_continuity_and_interior_constraints() {
    let scope = interior_scope(vec![101, 102, 103, 104, 105, 106, 107], vec![101]);
    let groups = interior_groups(0, 4);
    let (projected, losses) = project(&scope, &groups);
    let Some(FeatureDefinition::Operation(FeatureOperation::FilledSurface {
        boundary: SurfaceBoundary::Path(PathRef::Native(boundary)),
        continuity,
        merge_result: Some(false),
        interior_constraints,
        reverse_normal: None,
        ..
    })) = projected
    else {
        panic!("interior-group SurfacePatch projects a filled surface");
    };
    assert_eq!(boundary, groups[1].id);
    assert_eq!(
        interior_constraints,
        vec![PathRef::Native(groups[0].id.clone())]
    );
    let conditions = continuity.as_ref().unwrap().conditions.as_slice();
    let [FilledSurfaceBoundaryCondition::Tangent {
        weight: Some(weight),
    }] = conditions
    else {
        panic!("one tangent boundary condition");
    };
    assert!((weight.get() - 0.5).abs() < f64::EPSILON);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::SurfacePatchInteriorConstraintAssumed.kind()
    );
}

#[test]
fn interior_group_projection_retains_the_ordered_source_references() {
    use super::super::{project_parameter_design_with_edge_identities, ProjectInputs};
    use crate::design::test_support::synthetic_feature_timelines;

    let references = [101, 102, 103, 104, 105, 106, 107];
    let scopes = [interior_scope(references.to_vec(), vec![101])];
    let groups = interior_groups(0, 4);
    let timelines = synthetic_feature_timelines(&scopes);
    let projection = crate::test_support::with_decode_context(|ctx| {
        project_parameter_design_with_edge_identities(
            ctx,
            &ProjectInputs {
                scopes: &scopes,
                timelines: &timelines,
                construction_groups: &groups,
                ..Default::default()
            },
        )
    })
    .unwrap();
    let [feature] = projection.features.as_slice() else {
        panic!("one authored SurfacePatch");
    };
    assert!(matches!(
        feature.evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::FilledSurface { .. })
    ));
    for (ordinal, record) in references.into_iter().enumerate() {
        assert_eq!(
            feature
                .source_properties
                .get(format!("reference:{ordinal}").as_str()),
            Some(&record.to_string())
        );
    }
}

#[test]
fn sketch_profile_patch_accepts_a_leading_tool_and_consecutive_profile_pairs() {
    for (references, first_ordinal, first_member, projected) in [
        ([104, 101, 102, 105, 106], 1, 102, true),
        ([101, 104, 102, 105, 106], 0, 102, false),
        ([104, 101, 104, 105, 106], 1, 104, false),
        ([104, 101, 106, 105, 102], 1, 102, false),
    ] {
        let mut scope = DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#50"),
            DesignFeatureKind::SurfacePatch,
            50,
        );
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(references.to_vec());
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
            })
            .unwrap();
        let groups = [
            group(
                101,
                first_ordinal,
                &[first_member],
                DesignOperandRole::PROFILE,
            ),
            group(105, 3, &[106], DesignOperandRole::PROFILE),
        ];
        let (definition, losses) = project(&scope, &groups);
        if projected {
            assert!(matches!(
                definition,
                Some(FeatureDefinition::Operation(FeatureOperation::FilledSurface {
                    boundary: SurfaceBoundary::Path(PathRef::Native(ref boundary)),
                    ref continuity,
                    ..
                })) if boundary == &scope.id && continuity.is_none()
            ));
        } else {
            assert_eq!(definition, None);
        }
        assert!(losses.is_empty());
    }
}

#[test]
fn interior_group_form_treats_unnamed_groups_as_inactive_with_a_loss() {
    let scope = interior_scope(vec![101, 102, 103, 104, 105, 106, 107, 108, 109], vec![101]);
    let mut groups = interior_groups(0, 4);
    groups.push(group(108, 7, &[109], DesignOperandRole::ROLE_0X21));
    let (projected, losses) = project(&scope, &groups);
    let Some(FeatureDefinition::Operation(FeatureOperation::FilledSurface {
        interior_constraints,
        ..
    })) = projected
    else {
        panic!("interior-group SurfacePatch projects a filled surface");
    };
    assert_eq!(
        interior_constraints,
        vec![PathRef::Native(groups[0].id.clone())]
    );
    assert_eq!(losses.len(), 2);
    assert_eq!(
        losses[1].code,
        crate::loss::F3dLossCode::SurfacePatchUnnamedGroupsAssumedInactive.kind()
    );
}

#[test]
fn interior_group_form_requires_the_prefix_to_name_each_run() {
    let groups = interior_groups(0, 4);
    for (references, interior) in [
        (vec![101, 102, 103, 104, 105, 106, 107], vec![105]),
        (vec![101, 102, 103, 104, 105, 106, 107], vec![101, 101]),
        (vec![101, 103, 102, 104, 105, 106, 107], vec![101]),
        (vec![101, 102, 103, 105, 106, 107, 104], vec![101]),
        (vec![101, 102, 103, 104, 105, 106, 107, 104], vec![101]),
    ] {
        let scope = interior_scope(references.clone(), interior.clone());
        let (projected, losses) = project(&scope, &groups);
        assert_eq!(projected, None, "{references:?} {interior:?}");
        assert!(losses.is_empty());
    }
}

#[test]
fn interior_group_form_keeps_an_unordered_reference_table_with_a_loss() {
    let scope = interior_scope(vec![105, 106, 107, 101, 102, 103, 104], vec![101]);
    let groups = interior_groups(3, 0);
    let (projected, losses) = project(&scope, &groups);
    let Some(FeatureDefinition::Operation(FeatureOperation::FilledSurface {
        boundary: SurfaceBoundary::Path(PathRef::Native(boundary)),
        interior_constraints,
        ..
    })) = projected
    else {
        panic!("unordered interior-group SurfacePatch projects a filled surface");
    };
    assert_eq!(boundary, groups[1].id);
    assert_eq!(
        interior_constraints,
        vec![PathRef::Native(groups[0].id.clone())]
    );
    let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
    assert_eq!(
        codes,
        vec![
            crate::loss::F3dLossCode::SurfacePatchUnorderedReferenceRunsAssumed.kind(),
            crate::loss::F3dLossCode::SurfacePatchInteriorConstraintAssumed.kind(),
        ]
    );
}
