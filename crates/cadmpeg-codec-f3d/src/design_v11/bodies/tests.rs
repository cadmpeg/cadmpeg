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
use cadmpeg_ir::Exactness;

use crate::design_v11::body::tests::{group, names, scope, Document, Stated};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::body_ops::{DesignScaleFactors, DesignScaleOperation};
use cadmpeg_f3d_native::records::feature::direct_face::{
    DesignMoveOperation, DesignThickenOperation,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::feature::surface_ops::DesignReplaceFaceOperation;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const BODIES: DesignOperandRole = DesignOperandRole::BODIES_A;
const FACES: DesignOperandRole = DesignOperandRole::ROLE_0X10;
const SHEETS: DesignOperandRole = DesignOperandRole::ROLE_0X5;
const SUPPORT: DesignOperandRole = DesignOperandRole::ROLE_0X21;

fn holding(
    kind: DesignFeatureKind,
    set: impl FnOnce(DesignScopePayloadMut<'_>),
) -> DesignParameterScope {
    let mut scope = scope(kind);
    set(scope.payload_mut());
    scope
}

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

#[test]
fn a_matrix_in_a_scope_of_another_component_than_the_root_is_read_in_its_frame() {
    let motion = DesignMoveOperation {
        transform: moved(1.0),
        scope_body_group: Some(Located {
            value: 100,
            offset: 0,
        }),
        ..DesignMoveOperation::default()
    };
    let component = cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:component#test").unwrap();
    for (component, in_scope, assumed) in [
        (None, true, false),
        (Some(component.clone()), true, true),
        (Some(component), false, false),
    ] {
        let mut motion = motion.clone();
        if !in_scope {
            motion.scope_body_group = None;
        }
        let mut document =
            Document::new([move_scope(motion)]).groups([group(0, 100, &[101], BODIES)]);
        document.component = component;
        let stated = document.stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeatureMoveTransformAssumed),
            assumed
        );
        assert!(transformed(&stated).transformation.resolved.is_some());
    }
}

fn scale_document(factors: DesignScaleFactors) -> Document {
    scale_document_with(factors, &[110], Some([1.0, 2.0, 3.0]), false)
}

fn scale_document_with(
    factors: DesignScaleFactors,
    further: &[u32],
    center: Option<[f64; 3]>,
    assumed_layout: bool,
) -> Document {
    let scope = holding(DesignFeatureKind::Scale, |payload| {
        if let DesignScopePayloadMut::Scale(stored) = payload {
            *stored = Some(DesignScaleOperation {
                body_group_record_index: 100,
                further_body_group_record_indices: further.to_vec(),
                center_record_index: 120,
                center_position: center.map(|center| Located {
                    value: center.map(crate::test_support::real),
                    offset: 0,
                }),
                factors,
                matrix_offset: None,
                assumed_layout,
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

#[test]
fn a_scale_reports_an_unlisted_body_group_and_a_center_without_a_position() {
    let factors = DesignScaleFactors::Uniform {
        factor: cadmpeg_ir::scalar::PositiveReal::new(2.0).unwrap(),
        offset: 0,
    };
    let unlisted = scale_document_with(factors, &[], Some([1.0, 2.0, 3.0]), false).stated();
    assert!(unlisted.noted(F3dLossCode::FeatureScaleUnlistedGroupsAssumed));
    let [(bodies, Exactness::Inferred)] = &unlisted.inexact()[..] else {
        panic!("one inferred field")
    };
    assert!(bodies.get("steps").is_none());
    let unplaced = scale_document_with(factors, &[110], None, false).stated();
    assert!(unplaced.lost("the position of the center"));
    assert_eq!(names(&transformed(&unplaced).bodies), [101, 111]);
}

#[test]
fn a_scale_in_an_assumed_layout_marks_its_bodies_and_its_motion_inferred() {
    let factors = DesignScaleFactors::Uniform {
        factor: cadmpeg_ir::scalar::PositiveReal::new(2.0).unwrap(),
        offset: 0,
    };
    let marks = |assumed_layout| {
        scale_document_with(factors, &[110], Some([1.0, 2.0, 3.0]), assumed_layout)
            .stated()
            .inexact()
    };
    assert!(marks(false).is_empty());
    let [(bodies, Exactness::Inferred), (motion, Exactness::Inferred)] = &marks(true)[..] else {
        panic!("two inferred fields")
    };
    assert!(bodies.is_array() || bodies.is_object());
    assert!(motion["steps"].is_array());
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
    use cadmpeg_f3d_native::records::feature::combine::DesignCombineBodyNode;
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

#[test]
fn a_replace_face_identity_assumption_names_the_identity() {
    use crate::loss::F3dLossCode;
    let identity = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
    let scope = holding(DesignFeatureKind::ReplaceFace, |payload| {
        let DesignScopePayloadMut::ReplaceFace(slot) = payload else {
            panic!("ReplaceFace scope");
        };
        let mut stored = replacement(false);
        stored.trailing_identity = identity.to_owned().try_into().unwrap();
        *slot = Some(stored);
    });
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], FACES), group(2, 110, &[111], SUPPORT)])
        .stated();
    assert!(crate::design_v11::body::tests::noted_with(
        &stated,
        F3dLossCode::ReplaceFaceIdentityAssumed,
        identity,
    ));
}
