// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::surface::{Patch, PatchBounds, PatchEdge};
use cadmpeg_ir::design::options::{Boolean, NativeOption, SectionCondition, SheetOutput, Solidify};
use cadmpeg_ir::scalar::PositiveReal;

use crate::design_v11::body::tests::{group, names, scope, Document, Stated};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::surface_ops::{
    DesignPatchContinuity, DesignSurfacePatchBoundary, DesignSurfacePatchNormalState,
};
use crate::records::identity::{Located, ReferenceRun};
use crate::records::topology::extrude_selection::DesignOperandRole;

const BOUNDARY: DesignOperandRole = DesignOperandRole::BODIES_A;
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
