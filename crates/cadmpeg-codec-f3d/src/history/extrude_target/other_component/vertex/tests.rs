// SPDX-License-Identifier: Apache-2.0
use super::super::tests::{
    history, history_id, naming_space, own_planes, place, source_scope, EXTRUDE_RECORD, GROUP, OWN,
    SOURCE_RECORD, STREAM, TARGET,
};
use super::super::{Inputs, Withdrawn};
use super::bind;
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides, TravelStart};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::extrude_target::tests::{add_plane, fixture, state};
use crate::test_support::extrusion::{distance, extrusion, travel};
use crate::test_support::history::{
    authored_timeline, bounded_face_member, delta_state, face_name_tag, operand_group_wire,
    three_faces_at_one_vertex, unlocated_recipe_reference,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalFaceSense, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeLimitVertex;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::math::Point3;
use std::collections::HashMap;

const NAMES: [&str; 3] = ["6", "2", "5"];
const START: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#200";
const START_FACE: i64 = 600;

fn corner() -> AsmHistory {
    let id = history_id("a");
    let mut topology = three_faces_at_one_vertex();
    topology.persistent_subentity_tags = [10, 11, 12]
        .into_iter()
        .zip(NAMES)
        .map(|(face, name)| face_name_tag(face, name, &[301]))
        .collect();
    let result = AsmDeltaState {
        next_ref: Some(2),
        ..delta_state(format!("{id}:state#3"), &id, 3)
    };
    let input = delta_state(format!("{id}:state#2"), &id, 2);
    history(
        "a",
        vec![
            (result, Some(topology), Vec::new()),
            (input, Some(AsmHistoricalTopology::default()), Vec::new()),
        ],
    )
}

/// The vertex that a group with a target at the height 7 mm in the component of
/// the Extrude selects, where the Extrude makes faces at the heights `made`.
fn run(made: [f64; 2], offset: f64, names: &[&str]) -> Option<DesignExtrudeLimitVertex> {
    let one = travel(
        DesignExtrudeOperation::NewBody,
        TravelSides::One(to(offset)),
    );
    run_in(own_planes(made), one, &[], names)
}

fn to(offset: f64) -> TravelEnd {
    TravelEnd::Faces {
        group: GROUP.into(),
        offset: Some(offset),
    }
}

/// [`run`] of an Extrude along `travel` that makes the states `own`, where the
/// member of its start group selects `start_faces`.
fn run_in(
    own: AsmHistory,
    travel: ExtrudeTravel,
    start_faces: &[i64],
    names: &[&str],
) -> Option<DesignExtrudeLimitVertex> {
    let sketch = fixture().1;
    let scopes = [
        source_scope(EXTRUDE_RECORD, 2),
        source_scope(SOURCE_RECORD, 3),
    ];
    let scope_histories = crate::test_support::history::settled_histories([
        (scopes[0].id.clone(), history_id("b")),
        (scopes[1].id.clone(), history_id("a")),
    ]);
    let mut group: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(GROUP, EXTRUDE_RECORD, &[110])).unwrap();
    group.record_index = 100;
    let mut start: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(START, EXTRUDE_RECORD, &[210])).unwrap();
    start.record_index = 200;
    let mut operand = bounded_face_member(200, 210, 0);
    operand.resolved_face_slots = start_faces.to_vec();
    let extrusion = extrusion(
        &scopes[0],
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone())),
        travel,
    );
    let references = names
        .iter()
        .map(|name| unlocated_recipe_reference(1, name, 301, &[]))
        .collect();
    let order = [SOURCE_RECORD, EXTRUDE_RECORD].map(u64::from);
    let found = bind(
        std::slice::from_ref(&extrusion),
        &[operand],
        &HashMap::from([(GROUP.to_owned(), references)]),
        &Inputs {
            sketches: &[sketch],
            groups: &[group, start],
            places: &HashMap::from([(
                GROUP.to_owned(),
                LimitPlaces {
                    own: place(OWN, 1.0),
                    target: place(TARGET, 1.7),
                    confirmed: None,
                },
            )]),
            withdrawn: &Withdrawn::new(),
            naming_spaces: &[naming_space(20, TARGET, "a"), naming_space(30, OWN, "b")],
            scopes: &scopes,
            order: crate::design::test_support::order_of(&[authored_timeline(STREAM, &order)]),
            histories: &[corner(), own],
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
            state_indexes: &crate::history::state_index::StateIndexStore::default(),
        },
    )
    .unwrap();
    match found.as_slice() {
        [] => None,
        [(scope, vertex)] => {
            assert_eq!(*scope, scopes[0].id);
            Some(vertex.clone())
        }
        _ => panic!("one group selects one vertex: {found:?}"),
    }
}

