// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{ScaleFactors, TransformBodies, TransformMode, TransformStep};
use cadmpeg_ir::design::ops::dressup::Thicken;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Thickness, WallSide};
use cadmpeg_ir::design::selection::{
    Continuity, MemberOrder, Picks, Propagation, Selection, SelectionRule,
};
use cadmpeg_ir::scalar::NonZeroReal;

use crate::design_v11::body::tests::{
    group, names, noted_with, referring, scope, Document, Stated,
};
use crate::loss::F3dLossCode;
use crate::records::feature::align::{DesignAlignEnvelope, DesignAlignForm};
use crate::records::feature::body_ops::{DesignScaleFactors, DesignScaleOperation};
use crate::records::feature::direct_face::{
    DesignModifyOperation, DesignMoveForm, DesignMoveOperation, DesignMovePrefix,
    DesignMoveReference, DesignThickenOperation,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::surface_ops::DesignReplaceFaceOperation;
use crate::records::identity::Located;
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::extrude_selection::DesignOperandRole;

const BODIES: DesignOperandRole = DesignOperandRole::BODIES_A;
const FACES: DesignOperandRole = DesignOperandRole::ROLE_0X10;
const SHEETS: DesignOperandRole = DesignOperandRole::ROLE_0X5;
const SUPPORT: DesignOperandRole = DesignOperandRole::ROLE_0X21;

/// The scope of `kind` whose payload `set` fills.
fn holding(
    kind: DesignFeatureKind,
    set: impl FnOnce(DesignScopePayloadMut<'_>),
) -> DesignParameterScope {
    let mut scope = scope(kind);
    set(scope.payload_mut());
    scope
}

/// The record names of the seeds of a chained selection, and whether the chain
/// is on.
fn seeds<O: MemberOrder + Clone>(selection: &Selection<O>) -> (Vec<i64>, bool) {
    let Picks::Rule { terms, .. } = &selection.picks else {
        panic!("expected a rule")
    };
    let [term] = terms.as_slice() else {
        panic!("expected one term")
    };
    assert_eq!(term.rule, SelectionRule::Explicit);
    let chain = match &term.propagation {
        Some(Propagation::Connected {
            continuity: Some(Continuity::G1),
            angle: None,
            gap: None,
        }) => true,
        Some(Propagation::Off) => false,
        _ => panic!("expected a stored chain"),
    };
    let picks = Selection {
        at: selection.at.clone(),
        picks: Picks::Named(term.seeds.clone()),
        native: None,
    };
    (names::<O>(&picks), chain)
}

fn thicken(operation: Option<DesignThickenOperation>) -> Document {
    let scope = holding(DesignFeatureKind::Thicken, |payload| {
        if let DesignScopePayloadMut::Thicken(stored) = payload {
            *stored = operation;
        }
    });
    Document::new([scope]).groups([group(0, 100, &[101], SHEETS), group(2, 110, &[111], BODIES)])
}

fn thickened(stated: &Stated) -> &Thicken {
    let FeatureOperation::Thicken(thicken) = &stated.operation else {
        panic!("expected a thicken")
    };
    thicken
}

fn stored_thickness(signed: f64, symmetric: bool) -> DesignThickenOperation {
    DesignThickenOperation {
        signed_thickness: Some(crate::test_support::real(signed)),
        thickness_record_index: 120,
        symmetric,
        tangent_chain: true,
        group_record_indices: vec![100],
        ..DesignThickenOperation::default()
    }
}

/// A one-sided thicken whose parameter holds `value` and owns the thickness.
fn bound_thicken(signed: f64, value: f64) -> Stated {
    use crate::design_v11::body::tests::{SCOPE, STREAM};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    let mut document = thicken(Some(stored_thickness(signed, false))).parameter(
        "Thickness",
        ValueKind::Quantity(Quantity::LENGTH),
        ParameterValue::Number(crate::test_support::real(value)),
    );
    let native = format!("{STREAM}:design-parameter#19");
    document.parameters[0].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    document.places.insert(
        native,
        crate::design_v11::parameters::OwnerPlace {
            list: (STREAM.to_owned(), SCOPE),
            ordinal: 0,
            owner_index: 120,
            evaluated: crate::test_support::real(signed),
        },
    );
    document.stated()
}

#[test]
fn a_one_sided_thicken_binds_its_parameter_on_the_side_of_its_sign() {
    let stated = bound_thicken(0.2, 2.0);
    assert!(stated.complete());
    assert!(matches!(
        thickened(&stated).thickness,
        Some(Thickness::OneSide {
            value: Some(Dimension::Parameter(_)),
            side: Some(WallSide::Outside),
        })
    ));

    let stated = bound_thicken(-0.2, -2.0);
    assert!(stated.complete());
    let Some(Thickness::Offsets {
        outside: Some(Dimension::Literal(outside)),
        inside: Some(Dimension::Negated(_)),
    }) = &thickened(&stated).thickness
    else {
        panic!("expected the inside offset to bind the parameter negated")
    };
    assert_eq!(outside.get(), 0.0);
}

/// The stored set of `selection`, whose tangent chain states no seed.
fn expanded<O: MemberOrder + Clone>(selection: &Selection<O>, options: &NativeOptions) -> Vec<i64> {
    let Picks::Rule {
        terms,
        resolved: Some(resolved),
        ..
    } = &selection.picks
    else {
        panic!("expected a stored set")
    };
    assert!(terms.is_empty());
    assert_eq!(
        options[&cadmpeg_ir::codec_name!("f3d:tangent_chain")],
        NativeOption::Bool(Dimension::Literal(true))
    );
    names(&Selection::<O> {
        at: selection.at.clone(),
        picks: Picks::Named(resolved.clone()),
        native: None,
    })
}

#[test]
fn the_members_of_a_tangent_chain_are_its_stored_set() {
    let mut document = thicken(Some(stored_thickness(0.2, false)));
    let one = document.stated();
    assert_eq!(seeds(&thickened(&one).faces), (vec![101], true));
    assert!(thickened(&one).native_options.is_empty());
    document.records.design_construction_operand_groups.clear();
    let stated = document
        .groups([group(0, 100, &[101, 102], SHEETS)])
        .stated();
    assert!(stated.complete());
    let thicken = thickened(&stated);
    assert_eq!(
        expanded(&thicken.faces, &thicken.native_options),
        [101, 102]
    );

    let scope = holding(DesignFeatureKind::ReplaceFace, |payload| {
        if let DesignScopePayloadMut::ReplaceFace(payload) = payload {
            *payload = Some(replacement(true));
        }
    });
    let stated = Document::new([scope])
        .groups([
            group(0, 100, &[101, 102], FACES),
            group(2, 110, &[111], SUPPORT),
        ])
        .stated();
    let FeatureOperation::ReplaceFaces(replace) = &stated.operation else {
        panic!("expected replaced faces")
    };
    assert_eq!(
        expanded(&replace.faces, &replace.native_options),
        [101, 102]
    );
}

fn moved(x: f64) -> SketchPlacementMatrix {
    [
        [x, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    .try_into()
    .unwrap()
}

fn transformed(stated: &Stated) -> &TransformBodies {
    let FeatureOperation::TransformBodies(transform) = &stated.operation else {
        panic!("expected a transformation")
    };
    assert_eq!(transform.mode, Some(TransformMode::Move));
    transform
}

fn move_scope(motion: DesignMoveOperation) -> DesignParameterScope {
    holding(DesignFeatureKind::Move, |payload| {
        if let DesignScopePayloadMut::Move(stored) = payload {
            *stored = Some(motion);
        }
    })
}

#[test]
fn a_matrix_that_reflects_is_no_motion() {
    let stated = Document::new([move_scope(DesignMoveOperation {
        transform: moved(-1.0),
        ..DesignMoveOperation::default()
    })])
    .groups([group(0, 100, &[101], BODIES)])
    .stated();
    assert!(stated.marked);
    assert!(stated.lost("the motion"));
    let transform = transformed(&stated);
    assert_eq!(names(&transform.bodies), [101]);
    assert_eq!(transform.transformation.resolved, None);
}

fn scale_document(factors: DesignScaleFactors) -> Document {
    let scope = holding(DesignFeatureKind::Scale, |payload| {
        if let DesignScopePayloadMut::Scale(stored) = payload {
            *stored = Some(DesignScaleOperation {
                body_group_record_index: 100,
                further_body_group_record_indices: vec![110],
                center_record_index: 120,
                center_position: Some(Located {
                    value: [1.0, 2.0, 3.0].map(crate::test_support::real),
                    offset: 0,
                }),
                factors,
                matrix_offset: None,
            });
        }
    });
    Document::new([scope]).groups([group(0, 100, &[101], BODIES), group(2, 110, &[111], BODIES)])
}

#[test]
fn a_scale_per_axis_takes_the_parameter_of_each_axis() {
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};

    let two = cadmpeg_ir::scalar::PositiveReal::new(2.0).unwrap();
    let mut document = scale_document(DesignScaleFactors::PerAxis {
        factors: [two; 3],
        offsets: [0; 3],
    });
    for role in ["ScaleZ", "ScaleX"] {
        document = document.parameter(
            role,
            ValueKind::Quantity(Quantity::REAL),
            ParameterValue::Number(crate::test_support::real(2.0)),
        );
    }
    let [z, x] = [0, 1].map(|index| document.parameters[index].id.clone());
    let stated = document.stated();
    let [TransformStep::Scale {
        factors: Some(ScaleFactors::PerAxis { factors, .. }),
        ..
    }] = transformed(&stated).transformation.steps.as_slice()
    else {
        panic!("expected a scale per axis")
    };
    assert_eq!(
        *factors,
        [
            Some(Dimension::Parameter(x)),
            NonZeroReal::new(2.0).map(Dimension::Literal),
            Some(Dimension::Parameter(z)),
        ]
    );
}

fn replacement(tangent_chain: bool) -> DesignReplaceFaceOperation {
    DesignReplaceFaceOperation {
        tangent_chain,
        flagged_prefix_word: None,
        replacement_group_record_indices: vec![110],
        target_group_record_indices: vec![100],
        trailing_identity: "00000000-0000-0000-0000-000000000000"
            .to_owned()
            .try_into()
            .unwrap(),
    }
}

#[test]
fn members_of_one_group_bind_to_their_own_bodies() {
    use crate::design::decode::body_reference_tails::TailBodyNodes;
    use crate::design_v11::body::tests::{picks, scope_at, STREAM};
    use crate::records::feature::combine::DesignCombineBodyNode;
    use cadmpeg_ir::design::selection::{NativeOwner, PickTarget};

    let creator = scope_at(DesignFeatureKind::Split, 3);
    let id = crate::record_ids::neutral_feature_id(&creator);
    let mut document = Document::new(vec![scope(DesignFeatureKind::RemoveBody), creator])
        .groups([group(0, 100, &[21, 22], BODIES)]);
    document.body_tails = [21, 22]
        .into_iter()
        .map(|record| TailBodyNodes {
            tail_id: format!("{STREAM}:design-body-reference-tail#{record}"),
            tail_record_index: u64::from(record),
            nodes: vec![DesignCombineBodyNode {
                record_index: record + 10,
                body_entity_suffix: record,
                creating_scope_record_index: 3,
            }],
        })
        .collect();
    let stated = document.stated();
    let FeatureOperation::DeleteBodies(operation) = &stated.operation else {
        panic!("expected DeleteBodies")
    };
    assert_eq!(names(&operation.bodies), [31, 32]);
    for pick in picks(&operation.bodies) {
        assert_eq!(
            pick.target,
            PickTarget::Native {
                within: Some(NativeOwner::Feature(id.clone())),
            }
        );
    }
}

fn modify_scope(references: &[u32]) -> DesignParameterScope {
    let scope = holding(DesignFeatureKind::Modify, |payload| {
        if let DesignScopePayloadMut::Modify(stored) = payload {
            *stored = Some(DesignModifyOperation {
                motion: motion(),
                body_group_record_indices: vec![110],
                body_count_offset: 0,
            });
        }
    });
    referring(scope, references)
}

#[test]
fn the_body_groups_that_a_modify_does_not_list_are_named_in_a_loss() {
    let stated = Document::new([modify_scope(&[90, 100, 101, 110, 111])])
        .groups([group(1, 100, &[101], BODIES), group(3, 110, &[111], BODIES)])
        .stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureModifyUnlistedGroupsAssumed,
        "[100]"
    ));
    assert!(!stated.noted(F3dLossCode::FeatureModifyTableAssumed));
    assert!(!stated.noted(F3dLossCode::FeatureModifyStateAssumed));
    let transform = transformed(&stated);
    assert_eq!(names(&transform.bodies), [111]);
    assert_eq!(fixed_rows(&transform.transformation.steps[0]), MOVED);
}

#[test]
fn a_modify_reference_that_is_no_group_before_its_member_is_named_in_a_loss() {
    let stated = Document::new([modify_scope(&[90, 100, 105, 110, 111])])
        .groups([group(1, 100, &[101], BODIES), group(3, 110, &[111], BODIES)])
        .stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureModifyTableAssumed,
        "the references [100] "
    ));
    let transform = transformed(&stated);
    assert_eq!(names(&transform.bodies), [111]);
    assert_eq!(fixed_rows(&transform.transformation.steps[0]), MOVED);
}

