// SPDX-License-Identifier: Apache-2.0

use super::limit_vertices;
use super::{read, DatumBody, DatumInputName, DatumInputPick, DatumInputRecords, DatumLocus};
use crate::container::ContainerScan;
use crate::design::decode::operands::limit_places::{LimitPlace, LimitPlaces};
use crate::test_support::indexed_header;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::bytes::reference_fields::{read_reference_fields, ReadField};
use cadmpeg_f3d_native::records::decal::{DesignDecalImage, DesignRecordHeader};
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
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole, DesignOperandRole,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::UnitVector3;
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
        Held::default(),
        (bytes.as_slice(), record_at, name_at),
        kind,
    )
}

#[derive(Clone, Copy, Default)]
struct Held<'a> {
    groups: &'a [DesignConstructionOperandGroup],
    sketch_points: &'a [SketchPoint],
    decals: &'a [DesignDecalImage],
    bodies: &'a [DesignBodyRecipeOperand],
}

fn read_scope(
    scope: &DesignParameterScope,
    held: Held<'_>,
    selected: (&[u8], usize, usize),
    kind: ConstructionRecipeKind,
) -> Vec<DatumInputPick> {
    with_records(held, selected, kind, |ctx, scan, records| {
        read(ctx, scan, std::slice::from_ref(scope), records).unwrap()
    })
}

fn with_records<T>(
    held: Held<'_>,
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
    let selection_guid = if held.sketch_points.is_empty() {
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
                groups: held.groups,
                recipes: std::slice::from_ref(&recipe),
                sketch_points: held.sketch_points,
                types: &types,
                decals: held.decals,
                bodies: held.bodies,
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
    let held = Held {
        groups: &[group],
        sketch_points,
        ..Held::default()
    };
    read_scope(&scope, held, selected, kind)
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
        confirmed: false,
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
        let held = Held {
            groups: std::slice::from_ref(&group),
            ..Held::default()
        };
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

const BODY: u32 = 220;
const TARGET_GROUP: u32 = 120;

/// What the target group of a Decal with the `members` names. Its placement
/// has the centre (1, 2, 3) cm and the normal +z.
fn decal_targets(
    members: &[u32],
    placed: bool,
    sketch_points: &[SketchPoint],
) -> Vec<DatumInputPick> {
    let stream = cadmpeg_f3d_native::ids::native_scope(&format!("{FOLDER}/BulkStream.dat"));
    let mut image = cadmpeg_core::json!({
        "id": format!("{stream}:decal#0"), "scope_record_index": 1,
        "scope_layout": "compact", "asset_reference_offset": 222,
        "scope_code": 1, "scope_code_offset": 232, "target_group_record_index": TARGET_GROUP,
        "target_group_reference_offset": 234, "asset_class_tag": "258",
        "asset_record_index": 17, "asset_byte_offset": 100, "asset_frame_length": 30,
        "asset_entity_suffix": 50, "asset_entity_reference_offset": 120,
        "name_class_tag": "279", "name_record_index": 18, "name_byte_offset": 130,
        "name_frame_length": 41, "asset_name": "mark.png", "asset_name_offset": 155
    });
    if placed {
        image["placement"] = cadmpeg_core::json!({
            "byte_offset": 0, "class_tag": "267", "type_version": 7, "vertex_count": 3, "ordinal": 1,
            "u_axis": [2.0, 0.0, 0.0], "v_axis": [0.0, 1.0, 0.0],
            "flag_bytes": cadmpeg_ir::native::bytes::NativeBytes::from([1u8, 0, 0]),
            "scalar_separator": 1, "reference_separator": 1, "normal_gap": 4,
            "normal": [0.0, 0.0, 1.0], "origin": [1.0, 2.0, 3.0], "image_name": "mark",
            "triangle_index_count": 3
        });
    }
    let image: DesignDecalImage = json::from_value(image).unwrap();
    let mut group = crate::test_support::extrusion::group(
        1,
        TARGET_GROUP,
        members,
        DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_A),
    );
    group.id = format!("{stream}:group#{TARGET_GROUP}");
    let body: DesignBodyRecipeOperand = json::from_value(cadmpeg_core::json!({
        "id": format!("{stream}:body-recipe#220"), "scope_record_index": 1,
        "scope_reference_ordinal": 0, "record_index": BODY, "byte_offset": 0, "class_tag": "365",
        "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "asset_id_offset": 56,
        "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 150,
        "references": [{
            "design_reference": 301, "design_reference_offset": 25, "form": 33, "form_offset": 33
        }],
        "nested_record_index": BODY + 3, "nested_record_index_offset": 38, "recipe_id": "recipe",
        "next_record_index": BODY + 4, "next_byte_offset": 240
    }))
    .unwrap();
    let scope = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#1"),
        DesignFeatureKind::Decal,
        1,
    )
    .unwrap();
    let (bytes, record_at, name_at) = selection(b"face_recipe_data", &[0, -1]);
    read_scope(
        &scope,
        Held {
            groups: std::slice::from_ref(&group),
            decals: std::slice::from_ref(&image),
            bodies: std::slice::from_ref(&body),
            sketch_points,
        },
        (bytes.as_slice(), record_at, name_at),
        ConstructionRecipeKind::Face,
    )
}

fn facing(sole: bool) -> DatumLocus {
    DatumLocus::Facing {
        point: Point3::new(10.0, 20.0, 30.0),
        normal: UnitVector3::Z_AXIS,
        sole,
    }
}

#[test]
fn a_recipe_target_of_a_decal_is_sought_at_the_centre_of_its_placement() {
    assert_recipe(
        &decal_targets(&[SELECTION], true, &[]),
        SELECTION,
        ConstructionRecipeKind::Face,
        facing(true),
    );
    assert!(decal_targets(&[SELECTION], false, &[]).is_empty());
}

#[test]
fn a_decal_names_each_member_of_its_target_group() {
    let picks = decal_targets(&[SELECTION, BODY, 230], true, &[]);
    let [recipe, body, other] = picks.as_slice() else {
        panic!("three targets, found {picks:?}")
    };
    assert_recipe(
        std::slice::from_ref(recipe),
        SELECTION,
        ConstructionRecipeKind::Face,
        facing(false),
    );
    assert_eq!(
        (body.record_index, &body.name),
        (
            BODY,
            &DatumInputName::Body(DatumBody {
                design_references: vec![301],
                locus: facing(false),
            })
        )
    );
    assert_eq!(
        (other.record_index, &other.name),
        (230, &DatumInputName::Unread)
    );
}

#[test]
fn a_decal_member_whose_type_is_no_recipe_selection_names_nothing() {
    let stream = cadmpeg_f3d_native::ids::native_scope(&format!("{FOLDER}/BulkStream.dat"));
    let mut point =
        crate::design::test_support::sketch_point_draft(format!("{stream}:sketch-point#7"), 7);
    point.owner_reference = Some(304);
    let point = SketchPoint::try_from(point).unwrap();
    let picks = decal_targets(&[SELECTION], true, &[point]);
    let [pick] = picks.as_slice() else {
        panic!("one target, found {picks:?}")
    };
    assert_eq!(
        (pick.record_index, &pick.name),
        (SELECTION, &DatumInputName::Unread)
    );
}
