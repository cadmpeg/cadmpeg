// SPDX-License-Identifier: Apache-2.0
use super::super::tests::{
    history, history_id, naming_space, own_planes, place, source_scope, EXTRUDE_RECORD, GROUP, OWN,
    SOURCE_RECORD, STREAM, TARGET,
};
use super::super::{Inputs, Withdrawn};
use super::bind;
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::extrude_target::tests::fixture;
use crate::test_support::extrusion::{extrusion, travel};
use crate::test_support::history::{
    authored_timeline, delta_state, face_name_tag, operand_group_wire, three_faces_at_one_vertex,
    unlocated_recipe_reference,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeLimitVertex;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::math::Point3;
use std::collections::HashMap;

const NAMES: [&str; 3] = ["6", "2", "5"];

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
    let sketch = fixture().1;
    let scopes = [
        source_scope(EXTRUDE_RECORD, 2),
        source_scope(SOURCE_RECORD, 3),
    ];
    let scope_histories = HashMap::from([
        (scopes[0].id.clone(), history_id("b")),
        (scopes[1].id.clone(), history_id("a")),
    ]);
    let mut group: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(GROUP, EXTRUDE_RECORD, &[110])).unwrap();
    group.record_index = 100;
    let end = TravelEnd::Faces {
        group: GROUP.into(),
        offset: Some(offset),
    };
    let extrusion = extrusion(
        &scopes[0],
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone())),
        travel(DesignExtrudeOperation::NewBody, TravelSides::One(end)),
    );
    let references = names
        .iter()
        .map(|name| unlocated_recipe_reference(1, name, 301, &[]))
        .collect();
    let order = [SOURCE_RECORD, EXTRUDE_RECORD].map(u64::from);
    let found = bind(
        std::slice::from_ref(&extrusion),
        &HashMap::from([(GROUP.to_owned(), references)]),
        &Inputs {
            sketches: &[sketch],
            groups: &[group],
            places: &HashMap::from([(
                GROUP.to_owned(),
                LimitPlaces {
                    own: place(OWN, 1.0),
                    target: place(TARGET, 1.7),
                },
            )]),
            withdrawn: &Withdrawn::new(),
            naming_spaces: &[naming_space(20, TARGET, "a"), naming_space(30, OWN, "b")],
            scopes: &scopes,
            timelines: &[authored_timeline(STREAM, &order)],
            histories: &[corner(), own_planes(made)],
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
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
