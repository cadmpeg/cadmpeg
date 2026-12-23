// SPDX-License-Identifier: Apache-2.0
//! Binding of `WorkPoint` and `WorkPlane` construction inputs.

use super::super::design_intent::{bind_work_construction_inputs, WorkConstructionInputs};
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
    AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalTopology,
};
use crate::records::decal::DesignRecordHeader;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::work_geometry::{
    DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
    DesignWorkPointRule, DesignWorkPointRuleForm,
};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::sketch_links::PersistentSubentityTag;
use crate::test_support::indexed_header;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::Point3;
use std::io::{Cursor, Write};

const BULK: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";

/// A vertex-recipe input envelope at record 200 whose standard recipe prefix
/// names the three persistent tokens `tokens`, each with Design reference 301.
fn vertex_input(tokens: [u8; 3]) -> (Vec<u8>, usize, usize) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"369", 200);
    indexed_header(&mut bytes, *b"261", 200);
    indexed_header(&mut bytes, *b"408", 201);
    indexed_header(&mut bytes, *b"414", 202);
    let recipe_record_at = bytes.len();
    indexed_header(&mut bytes, *b"423", 203);
    bytes.extend_from_slice(&[0; 10]);
    for word in [1u32, 3, 3] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    for token in tokens {
        for word in [1u32, 1] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.push(token);
        for word in [0u32, 1, 301, 0] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&18u32.to_le_bytes());
    let recipe_name_at = bytes.len();
    bytes.extend_from_slice(b"vertex_recipe_data");
    for word in [-1i32, 3, 0, -1, 1, -1, 2, -1, 0, 0] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"370", 205);
    (bytes, recipe_record_at, recipe_name_at)
}