#[test]
fn a_modify_with_a_history_state_names_the_state_in_a_loss() {
    let mut scope = modify_scope(&[90, 100, 101, 110, 111]);
    scope
        .try_edit(|draft| draft.history_state_id = Some(6))
        .unwrap();
    let stated = Document::new([scope])
        .groups([group(1, 100, &[101], BODIES), group(3, 110, &[111], BODIES)])
        .stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureModifyStateAssumed,
        "history state 6 "
    ));
    assert_eq!(
        fixed_rows(&transformed(&stated).transformation.steps[0]),
        MOVED
    );
}

/// An Align whose constructor at record 806 states the motion, or omits its
/// matrix.
fn aligned(matrix_omitted: bool) -> Stated {
    let located = |value| Located { value, offset: 0 };
    let transform = if matrix_omitted {
        SketchPlacementMatrix::IDENTITY
    } else {
        moved(1.0)
    };
    let scope = holding(DesignFeatureKind::Align, |payload| {
        if let DesignScopePayloadMut::Align(stored) = payload {
            *stored = Some(DesignAlignEnvelope {
                form: DesignAlignForm::Compact,
                first_reference: located(806),
                source_code: located(7),
                second_reference: located(100),
                construction: None,
                motion: Some(DesignMoveOperation {
                    transform,
                    transform_record_index: 806,
                    form: DesignMoveForm::Form4,
                    prefix: Some(DesignMovePrefix {
                        references: std::array::from_fn(|_| DesignMoveReference::Null),
                        codes: [0; 2],
                        matrix_omitted,
                        leading: None,
                    }),
                    ..DesignMoveOperation::default()
                }),
            });
        }
    });
    Document::new([scope])
        .groups([group(0, 100, &[101], BODIES)])
        .stated()
}

