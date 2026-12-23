// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::operands::work_constructions::{
    angle_plane_input, work_plane_input_selection,
};
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::path_features::pipe::RECIPE_GUID;
use crate::test_support::{indexed_header, lp_utf16};
use std::collections::HashMap;

const INPUT: u32 = 100;
const SELECTION: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
const IDENTITY: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";

/// The entity selection `INPUT` with `identity` after the header of its
/// identity record `INPUT + 3`, closed by the header of record `next`.
fn selection(identity: &[u8], next: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"369", INPUT);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&(INPUT + 3).to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "7b3dec6f-f69c-4bfa-a537-9274f341c66e");
    lp_utf16(&mut bytes, "2b40eee7-408c-429b-9216-8b6f7e9a62c9");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    indexed_header(&mut bytes, *b"257", INPUT);
    indexed_header(&mut bytes, *b"306", INPUT + 1);
    indexed_header(&mut bytes, *b"359", INPUT + 2);
    indexed_header(&mut bytes, *b"360", INPUT + 3);
    bytes.extend_from_slice(identity);
    indexed_header(&mut bytes, *b"400", next);
    bytes
}

/// One primary identity after the ten zero bytes of the identity record.
fn single(primary: u64) -> Vec<u8> {
    let mut identity = vec![0; 10];
    identity.extend_from_slice(&primary.to_le_bytes());
    identity
}

/// A curve identity, a primary identity, and a secondary identity.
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

