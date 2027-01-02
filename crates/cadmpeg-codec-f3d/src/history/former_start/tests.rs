// SPDX-License-Identifier: Apache-2.0
use super::{bind, Inputs};
use crate::design::extrude_travel::{TravelSides, TravelStart};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::sketches::{Sketch, SketchFrame};
use crate::history::extrude_target::{Target, Targets};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::{distance, extrusion, travel};
use crate::test_support::history::{
    bounded_face_member, changed_boundary_operand, face_name_tag, history_scope, linked_state,
    operand_group_wire, State,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalFaceSense, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";
const FORMER: i64 = 100;
const HELD: i64 = 101;
const REPLACED: i64 = 102;
const CAP: i64 = 106;

fn state(id: i64, planes: &[(i64, f64)]) -> State {
    let mut topology = AsmHistoricalTopology::default();
    for &(face, z) in planes {
        topology.faces.push(face);
        topology.face_senses.push(AsmHistoricalFaceSense {
            face,
            forward: true,
        });
        topology.surfaces.push(face + 1000);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: face + 1000,
        });
        topology.surface_planes.push(AsmHistoricalPlane {
            surface: face + 1000,
            origin: Point3::new(0.0, 0.0, z),
            normal: Vector3::new(0.0, 0.0, 1.0),
        });
    }
    topology.persistent_subentity_tags = planes
        .iter()
        .filter(|(face, _)| *face == FORMER)
        .map(|(face, _)| face_name_tag(*face, "face0", &[0]))
        .collect();
    let versions = planes
        .iter()
        .flat_map(|(face, _)| [*face, face + 1000])
        .map(|slot| AsmEntityVersion {
            entity_ref: slot,
            record_ref: slot,
        })
        .collect();
    let (state, ..) = linked_state(id, None);
    (state, Some(topology), versions)
}