#[test]
fn a_new_face_at_the_stored_offset_confirms_a_vertex_of_another_component() {
    for (made, offset, height) in [
        ([0.0, 7.0], 0.0, 0.0),
        ([0.0, 9.0], 2.0, 2.0),
        ([0.0, 5.0], -2.0, -2.0),
        ([0.0, 5.0], 2.0, -2.0),
        ([0.0, 9.0], -2.0, 2.0),
    ] {
        let vertex = run(made, offset, &NAMES).unwrap();
        assert!((vertex.height.get() - height).abs() < 1.0e-12, "{made:?}");
        assert_eq!((vertex.group_record_index, vertex.record_index), (100, 110));
        assert_eq!((vertex.state_id, vertex.slot), (3, 40));
        assert_eq!(vertex.brep_source, "a.smbh");
        assert_eq!(vertex.position.get(), Point3::new(40.0, 30.0, 0.0));
        assert_eq!(vertex.target.keys[0].as_str(), TARGET);
    }
}

#[test]
fn a_vertex_of_another_component_without_one_agreeing_face_is_not_read() {
    for (made, offset, names) in [
        ([0.0, 8.0], 0.0, &NAMES[..]),
        ([0.0, 8.0], 2.0, &NAMES),
        ([5.0, 9.0], 2.0, &NAMES),
        ([0.0, 7.0], 0.0, &NAMES[..1]),
        ([0.0, 7.0], 0.0, &["6", "2", "9"]),
    ] {
        let found = run(made, offset, names);
        assert_eq!(found, None, "{made:?} {offset} {names:?}");
    }
}

#[test]
fn a_new_face_in_the_start_plane_gives_no_side_of_the_offset() {
    for (made, height) in [([0.0, 3.0], None), ([0.0, 14.0], Some(7.0))] {
        for offset in [7.0, -7.0] {
            let vertex = run(made, offset, &NAMES);
            let found = vertex.map(|vertex| vertex.height.get());
            assert_eq!(found, height, "{made:?} {offset}");
        }
    }
}

#[test]
fn a_new_face_that_the_other_side_can_make_gives_no_side_of_the_offset() {
    for (other, made, height) in [
        (distance(2.0), [-2.0, 3.0], None),
        (distance(2.0), [-2.0, 16.0], Some(9.0)),
        (TravelEnd::ThroughAll, [3.0, 16.0], Some(9.0)),
        (TravelEnd::Material, [3.0, 16.0], None),
    ] {
        for first in [true, false] {
            let (end, other) = (to(9.0), other.clone());
            let sides = if first {
                TravelSides::Two(end, other)
            } else {
                TravelSides::Two(other, end)
            };
            let travel = travel(DesignExtrudeOperation::Join, sides);
            let vertex = run_in(own_planes(made), travel, &[], &NAMES);
            let found = vertex.map(|vertex| vertex.height.get());
            assert_eq!(found, height, "{made:?} {first}");
        }
    }
}

/// The start face lies at the height -1 mm and faces down, so the offset -1 mm
/// starts the Extrude at the height 0.
#[test]
fn a_selected_start_face_gives_the_start_plane_of_an_offset() {
    let own = |made: [f64; 2]| {
        let mut before = AsmHistoricalTopology::default();
        add_plane(&mut before, START_FACE, -1.0);
        before.face_senses.push(AsmHistoricalFaceSense {
            face: START_FACE,
            forward: false,
        });
        let mut after = before.clone();
        add_plane(&mut after, 700, made[0]);
        add_plane(&mut after, 701, made[1]);
        history("b", vec![state(2, after), state(1, before)])
    };
    for (made, offset, start_faces, height) in [
        ([0.0, 3.0], 7.0, &[START_FACE][..], None),
        ([0.0, 14.0], 7.0, &[START_FACE], Some(7.0)),
        ([3.0, 14.0], 7.0, &[], None),
        ([3.0, 7.0], 0.0, &[], Some(0.0)),
    ] {
        let from_face = ExtrudeTravel {
            start: TravelStart::Faces {
                group: START.into(),
                offset: -1.0,
            },
            ..travel(DesignExtrudeOperation::Join, TravelSides::One(to(offset)))
        };
        let vertex = run_in(own(made), from_face, start_faces, &NAMES);
        let found = vertex.map(|vertex| vertex.height.get());
        assert_eq!(found, height, "{made:?} {offset} {start_faces:?}");
    }
}
