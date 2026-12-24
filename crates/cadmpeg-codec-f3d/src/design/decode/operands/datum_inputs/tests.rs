// SPDX-License-Identifier: Apache-2.0

use super::{read, DatumInputName, DatumInputPick, DatumInputRecords, DatumLocus};
use crate::bytes::reference_fields::{read_reference_fields, ReadField};
use crate::design::decode::scopes::point_data::POINT_DATA_TYPE_GUID;
use crate::records::decal::DesignRecordHeader;
use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use crate::records::feature::path_features::pipe::RECIPE_GUID;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::work_axes::{
    AxisReferenceRun, DesignWorkAxisCandidate, DesignWorkAxisConstruction, DesignWorkAxisSource,
};
use crate::records::identity::{Located, RecordedValue, ReferenceRun};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::test_support::indexed_header;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use std::io::{Cursor, Write};

const FOLDER: &str = "FusionAssetName[Active]/FusionDesignSegmentType1";
const SELECTION: u32 = 200;
const POINT: u32 = 210;

/// A recipe selection at record 200 whose standard prefix names the token `2`
/// with Design reference 301, the offset of its recipe record, and the offset
/// of its recipe.
fn selection(name: &[u8], program: &[i32]) -> (Vec<u8>, usize, usize) {
    let mut bytes = Vec::new();
    for (class, record) in [
        (*b"369", SELECTION),
        (*b"261", SELECTION),
        (*b"408", SELECTION + 1),
        (*b"414", SELECTION + 2),
    ] {
        indexed_header(&mut bytes, class, record);
    }
    let record_at = bytes.len();
    indexed_header(&mut bytes, *b"423", SELECTION + 3);
    bytes.extend_from_slice(&[0; 10]);
    for word in [1u32, 3, 1, 1, 1] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.push(b'2');
    for word in [0u32, 1, 301, 0, 0] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    let name_at = bytes.len();
    bytes.extend_from_slice(name);
    for word in program {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"370", SELECTION + 5);
    (bytes, record_at, name_at)
}

/// Append a version-3 point-data record at record 210 with the point
/// (4, 3, 1) cm, the rule `reference_type` and record 200 as its one input.
fn point_data(bytes: &mut Vec<u8>, reference_type: u32) {
    indexed_header(bytes, *b"412", POINT);
    bytes.extend_from_slice(&[0; 31]);
    for value in [4.0f64, 3.0, 1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&reference_type.to_le_bytes());
    for value in [-1.0f64; 3] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&SELECTION.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    indexed_header(bytes, *b"258", POINT);
}

fn type_row(stream: &str, byte_offset: u64, guid: &str, record: u32) -> SegmentType {
    SegmentType::try_new(
        format!("{stream}:design-type#{byte_offset}"),
        SegmentTypeData {
            byte_offset,
            type_guid: guid.to_owned().try_into().unwrap(),
            type_guid_offset: 0,
            base_type_guid: BaseTypeGuid::Absent,
            version: 3,
            version_offset: 0,
            module: "Fusion".to_owned(),
            entities: ReferenceRun::located(vec![Located {
                value: u64::from(record),
                offset: 0,
            }]),
        },
    )
    .unwrap()
}