#[derive(Debug)]
struct Case {
    /// The planes of the states 3, 2 and 1. The Extrude leads from 2 to 3.
    states: [&'static [(i64, f64)]; 3],
    held: Option<i64>,
    offset: f64,
}

type Started = (Vec<i64>, Vec<Option<(i64, i64)>>, Option<F3dLossCode>);

/// The start face of an Extrude that travels 2 mm down: the slots of its
/// operand, its state and slot, and the loss.
fn started(case: &Case) -> Started {
    let states = [3, 2, 1].into_iter().zip(case.states);
    let states = states.map(|(id, planes)| state(id, planes)).collect();
    let history = crate::test_support::history::history("history".into(), 0, None, false, states);
    let scope = history_scope(
        "f3d:Design/BulkStream.dat:scope#42",
        DesignFeatureKind::Extrude,
        42,
        Some(3),
        Some(2),
    );
    let mut group: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(GROUP, 42, &[110])).unwrap();
    group.record_index = 100;
    let recipe = changed_boundary_operand();
    let mut operand = bounded_face_member(100, 110, 0);
    operand.recipe_prefix_bytes = recipe.recipe_prefix_bytes;
    operand.recipe_references = recipe.recipe_references;
    operand.recipe_program = recipe.recipe_program;
    operand.recipe_nodes = recipe.recipe_nodes;
    operand.resolved_face_slots = case.held.into_iter().collect();
    operand.resolved_active_face = None;
    let sketch = Sketch {
        id: SketchId::mint("f3d:test:sketch#180").unwrap(),
        name: None,
        visible: None,
        frame: SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let mut travel = travel(DesignExtrudeOperation::Cut, TravelSides::One(distance(2.0)));
    travel.reversed = Some(true);
    travel.start = TravelStart::Faces {
        group: GROUP.into(),
        offset: case.offset,
    };
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let mut operands = [operand];
    let mut targets = Targets::new();
    let losses = bind(
        &[extrusion(&scope, profile, travel)],
        &[sketch],
        &mut Inputs {
            groups: &[group],
            places: &HashMap::new(),
            operands: &mut operands,
            histories: std::slice::from_ref(&history),
            scope_histories: &crate::test_support::history::settled_histories([(
                scope.id.clone(),
                history.id.clone(),
            )]),
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
        },
        &mut targets,
    )
    .unwrap();
    assert!(losses.len() <= 1);
    assert!(losses.iter().all(|loss| loss.is_about(&operands[0].id)));
    let code = losses.first().map(|loss| {
        [
            F3dLossCode::FeatureFaceRecipeOwnNameAssumed,
            F3dLossCode::FeatureFaceOperandFallbackContradicted,
        ]
        .into_iter()
        .find(|code| code.kind() == loss.code)
        .unwrap()
    });
    let target = targets.into_iter().map(|(id, Target { group, face })| {
        assert_eq!((id.as_str(), group.as_str()), (scope.id.as_str(), GROUP));
        face
    });
    let target = target.collect();
    let [operand] = operands;
    (operand.resolved_face_slots, target, code)
}

#[test]
fn an_extrude_starts_at_the_named_face_that_an_earlier_step_deletes() {
    let former = (
        vec![FORMER],
        vec![Some((1, FORMER))],
        Some(F3dLossCode::FeatureFaceRecipeOwnNameAssumed),
    );
    let case = Case {
        states: [
            &[(HELD, 0.0), (CAP, 3.0)],
            &[(HELD, 0.0)],
            &[(FORMER, 5.0), (HELD, 0.0)],
        ],
        held: Some(HELD),
        offset: 0.0,
    };
    assert_eq!(started(&case), former);
    assert_eq!(started(&Case { held: None, ..case }), former);
    let offset = Case {
        states: [
            &[(HELD, 0.0), (CAP, 4.0)],
            &[(HELD, 0.0)],
            &[(FORMER, 5.0), (HELD, 0.0)],
        ],
        held: Some(HELD),
        offset: 1.0,
    };
    assert_eq!(started(&offset), former);
}

#[test]
fn a_start_face_outside_the_travel_to_a_new_cap_is_withdrawn() {
    let case = Case {
        states: [
            &[(HELD, 0.0), (CAP, 3.5)],
            &[(HELD, 0.0)],
            &[(FORMER, 5.0), (HELD, 0.0)],
        ],
        held: Some(HELD),
        offset: 0.0,
    };
    let contradicted = F3dLossCode::FeatureFaceOperandFallbackContradicted;
    assert_eq!(started(&case), (vec![], vec![None], Some(contradicted)));
}

#[test]
fn a_start_face_that_the_caps_allow_stays() {
    let of = |states| Case {
        states,
        held: Some(HELD),
        offset: 0.0,
    };
    for case in [
        // A cap lies at the length, on either side.
        of([
            &[(HELD, 0.0), (CAP, -2.0)],
            &[(HELD, 0.0)],
            &[(FORMER, 0.5), (HELD, 0.0)],
        ]),
        of([
            &[(HELD, 0.0), (CAP, 2.0)],
            &[(HELD, 0.0)],
            &[(FORMER, 4.0), (HELD, 0.0)],
        ]),
        // The travel ends in no material.
        of([
            &[(HELD, 0.0), (CAP, -1.0)],
            &[(HELD, 0.0)],
            &[(FORMER, 5.0), (HELD, 0.0)],
        ]),
        // The new face takes the plane of a deleted one.
        of([
            &[(HELD, 0.0), (CAP, 3.5)],
            &[(HELD, 0.0), (REPLACED, 3.5)],
            &[(FORMER, 5.0), (HELD, 0.0), (REPLACED, 3.5)],
        ]),
        // The entered state holds the named face.
        of([
            &[(FORMER, 5.0), (HELD, 0.0), (CAP, 3.0)],
            &[(FORMER, 5.0), (HELD, 0.0)],
            &[(FORMER, 5.0), (HELD, 0.0)],
        ]),
    ] {
        assert_eq!(started(&case), (vec![HELD], vec![], None), "{case:?}");
    }
}

#[test]
fn is_across_rejects_a_plane_tilted_beyond_angular_tolerance() {
    let angle = 1.0e-4_f64;
    let travel = super::Travel {
        sweep: Vector3::new(0.0, 0.0, 1.0),
        length: 2.0,
        offset: 0.0,
        caps: Vec::new(),
        new_caps: Vec::new(),
        linear_tolerance: 1.0e-8,
        angular_tolerance: 1.0e-6,
    };
    let tilted = AsmHistoricalPlane {
        surface: 1,
        origin: Point3::new(0.0, 0.0, 0.0),
        normal: Vector3::new(angle.sin(), 0.0, angle.cos()),
    };
    assert!(!travel.is_across(&tilted));
}

#[test]
fn an_unread_start_recipe_does_not_claim_no_preceding_face_carries_the_names() {
    let states = [
        state(3, &[(HELD, 0.0), (CAP, 3.5)]),
        state(2, &[(HELD, 0.0)]),
        state(1, &[(FORMER, 5.0), (HELD, 0.0)]),
    ]
    .to_vec();
    let history = crate::test_support::history::history("history".into(), 0, None, false, states);
    let scope = history_scope(
        "f3d:Design/BulkStream.dat:scope#42",
        DesignFeatureKind::Extrude,
        42,
        Some(3),
        Some(2),
    );
    let mut group: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(GROUP, 42, &[110])).unwrap();
    group.record_index = 100;
    let recipe = changed_boundary_operand();
    let mut operand = bounded_face_member(100, 110, 0);
    // Non-standard prefix bytes so OwnOperand::read returns None.
    operand.recipe_prefix_bytes = vec![0; 18].into();
    operand.recipe_references = recipe.recipe_references;
    operand.recipe_program = recipe.recipe_program;
    operand.recipe_nodes = recipe.recipe_nodes;
    operand.resolved_face_slots = vec![HELD];
    operand.resolved_active_face = None;
    let sketch = Sketch {
        id: SketchId::mint("f3d:test:sketch#180").unwrap(),
        name: None,
        visible: None,
        frame: SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let mut travel = travel(DesignExtrudeOperation::Cut, TravelSides::One(distance(2.0)));
    travel.reversed = Some(true);
    travel.start = TravelStart::Faces {
        group: GROUP.into(),
        offset: 0.0,
    };
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let mut operands = [operand];
    let mut targets = Targets::new();
    let losses = bind(
        &[extrusion(&scope, profile, travel)],
        &[sketch],
        &mut Inputs {
            groups: &[group],
            places: &HashMap::new(),
            operands: &mut operands,
            histories: std::slice::from_ref(&history),
            scope_histories: &crate::test_support::history::settled_histories([(
                scope.id.clone(),
                history.id.clone(),
            )]),
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
        },
        &mut targets,
    )
    .unwrap();
    let [loss] = losses.as_slice() else {
        panic!("expected one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureFaceOperandFallbackContradicted.kind()
    );
    assert!(
        !loss.message.contains("no preceding face carries the names"),
        "{}",
        loss.message
    );
}
