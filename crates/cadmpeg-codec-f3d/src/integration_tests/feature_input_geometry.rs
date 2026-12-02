// SPDX-License-Identifier: Apache-2.0
//! The full decode of CC0 Fusion saves keeps the geometry of every input-state
//! edge that a feature selects.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{
    feature, history_graph, operation, rows, source_histories, wire,
};
use crate::F3dCodec;

/// The count of the edges that the Fillet `name` of a corpus file selects,
/// after asserting that each pick has the geometry of its edge.
fn selected_edges(bytes: &[u8], name: &str) -> usize {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = wire(result.ir());
    let seeds = rows(&operation(feature(&ir, name), "fillet")["sets"])
        .iter()
        .flat_map(|set| rows(&set["edges"]["picks"]["value"]["terms"]))
        .flat_map(|term| rows(&term["seeds"]))
        .collect::<Vec<_>>();
    for seed in &seeds {
        let witness = &seed["witness"];
        for field in ["point", "direction"] {
            assert!(witness[field].is_object(), "{name}: {seed}");
        }
        let [Value::Object(_), Value::Object(_)] = rows(&witness["endpoints"]) else {
            panic!("{name}: both endpoints of {seed}");
        };
    }
    seeds.len()
}

#[test]
fn selected_input_edges_keep_their_geometry_through_the_full_decode() {
    for (bytes, name, count) in [
        (
            include_bytes!("../../../../corpus/f3d/combine_join_then_fillet.f3d").as_slice(),
            "Fillet1",
            1,
        ),
        (
            include_bytes!("../../../../corpus/f3d/timeline_combine_suppressed.f3d").as_slice(),
            "Fillet1",
            4,
        ),
        (
            include_bytes!("../../../../corpus/f3d/timeline_combine_suppressed.f3d").as_slice(),
            "Fillet2",
            4,
        ),
    ] {
        assert_eq!(selected_edges(bytes, name), count, "{name}");
    }
}

/// Check selected historical edges and selected-face boundaries against the
/// sampled geometry read from the source history.
fn selected_edges_with_geometry(bytes: &[u8]) -> usize {
    use crate::records::topology::construction::DesignGroupEntity;

    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let graph = history_graph(&native);
    let histories = source_histories(bytes);
    let mut checked = 0;
    for group in &native.design_construction_operand_groups {
        let Some(selection) = &group.selected else {
            continue;
        };
        let scope = native
            .design_parameter_scopes
            .iter()
            .find(|scope| {
                scope.record_index == group.scope_record_index
                    && crate::ids::native_stream(&scope.id) == crate::ids::native_stream(&group.id)
            })
            .expect("selection scope");
        assert!(result.ir().design.features.iter().any(|feature| feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(scope.id.as_str())));
        let history_id = graph.history_id(scope);
        let candidates = histories
            .iter()
            .filter(|history| {
                history_id.is_none_or(|id| history.id == id)
                    && history
                        .states()
                        .iter()
                        .any(|state| state.state_id == selection.state_id)
            })
            .collect::<Vec<_>>();
        let [history] = candidates.as_slice() else {
            panic!("one history for the selected input state");
        };
        let state = history
            .states()
            .iter()
            .find(|state| state.state_id == selection.state_id)
            .expect("input state");
        let topology = history.topology(state).expect("input geometry");
        let sampled = |edge: i64| {
            topology.edges.contains(&edge)
                && topology.edge_samples.iter().any(|sample| {
                    sample.edge == edge
                        && cadmpeg_ir::features::geometry::FinitePoint3::new(sample.interior)
                            .is_some()
                })
        };
        match selection.entity {
            DesignGroupEntity::Edge => {
                for &edge in &selection.slots {
                    assert!(sampled(edge), "selected edge {edge} has no geometry");
                    checked += 1;
                }
            }
            DesignGroupEntity::Face => {
                for &face in &selection.slots {
                    let has_boundary = topology
                        .face_loops
                        .iter()
                        .filter(|relation| relation.owner_ref == face)
                        .flat_map(|relation| &relation.member_refs)
                        .any(|loop_id| {
                            topology
                                .coedge_topology
                                .iter()
                                .any(|coedge| coedge.owner_loop == *loop_id && sampled(coedge.edge))
                        });
                    assert!(
                        has_boundary,
                        "selected face {face} has no boundary edge geometry"
                    );
                    checked += 1;
                }
            }
        }
    }
    checked
}

#[test]
fn input_topology_keeps_selected_edge_and_face_boundary_geometry() {
    let checked = [
        include_bytes!("../../../../corpus/f3d/combine_join_then_fillet.f3d").as_slice(),
        include_bytes!("../../../../corpus/f3d/timeline_rolled_after_edit.f3d").as_slice(),
        include_bytes!("../../../../corpus/f3d/timeline_combine_suppressed.f3d").as_slice(),
    ]
    .into_iter()
    .map(selected_edges_with_geometry)
    .sum::<usize>();
    assert!(checked > 0, "the saves select input-state edges");
}
