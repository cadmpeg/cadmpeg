// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::surface::{Patch, PatchBounds, PatchEdge};
use cadmpeg_ir::design::options::{Boolean, NativeOption, SectionCondition, SheetOutput, Solidify};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::scalar::PositiveReal;

use crate::design_v11::body::tests::{group, names, noted_with, scope, Document, Stated};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::surface_ops::{
    DesignPatchContinuity, DesignSurfacePatchBoundary, DesignSurfacePatchNormalState,
    DesignSurfacePatchSelection,
};
use crate::records::identity::{Located, ReferenceRun};
use crate::records::topology::extrude_selection::DesignOperandRole;

const PROFILE: DesignOperandRole = DesignOperandRole::PROFILE;
const BOUNDARY: DesignOperandRole = DesignOperandRole::BODIES_A;
const INTERIOR: DesignOperandRole = DesignOperandRole::ROLE_0X21;

fn patch_scope(references: &[u32], length: u64) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::SurfacePatch);
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(references.to_vec());
            draft.frame_length = length;
            draft.paired_byte_offset = draft.byte_offset + length;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn settings(
    ordinal: u32,
    model_reference: u32,
    continuity: DesignPatchContinuity,
    scale: f64,
) -> DesignSurfacePatchBoundary {
    DesignSurfacePatchBoundary {
        scope_reference_ordinal: ordinal,
        record_index: model_reference + 2,
        is_seed_selection: ordinal == 2,
        continuity,
        flip: 2,
        scale: crate::test_support::real(scale),
        model_reference,
    }
}

/// A patch with a fixed path of two segments and its tool body last.
fn fixed(
    boundaries: Vec<DesignSurfacePatchBoundary>,
    normal: Option<DesignSurfacePatchNormalState>,
) -> Document {
    let mut scope = patch_scope(&[100, 101, 102, 110, 111, 112, 120], 384);
    if let DesignScopePayloadMut::SurfacePatch(patch) = scope.payload_mut() {
        patch.boundaries = boundaries;
        patch.normal = normal;
    }
    Document::new([scope]).groups([
        group(0, 100, &[101], BOUNDARY),
        group(3, 110, &[111], BOUNDARY),
    ])
}

fn patch(stated: &Stated) -> &Patch {
    let FeatureOperation::Patch(patch) = &stated.operation else {
        panic!("expected a patch")
    };
    patch
}

fn outer(patch: &Patch) -> &[PatchEdge] {
    let PatchBounds::Loops { outer, inner } = &patch.bounds else {
        panic!("expected boundary segments")
    };
    assert!(inner.is_empty());
    outer
}

#[test]
fn each_segment_of_a_fixed_path_states_its_curve_and_condition() {
    let stated = fixed(
        vec![
            settings(2, 100, DesignPatchContinuity::Tangent, -1.0),
            settings(5, 110, DesignPatchContinuity::Curvature, 0.75),
        ],
        Some(DesignSurfacePatchNormalState::Explicit {
            reversed: Located {
                value: true,
                offset: 31,
            },
        }),
    )
    .stated();
    assert!(stated.complete());
    let patch = patch(&stated);
    let [first, second] = outer(patch) else {
        panic!("expected two segments")
    };
    assert_eq!(names(&first.curve), [101]);
    assert_eq!(
        first.condition,
        Some(SectionCondition::Tangent {
            support: None,
            weight: PositiveReal::new(0.5).map(Dimension::Literal),
            flip: None,
        })
    );
    assert_eq!(names(&second.curve), [111]);
    assert_eq!(
        second.condition,
        Some(SectionCondition::Curvature {
            support: None,
            weight: PositiveReal::new(0.75).map(Dimension::Literal),
            flip: None,
        })
    );
    assert_eq!(patch.passing, None);
    assert_eq!(
        patch.output,
        SheetOutput {
            solid: Some(Solidify::Sheet),
            boolean: Some(Boolean::NewBody),
        }
    );
    let flag = |value| NativeOption::Bool(Dimension::Literal(value));
    let side = || NativeOption::Integer(Dimension::Literal(2));
    for (name, value) in [
        (
            cadmpeg_ir::codec_name!("f3d:patch_reverse_normal"),
            flag(true),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:patch_flip"),
            NativeOption::List(vec![side(), side()]),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:patch_seed_selection"),
            NativeOption::List(vec![flag(true), flag(false)]),
        ),
    ] {
        assert_eq!(patch.native_options.get(&name), Some(&value));
    }
}

#[test]
fn a_boundary_weight_that_is_not_positive_is_not_stated() {
    let stated = fixed(
        vec![
            settings(2, 100, DesignPatchContinuity::Tangent, 0.0),
            settings(5, 110, DesignPatchContinuity::Connected, 0.0),
        ],
        None,
    )
    .stated();
    assert!(stated.marked && stated.lost("the weight of a boundary condition"));
    let [first, second] = outer(patch(&stated)) else {
        panic!("expected two segments")
    };
    assert_eq!(
        first.condition,
        Some(SectionCondition::Tangent {
            support: None,
            weight: None,
            flip: None,
        })
    );
    assert_eq!(
        second.condition,
        Some(SectionCondition::Free { support: None })
    );
}

#[test]
fn an_unknown_continuity_keeps_its_ordinal() {
    let stated = fixed(
        vec![
            settings(2, 100, DesignPatchContinuity::Unknown(7), -1.0),
            settings(5, 110, DesignPatchContinuity::Connected, -1.0),
        ],
        None,
    )
    .stated();
    assert!(stated.complete());
    assert_eq!(
        outer(patch(&stated))[0].condition,
        Some(SectionCondition::Native(cadmpeg_core::nonblank_literal!(
            "f3d:patch-continuity-7"
        )))
    );
}