#[test]
fn an_align_states_the_motion_of_its_constructor_with_a_loss() {
    let stated = aligned(false);
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureAlignMotionAssumed,
        "constructor 806 "
    ));
    assert!(!stated.noted(F3dLossCode::FeatureAlignIdentityAssumed));
    let transform = transformed(&stated);
    assert_eq!(names(&transform.bodies), [101]);
    assert_eq!(fixed_rows(&transform.transformation.steps[0]), MOVED);
}

#[test]
fn an_align_without_a_matrix_is_read_as_no_motion_with_a_loss() {
    let stated = aligned(true);
    assert!(stated.noted(F3dLossCode::FeatureAlignMotionAssumed));
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureAlignIdentityAssumed,
        "constructor 806 "
    ));
    let transform = transformed(&stated);
    assert_eq!(names(&transform.bodies), [101]);
    assert_eq!(
        transform.transformation.resolved.unwrap().affine_rows(),
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]
    );
}

#[test]
fn the_body_groups_that_a_matrix_scale_does_not_list_are_named_in_a_loss() {
    let two = cadmpeg_ir::scalar::PositiveReal::new(2.0).unwrap();
    for (matrix_offset, assumed) in [(None, false), (Some(400), true)] {
        let scope = holding(DesignFeatureKind::Scale, |payload| {
            if let DesignScopePayloadMut::Scale(stored) = payload {
                *stored = Some(DesignScaleOperation {
                    body_group_record_index: 100,
                    further_body_group_record_indices: Vec::new(),
                    center_record_index: 120,
                    center_position: None,
                    factors: DesignScaleFactors::Uniform {
                        factor: two,
                        offset: 0,
                    },
                    matrix_offset,
                });
            }
        });
        let stated = Document::new([scope])
            .groups([group(0, 100, &[101], BODIES), group(2, 110, &[111], BODIES)])
            .stated();
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::FeatureScaleUnlistedGroupsAssumed,
                "[110]"
            ),
            assumed
        );
        let transform = transformed(&stated);
        assert_eq!(names(&transform.bodies), [101]);
        let [TransformStep::Scale { factors, .. }] = transform.transformation.steps.as_slice()
        else {
            panic!("expected one scale")
        };
        assert_eq!(
            factors,
            &NonZeroReal::new(2.0).map(|factor| ScaleFactors::Uniform(Dimension::Literal(factor)))
        );
    }
}

