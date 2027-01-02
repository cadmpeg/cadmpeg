// SPDX-License-Identifier: Apache-2.0
use super::bind;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::sketches::{Sketch, SketchFrame};
use crate::history::extrude_target::Inputs;
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::{distance, extrusion, travel};
use crate::test_support::history::{
    bounded_face_member, changed_boundary_operand, face_name_tag, history_scope, linked_state,
    operand_group_wire, tetrahedron_topology,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalFaceSense,
    AsmHistoricalPersistentSubentityTag, AsmHistoricalPlane,
};
use cadmpeg_f3d_native::ids::brep_face_id;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";
const CAP: i64 = 106;

struct Case {
    /// The heights of the named faces 100 and 101 and of a changed face.
    heights: [f64; 3],
    updated: &'static [i64],
    offset: f64,
    reversed: bool,
    /// The faces that repeat the names of the own face in full.
    namesakes: &'static [i64],
    end: Option<TravelEnd>,
}

const CASE: Case = Case {
    heights: [5.0, 8.0, 7.0],
    updated: &[100],
    offset: 0.0,
    reversed: false,
    namesakes: &[],
    end: None,
};

/// The face at which an Extrude over 2 mm starts, whose start member names the
/// faces 100 and 101.
fn started(case: &Case) -> Vec<i64> {
    let mut topology = tetrahedron_topology();
    topology.faces.push(CAP);
    for (face, z) in [100, 101, CAP].into_iter().zip(case.heights) {
        let surface = face + 1000;
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: surface,
        });
        topology.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(0.0, 0.0, z),
            normal: Vector3::new(0.0, 0.0, 1.0),
        });
        topology.face_senses.push(AsmHistoricalFaceSense {
            face,
            forward: true,
        });
    }
    let recipe = changed_boundary_operand();
    let own = &recipe.recipe_references[0];
    for &face in case.namesakes {
        topology
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                token_integer: own.token_integer,
                discriminator: own.discriminator,
                ..face_name_tag(face, &own.token, &[own.design_reference])
            });
    }
    let mut states = [2, 1]
        .map(|state_id| {
            let mut state = linked_state(state_id, None);
            state.1 = Some(topology.clone());
            state.2 = case
                .updated
                .iter()
                .chain(&[CAP])
                .map(|&entity_ref| AsmEntityVersion {
                    entity_ref,
                    record_ref: state_id,
                })
                .collect();
            state
        })
        .to_vec();
    for (node_index, (state, ..)) in (0..).zip(&mut states) {
        state.node_index = node_index;
    }
    let history = crate::test_support::history::history("history".into(), 0, None, false, states);
    let scope = history_scope(
        "f3d:Design/BulkStream.dat:scope#42",
        DesignFeatureKind::Extrude,
        42,
        Some(2),
        Some(1),
    );
    let mut group: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(GROUP, 42, &[110])).unwrap();
    group.record_index = 100;
    let mut operand = bounded_face_member(100, 110, 0);
    operand.recipe_prefix_bytes = recipe.recipe_prefix_bytes;
    operand.recipe_references = recipe.recipe_references;
    operand.recipe_program = recipe.recipe_program;
    operand.recipe_nodes = recipe.recipe_nodes;
    operand.recipe_references[0].candidate_faces = vec![brep_face_id(100), brep_face_id(101)];
    operand.resolved_face_slots.clear();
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
    let mut travel = travel(
        DesignExtrudeOperation::Join,
        TravelSides::One(case.end.clone().unwrap_or_else(|| distance(2.0))),
    );
    travel.reversed = Some(case.reversed);
    travel.start = TravelStart::Faces {
        group: GROUP.into(),
        offset: case.offset,
    };
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let mut operands = [operand];
    let losses = bind(
        &[extrusion(&scope, profile, travel)],
        &[sketch],
        &mut Inputs {
            groups: &[group],
            places: &HashMap::new(),
            operands: &mut operands,
            own_names: &mut Vec::new(),
            histories: std::slice::from_ref(&history),
            scope_histories: &crate::test_support::history::settled_histories([(
                scope.id.clone(),
                history.id.clone(),
            )]),
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
            state_indexes: &crate::history::state_index::StateIndexStore::default(),
        },
    );
    let [operand] = operands;
    assert_eq!(losses.len(), operand.resolved_face_slots.len());
    let assumed = F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind();
    assert!(losses
        .iter()
        .all(|loss| loss.code == assumed && loss.is_about(&operand.id)));
    operand.resolved_face_slots
}

#[test]
fn an_extrude_starts_at_the_named_face_that_it_changes_at_its_length_from_a_cap() {
    let of = |heights, updated| Case {
        heights,
        updated,
        ..CASE
    };
    assert_eq!(started(&CASE), [100]);
    assert_eq!(started(&of([5.0, 8.0, 10.0], &[100, 101])), [101]);
    let reversed = Case {
        heights: [5.0, 8.0, 3.0],
        reversed: true,
        ..CASE
    };
    assert_eq!(started(&reversed), [100]);
    let offset = Case {
        heights: [5.0, 8.0, 8.0],
        offset: 1.0,
        ..CASE
    };
    assert_eq!(started(&offset), [100]);

    for refused in [
        of([5.0, 8.0, 7.0], &[]),
        of([5.0, 8.0, 3.0], &[100]),
        of([5.0, 5.0, 7.0], &[100, 101]),
    ] {
        assert!(started(&refused).is_empty(), "{:?}", refused.heights);
    }
}

#[test]
fn an_extrude_without_a_cap_starts_at_the_one_changed_face_with_every_name() {
    let of = |namesakes, updated| Case {
        heights: [5.0, 8.0, 3.0],
        namesakes,
        updated,
        ..CASE
    };
    assert_eq!(started(&of(&[100], &[100])), [100]);
    assert_eq!(started(&of(&[100, 101], &[101])), [101]);
    for end in [TravelEnd::ThroughAll, TravelEnd::Unread] {
        let open = Case {
            end: Some(end),
            ..of(&[100, 101], &[100])
        };
        assert_eq!(started(&open), [100]);
    }
    let moved = |namesakes| Case {
        offset: 0.5,
        ..of(namesakes, &[100])
    };
    assert_eq!(started(&moved(&[100])), [100]);

    for refused in [
        of(&[100, 101], &[100, 101]),
        of(&[101], &[100]),
        of(&[], &[100]),
        moved(&[100, 101]),
    ] {
        assert!(started(&refused).is_empty(), "{:?}", refused.namesakes);
    }
}