fn types(
    selection: (&'static str, u32),
    identity: (&'static str, u32),
) -> HashMap<u64, Vec<(&'static str, u32)>> {
    HashMap::from([
        (u64::from(INPUT), vec![selection]),
        (u64::from(INPUT + 3), vec![identity]),
    ])
}

#[test]
fn a_work_plane_input_reads_the_one_identity_of_a_registered_entity_selection() {
    for next in [INPUT + 4, INPUT + 5] {
        let bytes = selection(&single(503), next);
        let read =
            work_plane_input_selection(&bytes, &types((SELECTION, 1), (IDENTITY, 0)), &header())
                .expect("a registered single-identity selection");
        assert_eq!(read.record_index, INPUT);
        assert_eq!(read.primary_identity, 503);
        let offset = usize::try_from(read.primary_identity_offset).unwrap();
        assert_eq!(bytes[offset..offset + 8], 503u64.to_le_bytes());
    }
}

#[test]
fn a_work_plane_input_refuses_another_registration_identity_or_end() {
    let single_bytes = selection(&single(503), INPUT + 4);
    let mut padded = single(503);
    padded.push(0);
    for (bytes, types) in [
        (single_bytes.clone(), types((SELECTION, 2), (IDENTITY, 0))),
        (single_bytes.clone(), types((RECIPE_GUID, 1), (IDENTITY, 0))),
        (single_bytes.clone(), types((SELECTION, 1), (IDENTITY, 1))),
        (single_bytes.clone(), types((SELECTION, 1), (SELECTION, 0))),
        (
            single_bytes.clone(),
            HashMap::from([(u64::from(INPUT), vec![(SELECTION, 1)])]),
        ),
        (
            single_bytes.clone(),
            HashMap::from([
                (u64::from(INPUT), vec![(SELECTION, 1)]),
                (u64::from(INPUT + 3), vec![(RECIPE_GUID, 3), (IDENTITY, 0)]),
            ]),
        ),
        (
            single_bytes,
            HashMap::from([
                (u64::from(INPUT), vec![(SELECTION, 1), (SELECTION, 1)]),
                (u64::from(INPUT + 3), vec![(IDENTITY, 0)]),
            ]),
        ),
        (
            selection(&expanded(503), INPUT + 4),
            types((SELECTION, 1), (IDENTITY, 0)),
        ),
        (
            selection(&padded, INPUT + 5),
            types((SELECTION, 1), (IDENTITY, 0)),
        ),
    ] {
        assert!(work_plane_input_selection(&bytes, &types, &header()).is_none());
    }
}

#[test]
fn an_angle_plane_input_names_an_entity_or_a_sketch_curve() {
    use crate::records::feature::scope::DesignWorkPlaneInput;
    const CURVE: &str = "E2CEFD18-D755-4E09-8E7F-953A2F6D43F8";
    let curve = |secondary: u64, container: u64, identity: u64| {
        let mut record = vec![0; 10];
        for value in [secondary, container, identity] {
            record.extend_from_slice(&value.to_le_bytes());
        }
        selection(&record, INPUT + 4)
    };
    let read = |bytes: &[u8], identity| {
        angle_plane_input(bytes, &types((SELECTION, 1), identity), &header())
    };
    let bytes = curve(0, 300, 11);
    let Some(DesignWorkPlaneInput::SketchCurve(input)) = read(&bytes, (CURVE, 0)) else {
        panic!("a sketch-curve selection")
    };
    assert_eq!(input.record_index, INPUT);
    assert_eq!(input.sketch_placement_record, 300);
    assert_eq!(input.curve_identity, 11);
    let offset = usize::try_from(input.sketch_placement_offset).unwrap();
    assert_eq!(bytes[offset..offset + 8], 300u64.to_le_bytes());
    assert!(matches!(
        read(&selection(&single(503), INPUT + 4), (IDENTITY, 0)),
        Some(DesignWorkPlaneInput::Entity(_))
    ));
    for (bytes, identity) in [
        (curve(0, 300, 11), (CURVE, 1)),
        (curve(0, 300, 11), (IDENTITY, 0)),
        (curve(7, 300, 11), (CURVE, 0)),
        (curve(0, 0, 11), (CURVE, 0)),
        (curve(0, 300, 0), (CURVE, 0)),
        (selection(&single(503), INPUT + 4), (CURVE, 0)),
    ] {
        assert!(read(&bytes, identity).is_none());
    }
}

/// A recipe selection 200 whose envelope holds one recipe of each family in
/// `families`, in record 203 or, with `later_record`, in a record 204 after
/// it, closed by the header of record `next`, with the recipe records it
/// names.
fn recipe_selection(
    families: &[(&[u8], crate::records::recipes::ConstructionRecipeKind)],
    next: u32,
    later_record: bool,
) -> (
    Vec<u8>,
    Vec<crate::records::recipes::ConstructionRecipe>,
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
        recipes.push(crate::records::recipes::ConstructionRecipe {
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

/// The registrations of a recipe selection 200 of type `selection` and of
/// its three nested records.
fn envelope(selection: (&'static str, u32)) -> HashMap<u64, Vec<(&'static str, u32)>> {
    HashMap::from([
        (200, vec![selection]),
        (201, vec![("6CCF41D5-40BE-48ED-A834-18F3EAED6C57", 1)]),
        (202, vec![("5FBE538E-139B-46D4-BCAF-CC796D1E1F78", 0)]),
        (203, vec![("7ACC2A03-0261-4879-A14A-A93D661A5BDC", 3)]),
    ])
}

#[test]
fn a_tangent_plane_input_reads_the_one_face_or_vertex_recipe_of_its_envelope() {
    use crate::design::decode::operands::work_constructions::work_plane_recipe_input;
    use crate::records::recipes::ConstructionRecipeKind;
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
                registrations: &HashMap<u64, Vec<(&'static str, u32)>>,
                (past_limit, later_record): (bool, bool)| {
        let (bytes, recipes, next_at) = recipe_selection(families, next, later_record);
        let limit = if past_limit { next_at - 1 } else { next_at };
        work_plane_recipe_input(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            "f3d:Design/BulkStream.dat",
            &header,
            (&recipes, registrations),
            limit,
        )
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
    twice.get_mut(&200).unwrap().push((RECIPE_GUID, 3));
    let mut nested_other = registered.clone();
    nested_other.insert(203, vec![(IDENTITY, 0)]);
    let mut nested_missing = registered.clone();
    nested_missing.remove(&202);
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
        .map(|recipe| crate::records::recipes::ConstructionRecipe {
            id: format!(
                "f3d:Design/BulkStream.dat:construction-recipe#{}",
                recipe.byte_offset + 11
            ),
            byte_offset: recipe.byte_offset + 11,
            ..recipe.clone()
        })
        .collect::<Vec<_>>();
    assert!(work_plane_recipe_input(
        &gapped,
        &crate::design::test_support::indexed_record_offsets_for_test(&gapped),
        "f3d:Design/BulkStream.dat",
        &header,
        (&shifted, &registered),
        u64::try_from(gapped.len()).unwrap(),
    )
    .is_none());
    let (mut bytes, mut recipes, _) = recipe_selection(&[EDGE], 205, false);
    bytes.extend_from_slice(&u32::try_from(FACE.0.len()).unwrap().to_le_bytes());
    let outside = u64::try_from(bytes.len()).unwrap();
    bytes.extend_from_slice(FACE.0);
    bytes.extend_from_slice(&[0; 24]);
    indexed_header(&mut bytes, *b"308", 206);
    recipes.push(crate::records::recipes::ConstructionRecipe {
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
        (&recipes, &registered),
        u64::try_from(bytes.len()).unwrap(),
    )
    .is_none());
}