#[test]
fn a_replacement_reads_its_groups_beside_an_unread_prefix_word_and_identity() {
    let cases = [
        (
            DesignReplaceFaceOperation {
                flagged_prefix_word: Some(9),
                ..replacement(true)
            },
            [true, false],
        ),
        (
            DesignReplaceFaceOperation {
                trailing_identity: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                ..replacement(true)
            },
            [false, true],
        ),
    ];
    for (stored, [word, identity]) in cases {
        let stated = replace(Some(stored));
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::ReplaceFaceFlaggedPrefixWordAssumed,
                "prefix word 9 "
            ),
            word
        );
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::ReplaceFaceIdentityAssumed,
                "the trailing identity "
            ),
            identity
        );
        assert!(stated.complete());
        let FeatureOperation::ReplaceFaces(replace) = &stated.operation else {
            panic!("expected replaced faces")
        };
        assert_eq!(seeds(&replace.faces), (vec![101], true));
        assert_eq!(names(&replace.replacement), [111]);
    }
}

/// A translation by 10, 20 and 30 millimetres.
fn motion() -> DesignMoveOperation {
    DesignMoveOperation {
        transform: moved(1.0),
        ..DesignMoveOperation::default()
    }
}

fn fixed_rows(step: &TransformStep) -> [[f64; 4]; 3] {
    let TransformStep::Fixed(fixed) = step else {
        panic!("expected a fixed transform")
    };
    fixed.affine_rows()
}

const MOVED: [[f64; 4]; 3] = [
    [1.0, 0.0, 0.0, 10.0],
    [0.0, 1.0, 0.0, 20.0],
    [0.0, 0.0, 1.0, 30.0],
];

fn replace(stored: Option<DesignReplaceFaceOperation>) -> Stated {
    let scope = holding(DesignFeatureKind::ReplaceFace, |payload| {
        if let DesignScopePayloadMut::ReplaceFace(payload) = payload {
            *payload = stored;
        }
    });
    Document::new([scope])
        .groups([group(0, 100, &[101], FACES), group(2, 110, &[111], SUPPORT)])
        .stated()
}
