// SPDX-License-Identifier: Apache-2.0

use super::limit_vertices;
use super::{read, DatumInputName, DatumInputPick, DatumInputRecords, DatumLocus};
use crate::container::ContainerScan;
use crate::design::decode::operands::limit_places::{LimitPlace, LimitPlaces};
use crate::test_support::indexed_header;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_f3d_native::bytes::reference_fields::{read_reference_fields, ReadField};
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::entity_header::{SegmentType, SegmentTypeData};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::path_features::pipe::RECIPE_GUID;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::feature::work_axes::{
    AxisReferenceRun, DesignWorkAxisCandidate, DesignWorkAxisConstruction, DesignWorkAxisSource,
};
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DATA_TYPE_GUID;
use cadmpeg_f3d_native::records::identity::{Located, RecordedValue, ReferenceRun};
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use cadmpeg_f3d_native::records::sketch_geometry::SketchPoint;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::HashMap;
use std::io::{Cursor, Write};

const FOLDER: &str = "FusionAssetName[Active]/FusionDesignSegmentType1";
const SELECTION: u32 = 200;
const POINT: u32 = 210;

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

fn type_row(stream: &str, byte_offset: u64, guid: &str, record: u32) -> SegmentType {
    SegmentType::try_new(
        format!("{stream}:design-type#{byte_offset}"),
        SegmentTypeData {
            byte_offset,
            entities: ReferenceRun::located(vec![Located {
                value: u64::from(record),
                offset: 0,
            }]),
            ..crate::design::test_support::design_type(guid, None, 3, "Fusion", Vec::new())
        },
    )
    .unwrap()
}

fn axis_input(
    reference_type: u32,
    input: u32,
    (bytes, record_at, name_at): (Vec<u8>, usize, usize),
    kind: ConstructionRecipeKind,
) -> Vec<DatumInputPick> {
    let bulk = format!("{FOLDER}/BulkStream.dat");
    let stream = cadmpeg_f3d_native::ids::native_scope(&bulk);
    let real = |value| ReadField::Value(FiniteReal::new(value).unwrap());
    let mut reference = vec![1];
    reference.extend_from_slice(&u64::from(input).to_le_bytes());
    reference.extend_from_slice(&[0, 0]);
    let mut scope = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#1"),
        DesignFeatureKind::WorkAxis,
        1,
    )
    .unwrap();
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
    read_scope(
        &scope,
        &[],
        &[],
        (bytes.as_slice(), record_at, name_at),
        kind,
    )
}

fn read_scope(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
    sketch_points: &[SketchPoint],
    selected: (&[u8], usize, usize),
    kind: ConstructionRecipeKind,
) -> Vec<DatumInputPick> {
    let held = (groups, sketch_points);
    with_records(held, selected, kind, |ctx, scan, records| {
        read(ctx, scan, std::slice::from_ref(scope), records).unwrap()
    })
}

