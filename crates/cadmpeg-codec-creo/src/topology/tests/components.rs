// SPDX-License-Identifier: Apache-2.0
use super::row;

#[test]
fn faceless_rows_form_no_face_components() {
    let mut rows = [row(1, 2), row(2, 1)];
    for row in &mut rows {
        row.faces = [None, None];
    }
    let components = super::super::face_components(&rows).expect("face components");
    assert!(components.is_empty());
}

#[test]
fn face_component_graph_joins_two_rows_into_one_component() {
    let rows = [row(1, 2), row(2, 1)];
    let components = super::super::face_components(&rows).expect("face components");
    assert_eq!(components.len(), 1);
}

#[test]
fn vertex_orbits_join_both_sides_of_a_self_successor() {
    let ids = [
        super::super::HalfEdgeId {
            curve_id: 1,
            side: super::super::Side::Zero,
        },
        super::super::HalfEdgeId {
            curve_id: 1,
            side: super::super::Side::One,
        },
    ];
    let edges = ids.map(|id| super::super::HalfEdge {
        id,
        face_id: None,
        next: Some(id),
    });
    let orbits = super::super::vertex_orbits(&edges).expect("vertex orbits");
    assert_eq!(orbits.vertices.len(), 1);
    assert_eq!(orbits.vertices[0].half_edges(), ids);
}

#[test]
fn face_graph_mints_separate_components_for_disconnected_faces() {
    let mut rows = [row(1, 1), row(2, 2)];
    rows[0].faces = [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(2)];
    rows[1].faces = [std::num::NonZeroU32::new(3), std::num::NonZeroU32::new(4)];
    let components = super::super::face_components(&rows).expect("graph admission");
    assert_eq!(components.len(), 2);
    assert_eq!(components[0].face_ids(), [1, 2]);
    assert_eq!(components[0].curve_ids(), [1]);
    assert_eq!(components[1].face_ids(), [3, 4]);
    assert_eq!(components[1].curve_ids(), [2]);
}

#[test]
fn vertex_graph_mints_separate_orbits_for_unrelated_starts() {
    let ids = [
        super::super::HalfEdgeId {
            curve_id: 1,
            side: super::super::Side::Zero,
        },
        super::super::HalfEdgeId {
            curve_id: 2,
            side: super::super::Side::Zero,
        },
    ];
    let edges = ids.map(|id| super::super::HalfEdge {
        id,
        face_id: None,
        next: None,
    });
    let orbits = super::super::vertex_orbits(&edges).expect("orbit admission");
    assert_eq!(orbits.vertices.len(), 2);
    assert_eq!(orbits.vertices[0].half_edges(), [ids[0]]);
    assert_eq!(orbits.vertices[1].half_edges(), [ids[1]]);
}

#[test]
fn vertex_orbits_use_dense_components_without_adjacency_trees() {
    use super::super::{HalfEdge, HalfEdgeId, Side};

    let mut edges = Vec::new();
    for curve_id in 1..=16 {
        for side in [Side::Zero, Side::One] {
            let id = HalfEdgeId { curve_id, side };
            edges.push(HalfEdge {
                id,
                face_id: None,
                next: Some(id),
            });
        }
    }
    let orbits = super::super::vertex_orbits(&edges).expect("component work is admitted");
    assert_eq!(orbits.vertices.len(), 16);
    assert_eq!(orbits.incidence.len(), 32);
    assert!(orbits.unstatable_orbits.is_empty());
    for (vertex, pair) in orbits.vertices.iter().zip(edges.chunks_exact(2)) {
        assert_eq!(vertex.half_edges(), [pair[0].id, pair[1].id]);
        assert_eq!(vertex.id.get(), pair[0].id.curve_id);
    }
    for binding in &orbits.incidence {
        assert_eq!(binding.start_vertex_id.get(), binding.half_edge.curve_id);
        assert_eq!(binding.end_vertex_id, Some(binding.start_vertex_id));
    }
}

