// SPDX-License-Identifier: Apache-2.0
//! Unit tests for open-sheet boundary edge resolution in swept/loft recipes.

use crate::history::edge_operand_history::{unique_open_boundary_recipe_edge, EdgeReading};
use crate::history::selection::EdgeContextIndex;
use crate::history_records::{AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology};
use crate::records::dimensions::DesignRecipeReference;
use crate::records::topology::edge_recipe::{DesignEdgeRecipeStructure, DesignTopologyRecipeSide};
use cadmpeg_ir::ids::{EdgeId, FaceId};

fn edge_id(slot: i64) -> EdgeId {
    EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap()
}

fn face_id(slot: i64) -> FaceId {
    FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap()
}

fn recipe_ref(
    selector: i64,
    token: &str,
    candidate_faces: Vec<i64>,
    candidate_edges: Vec<i64>,
) -> DesignRecipeReference {
    DesignRecipeReference {
        selector,
        selector_offset: 0,
        token: token.to_owned(),
        token_integer: 0,
        discriminator: 0,
        token_offset: 0,
        design_reference: selector,
        design_reference_offset: 0,
        candidate_faces: candidate_faces.into_iter().map(face_id).collect(),
        candidate_edges: candidate_edges.into_iter().map(edge_id).collect(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    }
}

fn side_with_header(header_value: i32, scalars: Vec<i32>) -> DesignEdgeRecipeStructure {
    DesignEdgeRecipeStructure {
        root: 1,
        sides: vec![DesignTopologyRecipeSide {
            header_value,
            scalars,
            payload_prefix: Vec::new(),
            entries: Vec::new(),
        }],
    }
}

fn open_sheet_topology() -> AsmHistoricalTopology {
    // Face 10 owns open-boundary edge 30 and shared interior edge 31.
    // Face 20 shares interior edge 31 and owns open-boundary edge 32.
    AsmHistoricalTopology {
        faces: vec![10, 20].into(),
        edges: vec![30, 31, 32].into(),
        face_loops: vec![
            AsmHistoricalRelation {
                owner_ref: 10,
                member_refs: vec![100],
            },
            AsmHistoricalRelation {
                owner_ref: 20,
                member_refs: vec![200],
            },
        ]
        .into(),
        loop_coedges: vec![
            AsmHistoricalRelation {
                owner_ref: 100,
                member_refs: vec![300, 301],
            },
            AsmHistoricalRelation {
                owner_ref: 200,
                member_refs: vec![302, 303],
            },
        ]
        .into(),
        coedge_topology: vec![
            AsmHistoricalCoedge {
                coedge: 300,
                owner_loop: 100,
                edge: 30,
                next: 301,
                previous: 301,
                radial_next: 300,
            },
            AsmHistoricalCoedge {
                coedge: 301,
                owner_loop: 100,
                edge: 31,
                next: 300,
                previous: 300,
                radial_next: 302,
            },
            AsmHistoricalCoedge {
                coedge: 302,
                owner_loop: 200,
                edge: 31,
                next: 303,
                previous: 303,
                radial_next: 301,
            },
            AsmHistoricalCoedge {
                coedge: 303,
                owner_loop: 200,
                edge: 32,
                next: 302,
                previous: 302,
                radial_next: 303,
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    }
}

#[test]
fn resolves_unique_open_boundary_edge_corroborated_by_remaining_references() {
    let topology = open_sheet_topology();
    let contexts = EdgeContextIndex::new(&topology);
    let structure = side_with_header(1, Vec::new());
    let refs = vec![
        recipe_ref(1, "1", Vec::new(), vec![30, 31]),
        recipe_ref(2, "2", vec![10], Vec::new()),
    ];
    assert_eq!(
        unique_open_boundary_recipe_edge(&refs, Some(&structure), &topology, &contexts),
        Some((30, EdgeReading::Plain))
    );

    // Also accepts ordinal 1 carried in side scalars rather than header_value.
    let scalar_structure = side_with_header(0, vec![1]);
    assert_eq!(
        unique_open_boundary_recipe_edge(&refs, Some(&scalar_structure), &topology, &contexts),
        Some((30, EdgeReading::Plain))
    );
}

#[test]
fn rejects_interior_uncorroborated_ambiguous_or_missing_ordinal_edges() {
    let topology = open_sheet_topology();
    let contexts = EdgeContextIndex::new(&topology);
    let structure = side_with_header(1, Vec::new());

    // Interior edge 31 is incident to two faces (10 and 20).
    let interior_refs = vec![
        recipe_ref(1, "1", Vec::new(), vec![31]),
        recipe_ref(2, "2", vec![10, 20], Vec::new()),
    ];
    assert_eq!(
        unique_open_boundary_recipe_edge(&interior_refs, Some(&structure), &topology, &contexts),
        None
    );

    // Open-boundary edge 30 is not corroborated when rest names only face 20.
    let wrong_face_refs = vec![
        recipe_ref(1, "1", Vec::new(), vec![30]),
        recipe_ref(2, "2", vec![20], Vec::new()),
    ];
    assert_eq!(
        unique_open_boundary_recipe_edge(&wrong_face_refs, Some(&structure), &topology, &contexts),
        None
    );

    // Two corroborated open-boundary edges (30 on face 10 and 32 on face 20) are ambiguous.
    let ambiguous_refs = vec![
        recipe_ref(1, "1", Vec::new(), vec![30, 32]),
        recipe_ref(2, "2", vec![10, 20], Vec::new()),
    ];
    assert_eq!(
        unique_open_boundary_recipe_edge(&ambiguous_refs, Some(&structure), &topology, &contexts),
        None
    );

    // Missing ordinal 1 in first side header and scalars is rejected.
    let other_side = side_with_header(2, vec![3]);
    let valid_refs = vec![
        recipe_ref(1, "1", Vec::new(), vec![30]),
        recipe_ref(2, "2", vec![10], Vec::new()),
    ];
    assert_eq!(
        unique_open_boundary_recipe_edge(&valid_refs, Some(&other_side), &topology, &contexts),
        None
    );
    assert_eq!(
        unique_open_boundary_recipe_edge(&valid_refs, None, &topology, &contexts),
        None
    );

    // Non-empty candidate_faces on first reference is outside this open-boundary lane.
    let with_face_refs = vec![
        recipe_ref(1, "1", vec![10], vec![30]),
        recipe_ref(2, "2", vec![10], Vec::new()),
    ];
    assert_eq!(
        unique_open_boundary_recipe_edge(&with_face_refs, Some(&structure), &topology, &contexts),
        None
    );
}

#[test]
fn the_first_design_reference_selects_among_the_edges_of_one_operand() {
    let topology = open_sheet_topology();
    let contexts = EdgeContextIndex::new(&topology);
    let structure = side_with_header(1, Vec::new());
    let mut refs = [
        recipe_ref(1, "1", Vec::new(), vec![30]),
        recipe_ref(2, "1", Vec::new(), vec![32]),
        recipe_ref(3, "2", vec![10, 20], Vec::new()),
    ];
    let edge = |refs: &[DesignRecipeReference]| {
        unique_open_boundary_recipe_edge(refs, Some(&structure), &topology, &contexts)
    };
    for reference in &mut refs[..2] {
        reference.operand_offset = Some(1);
    }
    assert_eq!(edge(&refs), Some((30, EdgeReading::FirstNamed)));

    // A negative Design reference names no edge.
    refs[0].design_reference = -1;
    assert_eq!(edge(&refs), Some((32, EdgeReading::Plain)));

    // An edge that a later negative reference alone marks is assumed.
    refs[1].design_reference = -2;
    refs[0].candidate_edges.clear();
    assert_eq!(edge(&refs), Some((32, EdgeReading::FirstNamed)));
}

#[test]
fn a_name_without_an_operand_offset_keeps_its_design_references_together() {
    let topology = open_sheet_topology();
    let contexts = EdgeContextIndex::new(&topology);
    let structure = side_with_header(1, Vec::new());
    let refs = [
        recipe_ref(1, "1", Vec::new(), vec![30]),
        recipe_ref(2, "1", Vec::new(), vec![32]),
        recipe_ref(3, "2", vec![10, 20], Vec::new()),
    ];
    assert_eq!(
        unique_open_boundary_recipe_edge(&refs, Some(&structure), &topology, &contexts),
        Some((30, EdgeReading::FirstNamed))
    );
}
