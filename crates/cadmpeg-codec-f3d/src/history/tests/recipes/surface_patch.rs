// SPDX-License-Identifier: Apache-2.0

#[test]
fn surface_patch_recipe_uses_the_unique_common_boundary_edge() {
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use cadmpeg_f3d_native::records::{
        dimensions::DesignRecipeReference,
        topology::edge_recipe::{
            DesignSurfacePatchRecipeClause, DesignSurfacePatchRecipeStructure,
        },
    };
    use cadmpeg_ir::ids::{EdgeId, FaceId};

    let clause = |faces: [u32; 2], edges| DesignSurfacePatchRecipeClause {
        fields: Vec::new(),
        face_reference_ordinals: faces.to_vec(),
        edge_reference_ordinals: edges,

        entries: Vec::new(),
    };
    let structure = DesignSurfacePatchRecipeStructure {
        clauses: [clause([1, 2], [0, 3]), clause([4, 1], [0, 5])],
    };
    let reference = |candidate_faces, candidate_edges| DesignRecipeReference {
        selector: 0,
        selector_offset: 0,
        token: String::new(),
        token_integer: 0,
        discriminator: 0,
        token_offset: 0,
        design_reference: 0,
        design_reference_offset: 0,
        candidate_faces,
        candidate_edges,
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    };
    let references = vec![
        reference(
            Vec::new(),
            vec![
                EdgeId::mint("test:model:edge#22").expect("identity grammar"),
                EdgeId::mint("test:model:edge#23").expect("identity grammar"),
            ],
        ),
        reference(
            vec![FaceId::mint("test:model:face#10").expect("identity grammar")],
            Vec::new(),
        ),
        reference(Vec::new(), Vec::new()),
        reference(Vec::new(), Vec::new()),
        reference(Vec::new(), Vec::new()),
        reference(Vec::new(), Vec::new()),
    ];
    let topology = AsmHistoricalTopology {
        faces: vec![10].into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 10,
            member_refs: vec![11],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 11,
            member_refs: vec![12],
        }]
        .into(),
        coedge_topology: vec![AsmHistoricalCoedge {
            coedge: 12,
            owner_loop: 11,
            edge: 22,
            next: 12,
            previous: 12,
            radial_next: 12,
        }]
        .into(),
        ..Default::default()
    };
    assert_eq!(
        crate::history::edge_operand_history::surface_patch_edge_operand_slot(
            Some(&structure),
            &references,
            &topology,
            &mut crate::history::topology_cache::TopologyQueryCache::default()
        ),
        Some(22)
    );

    let mut ambiguous = topology.clone();
    ambiguous.loop_coedges[0].member_refs.push(13);
    ambiguous.coedge_topology.push(AsmHistoricalCoedge {
        coedge: 13,
        owner_loop: 11,
        edge: 23,
        next: 12,
        previous: 12,
        radial_next: 13,
    });
    assert_eq!(
        crate::history::edge_operand_history::surface_patch_edge_operand_slot(
            Some(&structure),
            &references,
            &ambiguous,
            &mut crate::history::topology_cache::TopologyQueryCache::default()
        ),
        None
    );
}

#[test]
fn surface_patch_edge_refuses_face_with_incomplete_loop() {
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
    use cadmpeg_f3d_native::records::topology::edge_recipe::{
        DesignSurfacePatchRecipeClause, DesignSurfacePatchRecipeStructure,
    };
    use cadmpeg_ir::ids::{EdgeId, FaceId};

    let clause = |faces: [u32; 2], edges: Vec<u32>| DesignSurfacePatchRecipeClause {
        fields: Vec::new(),
        face_reference_ordinals: faces.to_vec(),
        edge_reference_ordinals: edges,
        entries: Vec::new(),
    };
    let structure = DesignSurfacePatchRecipeStructure {
        clauses: [clause([1, 2], vec![0, 3]), clause([4, 1], vec![0, 5])],
    };
    let reference = |candidate_faces, candidate_edges| DesignRecipeReference {
        selector: 0,
        selector_offset: 0,
        token: String::new(),
        token_integer: 0,
        discriminator: 0,
        token_offset: 0,
        design_reference: 0,
        design_reference_offset: 0,
        candidate_faces,
        candidate_edges,
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    };
    let references = vec![
        reference(
            Vec::new(),
            vec![
                EdgeId::mint("test:model:edge#22").expect("identity grammar"),
                EdgeId::mint("test:model:edge#23").expect("identity grammar"),
            ],
        ),
        reference(
            vec![FaceId::mint("test:model:face#10").expect("identity grammar")],
            Vec::new(),
        ),
        reference(Vec::new(), Vec::new()),
        reference(Vec::new(), Vec::new()),
        reference(Vec::new(), Vec::new()),
        reference(Vec::new(), Vec::new()),
    ];
    let topology = AsmHistoricalTopology {
        faces: vec![10].into(),
        loops: vec![11, 14].into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 10,
            member_refs: vec![11, 14].into(),
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 11,
            member_refs: vec![12].into(),
        }]
        .into(),
        coedge_topology: vec![AsmHistoricalCoedge {
            coedge: 12,
            owner_loop: 11,
            edge: 22,
            next: 12,
            previous: 12,
            radial_next: 12,
        }]
        .into(),
        ..Default::default()
    };
    assert_eq!(
        crate::history::edge_operand_history::surface_patch_edge_operand_slot(
            Some(&structure),
            &references,
            &topology,
            &mut crate::history::topology_cache::TopologyQueryCache::default()
        ),
        None
    );
}