#[test]
fn open_topology_membership_keeps_ten_thousand_rows_open() {
    let rows: Vec<_> = (1..=10_000)
        .map(|id| {
            let mut row = row(id, 0);
            row.faces = [
                std::num::NonZeroU32::new(id),
                std::num::NonZeroU32::new(id + 10_000),
            ];
            row
        })
        .collect();
    let (edges, loops) = super::super::build(&rows).expect("indexed membership is admitted");
    assert_eq!(edges.len(), 20_000);
    assert!(edges.iter().all(|edge| edge.next.is_none()));
    assert!(loops.is_empty());
}

#[test]
fn scoped_nonvisible_successors_join_only_closing_same_face_cycles() {
    let mut visible = row(1, 2);
    visible.faces = [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(20)];
    visible.next_edges = [2, 0];
    let mut closing = row(2, 1);
    closing.faces = [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(30)];
    closing.next_edges = [1, 0];
    let mut unrelated = row(3, 4);
    unrelated.faces = [std::num::NonZeroU32::new(40), std::num::NonZeroU32::new(50)];
    unrelated.next_edges = [4, 0];
    let selected = super::super::scoped_nonvisible_successors(
        &[visible.clone()],
        &[closing.clone(), unrelated],
        &[],
        &[],
    );
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].id, 2);
    let mut components = super::super::face_components(&[visible]).expect("face components");
    super::super::extend_component_curves(&mut components, &[closing]);
    assert!(components[0].curve_ids().contains(&2));
}

fn parameter_record(curve_id: u32, endpoints: [[f64; 2]; 2]) -> crate::curve::CurveParameterRecord {
    let values = [
        endpoints[0][0],
        endpoints[0][1],
        0.0,
        0.0,
        endpoints[1][0],
        endpoints[1][1],
        0.0,
        0.0,
    ];
    crate::curve::CurveParameterRecord {
        curve_id,
        type_byte: 0,
        body: Vec::new(),
        scalar_tokens: values
            .map(|value| crate::curve::CurveParameterScalar {
                value,
                raw: Vec::new(),
                offset: 0,
            })
            .into_iter()
            .collect(),
        references: Vec::new(),
        opaque_spans: Vec::new(),
        reference_geometry: [0, 0],
        offset: 0,
        body_offset: 0,
        suffix_offset: 0,
        count_framed: false,
    }
}

#[test]
fn scoped_nonvisible_successors_complete_open_chain_from_parameter_endpoints() {
    let face = std::num::NonZeroU32::new(10);
    let mut start = row(1, 0);
    start.faces = [face, std::num::NonZeroU32::new(20)];
    start.next_edges = [2, 0];
    let mut next = row(2, 0);
    next.faces = [face, std::num::NonZeroU32::new(30)];
    next.next_edges = [3, 0];
    let mut corner = row(3, 0);
    corner.faces = [face, std::num::NonZeroU32::new(40)];
    corner.next_edges = [0, 0];
    let mut closing = row(4, 0);
    closing.faces = [face, std::num::NonZeroU32::new(50)];
    closing.next_edges = [0, 0];
    let parameters = [
        parameter_record(1, [[0.0, 0.0], [1.0, 0.0]]),
        parameter_record(2, [[1.0, 0.0], [1.0, 1.0]]),
        parameter_record(3, [[1.0, 1.0], [0.0, 1.0]]),
        parameter_record(4, [[0.0, 1.0], [0.0, 0.0]]),
    ];
    let selected = super::super::scoped_nonvisible_successors(
        &[start.clone()],
        &[next, corner, closing],
        &parameters,
        &[],
    );
    assert_eq!(
        selected.iter().map(|row| row.id).collect::<Vec<_>>(),
        [2, 3, 4]
    );
    let row_override = |id: u32| {
        selected
            .iter()
            .find(|row| row.id == id)
            .expect("selected row")
            .next_edges
    };
    assert_eq!(row_override(2), [3, 0]);
    assert_eq!(row_override(3), [4, 0]);
    assert_eq!(row_override(4), [1, 0]);
    let mut rows = vec![start];
    rows.extend(selected);
    let (_, loops) = super::super::build(&rows).expect("closed derived loop");
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0].half_edges().len(), 4);
    assert_eq!(loops[0].face_id().map(std::num::NonZero::get), Some(10));
}