fn with_records<T>(
    (groups, sketch_points): (&[DesignConstructionOperandGroup], &[SketchPoint]),
    (bytes, record_at, name_at): (&[u8], usize, usize),
    kind: ConstructionRecipeKind,
    read: impl FnOnce(&DecodeContext<'_>, &ContainerScan<'_>, DatumInputRecords<'_>) -> T,
) -> T {
    let bulk = format!("{FOLDER}/BulkStream.dat");
    let stream = cadmpeg_f3d_native::ids::native_scope(&bulk);
    let meta = cadmpeg_f3d_native::ids::native_scope(&format!("{FOLDER}/MetaStream.dat"));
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
    let selection_guid = if sketch_points.is_empty() {
        RECIPE_GUID
    } else {
        "5A1BF548-241F-46FD-9FB5-E4B05126EB9D"
    };
    let types = [
        type_row(&meta, 0, selection_guid, SELECTION),
        type_row(&meta, 1, POINT_DATA_TYPE_GUID, POINT),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(&bulk, stored).unwrap();
    zip.write_all(bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        read(
            &ctx,
            scan,
            DatumInputRecords {
                headers: std::slice::from_ref(&header),
                groups,
                recipes: std::slice::from_ref(&recipe),
                sketch_points,
                types: &types,
            },
        )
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

fn point_limit(
    locators: u32,
    sketch_points: &[SketchPoint],
    selected: (&[u8], usize, usize),
    kind: ConstructionRecipeKind,
) -> Vec<DatumInputPick> {
    let stream = cadmpeg_f3d_native::ids::native_scope(&format!("{FOLDER}/BulkStream.dat"));
    let mut scope = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#1"),
        DesignFeatureKind::Extrude,
        1,
    )
    .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope")
    };
    *payload = Some(DesignExtrudeScope {
        extrude_prologue: Some(crate::test_support::extrusion::prologue(
            DesignExtrudeExtent::OneSidedToFace,
            DesignExtrudeStart::ProfilePlane,
        )),
        ..DesignExtrudeScope::default()
    });
    let wire = crate::test_support::history::operand_group_wire(
        &format!("{stream}:operand-group#43"),
        1,
        &[SELECTION],
    );
    let mut group: DesignConstructionOperandGroup =
        cadmpeg_core::serde_erase::json::from_value(wire).unwrap();
    group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage: DesignExtrudeFaceRole::Termination,
    };
    group.frame.auxiliary_records = (100..100 + locators)
        .map(|value| Located { value, offset: 0 })
        .collect();
    read_scope(&scope, &[group], sketch_points, selected, kind)
}

#[test]
fn a_vertex_recipe_limits_an_extrude_in_its_own_occurrence() {
    let vertex = ConstructionRecipeKind::Vertex;
    let (bytes, record_at, name_at) = selection(b"vertex_recipe_data", &[-1, 1, 0, -1]);
    let selected = (bytes.as_slice(), record_at, name_at);
    assert_recipe(
        &point_limit(0, &[], selected, vertex),
        SELECTION,
        vertex,
        DatumLocus::Unplaced,
    );
    assert!(point_limit(2, &[], selected, vertex).is_empty());
    let (bytes, record_at, name_at) = selection(b"bounded_face_recipe_data", &[0, -1]);
    let selected = (bytes.as_slice(), record_at, name_at);
    assert!(point_limit(0, &[], selected, ConstructionRecipeKind::BoundedFace).is_empty());
}

#[test]
fn a_sketch_point_limits_an_extrude() {
    const ID: &str = "sketch-point#7";
    let stream = cadmpeg_f3d_native::ids::native_scope(&format!("{FOLDER}/BulkStream.dat"));
    let mut point = crate::design::test_support::sketch_point_draft(format!("{stream}:{ID}"), 7);
    point.owner_reference = Some(304);
    let point = SketchPoint::try_from(point).unwrap();
    let bytes = crate::design::test_support::nested_selection_envelope(
        *b"369",
        SELECTION,
        "2b40eee7-408c-429b-9216-8b6f7e9a62c9",
        [*b"260", *b"278", *b"364", *b"368"],
        &super::super::tests::compact_identity(304, 7),
        *b"348",
        SELECTION + 4,
    );
    let selected = (bytes.as_slice(), 0, 1);
    let picks = point_limit(0, &[point], selected, ConstructionRecipeKind::Vertex);
    let [pick] = picks.as_slice() else {
        panic!("one point, found {picks:?}")
    };
    assert_eq!(pick.record_index, SELECTION);
    assert_eq!(
        pick.name,
        DatumInputName::SketchPoint(format!("{stream}:{ID}"))
    );
}

#[test]
fn a_vertex_recipe_of_a_placed_group_gives_its_names() {
    let stream = cadmpeg_f3d_native::ids::native_scope(&format!("{FOLDER}/BulkStream.dat"));
    let id = format!("{stream}:operand-group#43");
    let group: DesignConstructionOperandGroup = cadmpeg_core::serde_erase::json::from_value(
        crate::test_support::history::operand_group_wire(&id, 1, &[SELECTION]),
    )
    .unwrap();
    let place = || LimitPlace {
        context: "11111111-1111-1111-1111-111111111111"
            .to_owned()
            .try_into()
            .unwrap(),
        place: DesignOccurrencePlace {
            keys: Vec::new(),
            placement: SketchPlacementMatrix::IDENTITY,
        },
    };
    let places = LimitPlaces {
        own: place(),
        target: place(),
    };
    let placed = HashMap::from([(id.clone(), places)]);
    for (name, program, kind, limits, names) in [
        (
            &b"vertex_recipe_data"[..],
            &[-1, 1, 0, -1][..],
            ConstructionRecipeKind::Vertex,
            &placed,
            &[("2", 301)][..],
        ),
        (
            b"vertex_recipe_data",
            &[-1, 1, 0, -1],
            ConstructionRecipeKind::Vertex,
            &HashMap::new(),
            &[],
        ),
        (
            b"bounded_face_recipe_data",
            &[0, -1],
            ConstructionRecipeKind::BoundedFace,
            &placed,
            &[],
        ),
    ] {
        let (bytes, record_at, name_at) = selection(name, program);
        let held = (std::slice::from_ref(&group), &[][..]);
        let selected = (bytes.as_slice(), record_at, name_at);
        let found = with_records(held, selected, kind, |ctx, scan, records| {
            limit_vertices(ctx, scan, limits, records).unwrap()
        });
        let read = found
            .get(&id)
            .into_iter()
            .flatten()
            .map(|name| (name.token.as_str(), name.design_reference))
            .collect::<Vec<_>>();
        assert_eq!(read, names);
    }
}