#[test]
fn an_unsupported_normal_is_not_stated() {
    let stated = fixed(
        vec![
            settings(2, 100, DesignPatchContinuity::Connected, -1.0),
            settings(5, 110, DesignPatchContinuity::Connected, -1.0),
        ],
        Some(DesignSurfacePatchNormalState::Unsupported),
    )
    .stated();
    assert!(stated.marked && stated.lost("the side of the normal"));
    assert_eq!(outer(patch(&stated)).len(), 2);
}

#[test]
fn a_reference_table_of_no_known_form_leaves_the_boundary_unread() {
    let stated = fixed(
        vec![settings(2, 100, DesignPatchContinuity::Connected, -1.0)],
        None,
    )
    .stated();
    assert!(!stated.marked && stated.lost("the boundary"));
    let [segment] = outer(patch(&stated)) else {
        panic!("expected one segment")
    };
    assert_eq!(segment.curve.picks, Picks::Unread);
    assert_eq!(segment.condition, None);
}

#[test]
fn one_group_bounds_a_patch_in_position() {
    let stated = Document::new([patch_scope(&[100, 101, 102, 103], 277 + 44)])
        .groups([group(0, 100, &[101, 102], BOUNDARY)])
        .stated();
    assert!(stated.complete());
    let patch = patch(&stated);
    let [segment] = outer(patch) else {
        panic!("expected one segment")
    };
    assert_eq!(names(&segment.curve), [101, 102]);
    assert_eq!(
        segment.condition,
        Some(SectionCondition::Free { support: None })
    );
    assert!(patch.native_options.is_empty());
}

#[test]
fn interior_groups_are_passed_through() {
    let mut scope = patch_scope(&[100, 101, 102, 103, 110, 111, 112], 400);
    if let DesignScopePayloadMut::SurfacePatch(patch) = scope.payload_mut() {
        patch.boundaries = vec![settings(6, 110, DesignPatchContinuity::Connected, -1.0)];
        patch.selection = Some(DesignSurfacePatchSelection {
            settings: vec![112],
            interior_groups: vec![100],
            tool_body: 103,
        });
    }
    let stated = Document::new([scope])
        .groups([
            group(0, 100, &[101, 102], INTERIOR),
            group(4, 110, &[111], BOUNDARY),
        ])
        .stated();
    assert!(stated.complete());
    let patch = patch(&stated);
    assert_eq!(names(&outer(patch)[0].curve), [111]);
    assert_eq!(names(patch.passing.as_ref().unwrap()), [101, 102]);
}

/// A patch whose group runs follow the reference table `references`: the
/// interior group 100, the boundary group 110, and the group 130 of the
/// interior role that the interior list does not name.
fn with_interior_groups(references: &[u32]) -> Stated {
    let position = |record| {
        let position = references.iter().position(|other| *other == record);
        position.map(|position| u32::try_from(position).unwrap())
    };
    let mut scope = patch_scope(references, 400);
    if let DesignScopePayloadMut::SurfacePatch(patch) = scope.payload_mut() {
        patch.boundaries = vec![settings(
            position(112).unwrap(),
            110,
            DesignPatchContinuity::Connected,
            -1.0,
        )];
        patch.selection = Some(DesignSurfacePatchSelection {
            settings: vec![112],
            interior_groups: vec![100],
            tool_body: 103,
        });
    }
    let groups = [
        (100, &[101, 102][..], INTERIOR),
        (110, &[111][..], BOUNDARY),
        (130, &[131][..], INTERIOR),
    ];
    Document::new([scope])
        .groups(groups.into_iter().filter_map(|(record, members, role)| {
            Some(group(position(record)?, record, members, role))
        }))
        .stated()
}

#[test]
fn each_assumption_on_the_interior_groups_of_a_patch_is_a_loss() {
    let unordered = F3dLossCode::SurfacePatchUnorderedReferenceRunsAssumed;
    let interior = F3dLossCode::SurfacePatchInteriorConstraintAssumed;
    let unnamed = F3dLossCode::SurfacePatchUnnamedGroupsAssumedInactive;
    for (references, out_of_order, inactive) in [
        (&[100, 101, 102, 103, 110, 111, 112][..], false, false),
        (&[110, 111, 112, 100, 101, 102, 103][..], true, false),
        (
            &[100, 101, 102, 103, 110, 111, 112, 130, 131][..],
            false,
            true,
        ),
    ] {
        let stated = with_interior_groups(references);
        assert!(noted_with(&stated, interior, " 1 interior groups "));
        assert_eq!(stated.noted(unordered), out_of_order, "{references:?}");
        assert_eq!(
            noted_with(&stated, unnamed, " 1 interior-role groups "),
            inactive
        );
        let patch = patch(&stated);
        assert_eq!(names(&outer(patch)[0].curve), [111]);
        assert_eq!(names(patch.passing.as_ref().unwrap()), [101, 102]);
    }
}

#[test]
fn sketch_boundaries_bound_a_patch_by_a_profile() {
    let stated = Document::new([patch_scope(&[99, 100, 101, 110, 111], 400)])
        .groups([
            group(1, 100, &[101], PROFILE),
            group(3, 110, &[111], PROFILE),
        ])
        .stated();
    assert!(stated.complete());
    let PatchBounds::Profile(profile) = &patch(&stated).bounds else {
        panic!("expected a profile")
    };
    assert_eq!(names(profile), [101, 111]);
}
