// SPDX-License-Identifier: Apache-2.0

use crate::test_support::indexed_header;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::path_features::pipe::RECIPE_GUID;

const INPUT: u32 = 100;
const SELECTION: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
const IDENTITY: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";

fn selection(identity: &[u8], next: u32) -> Vec<u8> {
    crate::design::test_support::nested_selection_envelope(
        *b"369",
        INPUT,
        "2b40eee7-408c-429b-9216-8b6f7e9a62c9",
        [*b"257", *b"306", *b"359", *b"360"],
        identity,
        *b"400",
        next,
    )
}

fn single(primary: u64) -> Vec<u8> {
    let mut identity = vec![0; 10];
    identity.extend_from_slice(&primary.to_le_bytes());
    identity
}

fn expanded(primary: u64) -> Vec<u8> {
    let mut identity = vec![0; 10];
    identity.extend_from_slice(&7u64.to_le_bytes());
    identity.extend_from_slice(&primary.to_le_bytes());
    identity.extend_from_slice(&9u64.to_le_bytes());
    identity
}

fn header() -> DesignRecordHeader {
    DesignRecordHeader {
        id: format!("f3d:Design/BulkStream.dat:design-record-header#{INPUT}"),
        record_index: INPUT,
        class_tag: "369".to_owned().try_into().unwrap(),
        byte_offset: 0,
    }
}

type Rows = Vec<(u64, (&'static str, u32))>;

fn types(selection: (&'static str, u32), identity: (&'static str, u32)) -> Rows {
    vec![
        (u64::from(INPUT), selection),
        (u64::from(INPUT + 3), identity),
    ]
}

#[test]
fn a_line_plane_input_reads_the_selection_that_its_identity_type_states() {
    use crate::design::decode::operands::work_constructions::{
        work_plane_input, work_plane_input_kinds,
    };
    use crate::design::decode::placement_construction::work_planes::LINE_ANGLE_REF_TYPE;
    use cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneInput;
    const CURVE_IDENTITY: &str = "E2CEFD18-D755-4E09-8E7F-953A2F6D43F8";
    let entity = selection(&single(503), INPUT + 4);
    let mut pair = single(0);
    pair.extend_from_slice(&300u64.to_le_bytes());
    pair.extend_from_slice(&11u64.to_le_bytes());
    let curve = selection(&pair, INPUT + 4);
    let named_twice = selection(&expanded(300), INPUT + 4);
    let read = |bytes: &[u8], identity: &'static str| {
        let rows = type_rows(&types((SELECTION, 1), (identity, 0)));
        let records = crate::metastream::IndexedRecordOffsets::build(bytes);
        let registrations = crate::metastream::sole_types(&rows);
        work_plane_input_kinds(LINE_ANGLE_REF_TYPE)
            .iter()
            .find_map(|kind| work_plane_input(*kind, bytes, &records, &registrations, &header()))
    };
    let Some(DesignWorkPlaneInput::Entity(read_entity)) = read(&entity, IDENTITY) else {
        panic!("an entity selection")
    };
    assert_eq!(read_entity.primary_identity, 503);
    let Some(DesignWorkPlaneInput::SketchCurve(read_curve)) = read(&curve, CURVE_IDENTITY) else {
        panic!("a sketch-curve selection")
    };
    assert_eq!(read_curve.record_index, INPUT);
    assert_eq!(read_curve.sketch_placement_record, 300);
    assert_eq!(read_curve.curve_identity, 11);
    assert!(read(&entity, CURVE_IDENTITY).is_none());
    assert!(read(&curve, IDENTITY).is_none());
    assert!(read(&curve, RECIPE_GUID).is_none());
    assert!(read(&named_twice, CURVE_IDENTITY).is_none());
}

fn recipe_selection(
    families: &[(
        &[u8],
        cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind,
    )],
    next: u32,
    later_record: bool,
) -> (
    Vec<u8>,
    Vec<cadmpeg_f3d_native::records::recipes::ConstructionRecipe>,
    u64,
) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"414", 200);
    indexed_header(&mut bytes, *b"267", 200);
    indexed_header(&mut bytes, *b"308", 201);
    indexed_header(&mut bytes, *b"317", 202);
    indexed_header(&mut bytes, *b"318", 203);
    if later_record {
        indexed_header(&mut bytes, *b"308", 204);
    }
    let mut recipes = Vec::new();
    for (ordinal, (family, kind)) in families.iter().enumerate() {
        bytes.extend_from_slice(&u32::try_from(family.len()).unwrap().to_le_bytes());
        let at = u64::try_from(bytes.len()).unwrap();
        bytes.extend_from_slice(family);
        for value in [-1i32, 2, 1, -1, 0, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        recipes.push(cadmpeg_f3d_native::records::recipes::ConstructionRecipe {
            id: format!("f3d:Design/BulkStream.dat:construction-recipe#{at}"),
            byte_offset: at,
            kind: *kind,
            design: None,
            recipe_index: u32::try_from(ordinal).unwrap(),
            record_index: None,
        });
    }
    let next_at = u64::try_from(bytes.len()).unwrap();
    indexed_header(&mut bytes, *b"308", next);
    (bytes, recipes, next_at)
}