/// Three faces that meet at vertex 40 only, at model point (40, 30, 0) mm.
fn three_faces_at_one_vertex() -> AsmHistoricalTopology {
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let coedge = |coedge, owner_loop, edge| AsmHistoricalCoedge {
        coedge,
        owner_loop,
        edge,
        next: coedge,
        previous: coedge,
        radial_next: coedge,
    };
    let edge = |edge, start_vertex, end_vertex| AsmHistoricalEdge {
        edge,
        start_vertex,
        end_vertex,
    };
    AsmHistoricalTopology {
        faces: vec![10, 11, 12],
        loops: vec![110, 111, 112],
        coedges: (1000..1009).collect(),
        edges: (2000..2009).collect(),
        vertices: vec![40, 41, 42, 43, 44, 45, 46],
        points: vec![50],
        face_loops: vec![
            relation(10, vec![110]),
            relation(11, vec![111]),
            relation(12, vec![112]),
        ]
        .into(),
        loop_coedges: vec![
            relation(110, vec![1000, 1001, 1002]),
            relation(111, vec![1003, 1004, 1005]),
            relation(112, vec![1006, 1007, 1008]),
        ]
        .into(),
        coedge_topology: vec![
            coedge(1000, 110, 2000),
            coedge(1001, 110, 2001),
            coedge(1002, 110, 2002),
            coedge(1003, 111, 2003),
            coedge(1004, 111, 2004),
            coedge(1005, 111, 2005),
            coedge(1006, 112, 2006),
            coedge(1007, 112, 2007),
            coedge(1008, 112, 2008),
        ]
        .into(),
        edge_vertices: vec![
            edge(2000, 40, 41),
            edge(2001, 41, 42),
            edge(2002, 42, 40),
            edge(2003, 40, 43),
            edge(2004, 43, 44),
            edge(2005, 44, 40),
            edge(2006, 40, 45),
            edge(2007, 45, 46),
            edge(2008, 46, 40),
        ]
        .into(),
        vertex_points: vec![AsmHistoricalCarrierBinding {
            entity: 40,
            carrier: 50,
        }]
        .into(),
        point_positions: vec![AsmHistoricalPoint {
            point: 50,
            position: Point3::new(40.0, 30.0, 0.0),
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    }
}

fn tag(token: &str, face: i64) -> PersistentSubentityTag {
    PersistentSubentityTag {
        id: format!("f3d:design:persistent-subentity-tag#{face}:0"),
        target: AttributeTarget::Face(FaceId::mint(crate::ids::brep_entity_id(face)).unwrap()),
        selector: 1,
        token: cadmpeg_core::text::NonBlankString::new(token.to_owned()).unwrap(),
        token_integer: 0,
        design_references: vec![301],
        ordinal: 0,
    }
}

/// A `WorkPoint` vertex input takes its carrier, the candidate faces of its
/// persistent names, and then the historical vertex those faces share, in
/// the state that precedes the `WorkPoint` in authored order.
#[test]
fn a_work_point_vertex_input_resolves_the_vertex_its_persistent_names_select() {
    let stream = crate::ids::native_scope(BULK);
    let (bytes, recipe_record_at, recipe_name_at) = vertex_input(*b"625");

    let mut extrude = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#1"),
        DesignFeatureKind::Extrude,
        1,
    );
    extrude
        .try_edit(|draft| draft.history_state_id = Some(4))
        .unwrap();
    let mut work_point = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#2"),
        DesignFeatureKind::WorkPoint,
        2,
    );
    if let DesignScopePayloadMut::WorkPoint(slot) = work_point.payload_mut() {
        *slot = Some(DesignWorkPointConstruction {
            point_record_index: 199,
            point_record_byte_offset: 0,
            position: crate::test_support::reals([4.0, 3.0, 0.0]),
            position_offset: 0,
            rule: DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Vertex {
                input: DesignWorkPointInput::try_new(200, 0, None).unwrap(),
            })
            .unwrap(),
            reference_type_offset: 0,
        });
    }
    let timeline = DesignFeatureTimeline::try_new(
        crate::ids::native_design_feature_timeline_id_in_stream(&stream, 0),
        crate::records::entity_header::DesignTimelineFrame::test_items(
            0,
            vec![
                crate::records::identity::Located {
                    value: 1,
                    offset: 0,
                },
                crate::records::identity::Located {
                    value: 2,
                    offset: 0,
                },
            ],
        ),
        crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
        std::num::NonZeroU64::new(1).unwrap(),
        0,
        std::num::NonZeroU64::new(1).unwrap(),
    )
    .unwrap();
    let history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![(
            AsmDeltaState {
                id: "f3d:history:state#4".into(),
                parent: "f3d:history".into(),
                byte_offset: 0,
                state_id: 4,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: 0,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(three_faces_at_one_vertex()),
            Vec::new(),
        )],
    );
    let recipe = ConstructionRecipe {
        id: format!("{stream}:construction-recipe#{recipe_name_at}"),
        byte_offset: u64::try_from(recipe_name_at).unwrap(),
        kind: ConstructionRecipeKind::Vertex,
        design: None,
        recipe_index: 0,
        record_index: Some(crate::records::identity::RecordedValue {
            value: 203,
            offset: u64::try_from(recipe_record_at + 7).unwrap(),
        }),
    };
    let tags = [tag("6", 10), tag("2", 11), tag("5", 12)];
    let header = DesignRecordHeader {
        id: format!("{stream}:record#200"),
        byte_offset: 0,
        class_tag: "369".to_owned().try_into().unwrap(),
        record_index: 200,
    };
    let mut scopes = vec![extrude, work_point];

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(BULK, stored).unwrap();
    zip.write_all(&bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        bind_work_construction_inputs(
            scan,
            &mut scopes,
            WorkConstructionInputs {
                headers: std::slice::from_ref(&header),
                recipes: std::slice::from_ref(&recipe),
                edge_operands: &[],
                sketch_points: &[],
                types: &[],
                tags: &tags,
                timelines: std::slice::from_ref(&timeline),
                histories: std::slice::from_ref(&history),
            },
        )
        .unwrap();
    });

    let scope = &scopes[1];
    let input = &scope.work_point_construction().unwrap().rule.inputs()[0];
    let Some(DesignWorkPointInputCarrier::VertexRecipe { recipe }) = input.carrier() else {
        panic!("the input binds its vertex recipe");
    };
    let mut rebound = crate::design::decode::dimension_frames::decode_recipe_references(
        &recipe.recipe_prefix_bytes,
        recipe.recipe_prefix_offset(),
    );
    for reference in &mut rebound {
        crate::design::decode::dimension_frames::bind_recipe_reference_candidates(
            reference,
            &tags,
            Some(&scope.id),
        );
    }
    assert_eq!(recipe.recipe_references, rebound);
    assert_eq!(
        recipe
            .recipe_references
            .iter()
            .map(|reference| reference.candidate_faces.len())
            .collect::<Vec<_>>(),
        [1, 1, 1]
    );
    let resolution = recipe.resolution.expect("the faces select one vertex");
    assert_eq!(resolution.state_id, 4);
    assert_eq!(resolution.vertex_slot(), 40);
}
