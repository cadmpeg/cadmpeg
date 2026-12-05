// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::design::evaluation::{ChainBack, HeldState, StateBase};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_test_support::polyhedron::{box_faces, edge_touching_cubes, polyhedron};

use super::{Reach, StateGraph};

fn cube() -> Topology {
    let corners = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 1.0],
    ];
    let faces = box_faces([0, 1, 2, 3, 4, 5, 6, 7]);
    let faces = faces.iter().map(<[usize; 4]>::as_slice).collect::<Vec<_>>();
    polyhedron(&corners, &faces).unwrap().geometry
}

/// A history of decoded states: records that change content, leave, come
/// back, lose their last referrer while staying decoded, a second body, a
/// record nothing reaches, and a state whose records repeat an id.
fn history() -> Vec<Topology> {
    let first = cube();
    let mut moved = first.clone();
    moved.points[0].set_position(FinitePoint3::new(Point3::new(-1.0, -2.0, -3.0)).unwrap());
    let mut faceless = moved.clone();
    let face = faceless.faces.pop().unwrap();
    faceless
        .loops
        .retain(|record| !face.loops.contains(&record.id));
    let mut two_bodies = first.clone();
    let other = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    two_bodies.bodies.extend(other.bodies);
    two_bodies.regions.extend(other.regions);
    two_bodies.shells.extend(other.shells);
    two_bodies.faces.extend(other.faces);
    two_bodies.loops.extend(other.loops);
    two_bodies.coedges.extend(other.coedges);
    two_bodies.edges.extend(other.edges);
    two_bodies.vertices.extend(other.vertices);
    two_bodies.points.extend(other.points);
    two_bodies.surfaces.extend(other.surfaces);
    two_bodies.curves.extend(other.curves);
    let mut stray = two_bodies.clone();
    let mut edge = stray.edges[0].clone();
    edge.id = EdgeId::try_from("test:state:edge#stray".to_owned()).unwrap();
    let mut curve = stray.curves[0].clone();
    curve.id = CurveId::try_from("test:state:curve#stray".to_owned()).unwrap();
    stray.edges.insert(0, edge);
    stray.curves.push(curve);
    let mut repeated = stray.clone();
    repeated.points.push(repeated.points[3].clone());
    vec![
        first.clone(),
        moved,
        faceless,
        first,
        two_bodies.clone(),
        stray.clone(),
        repeated,
        stray,
        edge_touching_cubes().unwrap().geometry,
        two_bodies,
    ]
}

fn bodies(topology: &Topology) -> Vec<BodyId> {
    topology.bodies.iter().map(|body| body.id.clone()).collect()
}

fn evaluation(key: usize) -> EvaluationId {
    EvaluationId::try_from(format!("test:state:evaluation#{key}")).unwrap()
}

#[test]
fn a_state_read_through_the_last_states_graph_matches_a_fresh_read() {
    let fresh = service_decode_context();
    let carried = service_decode_context();
    let mut graph = StateGraph::default();
    let mut full = ChainBack::new(StateBase::Empty, HeldState::default());
    let mut told = ChainBack::new(StateBase::Empty, HeldState::default());
    let mut compared = 0;
    for (key, geometry) in history().into_iter().enumerate() {
        let bodies = bodies(&geometry);
        let records = Reach::new(&fresh, &geometry)
            .unwrap()
            .state(&fresh, &bodies)
            .unwrap();
        let state = graph.state(&carried, geometry, &bodies).unwrap();
        assert_eq!(state.records, records, "state {key}");
        let expected = full.push(
            evaluation(key),
            HeldState {
                records,
                names: BTreeMap::new(),
            },
        );
        let held = HeldState {
            records: state.records,
            names: BTreeMap::new(),
        };
        let content = match &state.changed {
            Some(changed) => {
                compared += 1;
                told.push_changed(evaluation(key), held, |id| changed.contains(id))
            }
            None => told.push(evaluation(key), held),
        };
        assert_eq!(content, expected, "state {key}");
        assert_eq!(carried.usage(), fresh.usage(), "state {key}");
    }
    // The first state, the one whose records repeat an id and the one after
    // it compare every record.
    assert_eq!(compared, 7);
}