fn envelope(selection: (&'static str, u32)) -> Rows {
    vec![
        (200, selection),
        (201, ("6CCF41D5-40BE-48ED-A834-18F3EAED6C57", 1)),
        (202, ("5FBE538E-139B-46D4-BCAF-CC796D1E1F78", 0)),
        (203, ("7ACC2A03-0261-4879-A14A-A93D661A5BDC", 3)),
    ]
}

fn type_rows(rows: &Rows) -> Vec<cadmpeg_f3d_native::records::entity_header::SegmentTypeData> {
    rows.iter()
        .map(|(entity, (guid, version))| {
            crate::design::test_support::design_type(guid, None, *version, "Fusion", vec![*entity])
        })
        .collect()
}

#[test]
fn a_tangent_plane_input_reads_the_one_face_or_vertex_recipe_of_its_envelope() {
    use crate::design::decode::operands::work_constructions::work_plane_recipe_input;
    use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
    type Families<'a> = &'a [(&'static [u8], ConstructionRecipeKind)];
    const FACE: (&[u8], ConstructionRecipeKind) =
        (b"face_recipe_data", ConstructionRecipeKind::Face);
    const VERTEX: (&[u8], ConstructionRecipeKind) =
        (b"vertex_recipe_data", ConstructionRecipeKind::Vertex);
    const EDGE: (&[u8], ConstructionRecipeKind) =
        (b"edge_recipe_data", ConstructionRecipeKind::Edge);
    let header = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:design-record-header#200".into(),
        record_index: 200,
        class_tag: "414".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    let read = |families: Families<'_>,
                next: u32,
                registrations: &Rows,
                (past_limit, later_record): (bool, bool)| {
        let (bytes, recipes, next_at) = recipe_selection(families, next, later_record);
        let limit = if past_limit { next_at - 1 } else { next_at };
        work_plane_recipe_input(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            "f3d:Design/BulkStream.dat",
            &header,
            (
                &recipes,
                &crate::metastream::sole_types(&type_rows(registrations)),
            ),
            limit,
        )
        .map(Result::unwrap)
        .map(|input| {
            (
                input.record_index,
                input.recipe_kind,
                input.recipe_id == recipes[0].id,
            )
        })
    };
    let registered = envelope((RECIPE_GUID, 3));
    assert_eq!(
        read(&[FACE], 205, &registered, (false, false)),
        Some((200, ConstructionRecipeKind::Face, true))
    );
    assert_eq!(
        read(&[VERTEX], 207, &registered, (false, false)),
        Some((200, ConstructionRecipeKind::Vertex, true))
    );
    assert_eq!(
        read(&[FACE], 205, &envelope((RECIPE_GUID, 2)), (false, false)),
        Some((200, ConstructionRecipeKind::Face, true))
    );
    let mut twice = registered.clone();
    twice.push((200, (RECIPE_GUID, 3)));
    let mut nested_other = registered.clone();
    nested_other[3].1 = (IDENTITY, 0);
    let mut nested_missing = registered.clone();
    nested_missing.remove(2);
    let other = envelope((SELECTION, 1));
    let old = envelope((RECIPE_GUID, 1));
    for (families, registrations, alter) in [
        (&[FACE, VERTEX][..], &registered, (false, false)),
        (&[EDGE][..], &registered, (false, false)),
        (&[][..], &registered, (false, false)),
        (&[VERTEX][..], &registered, (false, true)),
        (&[FACE][..], &registered, (true, false)),
        (&[FACE][..], &other, (false, false)),
        (&[FACE][..], &twice, (false, false)),
        (&[FACE][..], &old, (false, false)),
        (&[FACE][..], &nested_other, (false, false)),
        (&[FACE][..], &nested_missing, (false, false)),
    ] {
        assert!(read(families, 205, registrations, alter).is_none());
    }
    let (bytes, recipes, _) = recipe_selection(&[FACE], 205, false);
    let mut gapped = bytes[..22].to_vec();
    indexed_header(&mut gapped, *b"308", 999);
    gapped.extend_from_slice(&bytes[22..]);
    let shifted = recipes
        .iter()
        .map(
            |recipe| cadmpeg_f3d_native::records::recipes::ConstructionRecipe {
                id: format!(
                    "f3d:Design/BulkStream.dat:construction-recipe#{}",
                    recipe.byte_offset + 11
                ),
                byte_offset: recipe.byte_offset + 11,
                ..recipe.clone()
            },
        )
        .collect::<Vec<_>>();
    assert!(work_plane_recipe_input(
        &gapped,
        &crate::design::test_support::indexed_record_offsets_for_test(&gapped),
        "f3d:Design/BulkStream.dat",
        &header,
        (
            &shifted,
            &crate::metastream::sole_types(&type_rows(&registered))
        ),
        u64::try_from(gapped.len()).unwrap(),
    )
    .is_none());
    let (mut bytes, mut recipes, _) = recipe_selection(&[EDGE], 205, false);
    bytes.extend_from_slice(&u32::try_from(FACE.0.len()).unwrap().to_le_bytes());
    let outside = u64::try_from(bytes.len()).unwrap();
    bytes.extend_from_slice(FACE.0);
    bytes.extend_from_slice(&[0; 24]);
    indexed_header(&mut bytes, *b"308", 206);
    recipes.push(cadmpeg_f3d_native::records::recipes::ConstructionRecipe {
        id: format!("f3d:Design/BulkStream.dat:construction-recipe#{outside}"),
        byte_offset: outside,
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 1,
        record_index: None,
    });
    assert!(work_plane_recipe_input(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        "f3d:Design/BulkStream.dat",
        &header,
        (
            &recipes,
            &crate::metastream::sole_types(&type_rows(&registered))
        ),
        u64::try_from(bytes.len()).unwrap(),
    )
    .is_none());
}
