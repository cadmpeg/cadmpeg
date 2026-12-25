// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{TransformBodies, TransformMode};
use cadmpeg_ir::design::ops::dressup::Thicken;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Thickness, WallSide};
use cadmpeg_ir::design::selection::{
    Continuity, MemberOrder, Picks, Propagation, Selection, SelectionRule,
};

use crate::design_v11::body::tests::{group, names, scope, Document, Stated};
use crate::records::feature::direct_face::{DesignMoveOperation, DesignThickenOperation};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::surface_ops::DesignReplaceFaceOperation;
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