/// What the input record `input` of a `WorkAxis` with the rule
/// `reference_type`, origin (1, 2, 3) cm and direction +y names.
fn axis_input(
    reference_type: u32,
    input: u32,
    (bytes, record_at, name_at): (Vec<u8>, usize, usize),
    kind: ConstructionRecipeKind,
) -> Vec<DatumInputPick> {
    let bulk = format!("{FOLDER}/BulkStream.dat");
    let stream = crate::ids::native_scope(&bulk);
    let meta = crate::ids::native_scope(&format!("{FOLDER}/MetaStream.dat"));
    let real = |value| ReadField::Value(FiniteReal::new(value).unwrap());
    let mut reference = vec![1];
    reference.extend_from_slice(&u64::from(input).to_le_bytes());
    reference.extend_from_slice(&[0, 0]);
    let mut scope = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#1"),
        DesignFeatureKind::WorkAxis,
        1,
    );
    let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
        panic!("axis payload")
    };
    *slot = Some(DesignWorkAxisConstruction {
        candidates: vec![DesignWorkAxisCandidate {
            origin: [real(1.0), real(2.0), real(3.0)],
            displacement: [real(0.0), real(1.0), real(0.0)],
            source: Some(DesignWorkAxisSource::PointDirection {
                bounding_box_index: ReadField::Value(8),
                point_parameters: [real(0.0); 2],
                reference_type: ReadField::Value(reference_type),
                tangent_prefix: ReadField::Value(0),
                tangent: [real(0.0); 3],
                inputs: AxisReferenceRun {
                    declared: ReadField::Value(1),
                    references: vec![read_reference_fields(&reference, 0).fields.into_owned()],
                },
            }),
            complete: true,
            ..DesignWorkAxisCandidate::default()
        }],
        ..DesignWorkAxisConstruction::default()
    });
    let recipe = ConstructionRecipe {
        id: format!("{stream}:construction-recipe#{name_at}"),
        byte_offset: u64::try_from(name_at).unwrap(),
        kind,
        design: None,
        recipe_index: 0,
        record_index: Some(RecordedValue {
            value: 203,
            offset: u64::try_from(record_at + 7).unwrap(),
        }),
    };
    let header = DesignRecordHeader {
        id: format!("{stream}:record#200"),
        byte_offset: 0,
        class_tag: "369".to_owned().try_into().unwrap(),
        record_index: SELECTION,
    };
    let types = [
        type_row(&meta, 0, RECIPE_GUID, SELECTION),
        type_row(&meta, 1, POINT_DATA_TYPE_GUID, POINT),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(&bulk, stored).unwrap();
    zip.write_all(&bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        read(
            &ctx,
            scan,
            std::slice::from_ref(&scope),
            DatumInputRecords {
                headers: std::slice::from_ref(&header),
                recipes: std::slice::from_ref(&recipe),
                sketch_points: &[],
                types: &types,
            },
        )
        .unwrap()
    })
}

#[track_caller]
fn assert_recipe(
    picks: &[DatumInputPick],
    record_index: u32,
    kind: ConstructionRecipeKind,
    locus: DatumLocus,
) {
    let [pick] = picks else {
        panic!("one input, found {picks:?}")
    };
    assert_eq!((pick.scope, pick.record_index), (0, record_index));
    let DatumInputName::Recipe(recipe) = &pick.name else {
        panic!("a recipe, found {:?}", pick.name)
    };
    assert_eq!((recipe.kind, recipe.locus), (kind, locus));
    let names = recipe
        .references
        .iter()
        .map(|reference| (reference.token.as_str(), reference.design_reference))
        .collect::<Vec<_>>();
    assert_eq!(names, [("2", 301)]);
}

fn vertex_point(reference_type: u32) -> Vec<DatumInputPick> {
    let (mut bytes, record_at, name_at) = selection(b"vertex_recipe_data", &[-1, 1, 0, -1, 0, 0]);
    point_data(&mut bytes, reference_type);
    axis_input(
        12,
        POINT,
        (bytes, record_at, name_at),
        ConstructionRecipeKind::Vertex,
    )
}

#[test]
fn an_axis_point_names_the_vertex_recipe_of_its_point_data_record() {
    for reference_type in [1, 10] {
        assert_recipe(
            &vertex_point(reference_type),
            POINT,
            ConstructionRecipeKind::Vertex,
            DatumLocus::Point(Point3::new(40.0, 30.0, 10.0)),
        );
    }
}

#[test]
fn an_axis_point_of_another_rule_names_nothing() {
    let picks = vertex_point(5);
    assert!(
        matches!(
            picks.as_slice(),
            [DatumInputPick {
                name: DatumInputName::Unread,
                ..
            }]
        ),
        "{picks:?}"
    );
}

#[test]
fn a_recipe_input_of_an_axis_is_sought_where_its_rule_puts_it() {
    let origin = Point3::new(10.0, 20.0, 30.0);
    let direction = Vector3::new(0.0, 1.0, 0.0);
    for (reference_type, name, program, kind, locus) in [
        (
            8,
            &b"edge_recipe_data"[..],
            &[-1, -1, 2, 0, -1, 1][..],
            ConstructionRecipeKind::Edge,
            DatumLocus::Line(origin, direction),
        ),
        (
            6,
            &b"face_recipe_data"[..],
            &[0, -1][..],
            ConstructionRecipeKind::Face,
            DatumLocus::Line(origin, direction),
        ),
        (
            19,
            &b"bounded_face_recipe_data"[..],
            &[0, -1][..],
            ConstructionRecipeKind::BoundedFace,
            DatumLocus::Normal(origin, direction),
        ),
    ] {
        assert_recipe(
            &axis_input(reference_type, SELECTION, selection(name, program), kind),
            SELECTION,
            kind,
            locus,
        );
    }
}
