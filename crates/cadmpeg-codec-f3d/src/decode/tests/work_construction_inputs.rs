// SPDX-License-Identifier: Apache-2.0
//! Binding of `WorkPoint` and `WorkPlane` construction inputs.

use super::super::design_intent::{bind_work_construction_inputs, WorkConstructionInputs};
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::work_geometry::{
    DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
    DesignWorkPointRule, DesignWorkPointRuleForm,
};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::sketch_links::PersistentSubentityTag;
use crate::test_support::history::{three_face_history, two_scope_timeline};
use crate::test_support::indexed_header;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::ids::FaceId;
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

fn tag(token: &str, face: i64) -> PersistentSubentityTag {
    PersistentSubentityTag {
        id: format!("f3d:design:persistent-subentity-tag#{face}:0"),
        target: AttributeTarget::Face(FaceId::mint(crate::ids::brep_entity_id(face)).unwrap()),
        selector: 1,
        token: cadmpeg_core::text::NonBlankString::new(token.to_owned()).unwrap(),
        token_integer: 0,
        discriminator: 0,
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
    let timeline = two_scope_timeline(&stream, [1, 2]);
    let history = three_face_history("f3d:history", ["6", "2", "5"], 301);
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
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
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
                scope_histories: &std::collections::HashMap::new(),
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
