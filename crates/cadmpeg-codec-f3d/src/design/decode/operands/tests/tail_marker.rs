// SPDX-License-Identifier: Apache-2.0
//! Members whose tail names a separate status record.

use crate::design::decode::operands::face_operand_frames::{parse_face_operand, FaceOperandFrame};
use crate::design::decode::operands::recipe_operands::parse_edge_operand;
use crate::design::decode::operands::sketch_profiles::bind_sketch_profiles;
use crate::design::test_support::{indexed_record_offsets_for_test, with_test_decode_context};
use crate::test_support::recipe_prefix::{recipe_prefix, Name};
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::entity_header::{
    DesignEntityHeader, DesignEntityRegistration, SketchHeaderReferences, DESIGN_MODULE_SKETCH,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: u32 = 98;
const MEMBER: u32 = 100;
const MARKER: u32 = 900;

fn close_member(bytes: &mut Vec<u8>, member: u32, marker: u32) {
    push_marked_reference(bytes, marker);
    bytes.extend_from_slice(&[1, 0, 0]);
    push_marked_reference(bytes, member + 1);
    bytes.push(0);
    push_marked_reference(bytes, SCOPE);
    indexed_header(bytes, *b"271", member);
    indexed_header(bytes, *b"375", member + 1);
}

fn marker_record(bytes: &mut Vec<u8>, payload: &[u8]) {
    indexed_header(bytes, *b"273", MARKER);
    bytes.extend_from_slice(payload);
    indexed_header(bytes, *b"273", MARKER + 1);
}

fn header() -> DesignRecordHeader {
    DesignRecordHeader {
        id: format!("{STREAM}:design-record-header#0"),
        byte_offset: 0,
        class_tag: "311".to_owned().try_into().unwrap(),
        record_index: MEMBER,
    }
}

fn recipe_record(
    bytes: &mut Vec<u8>,
    record_index: u32,
    kind: ConstructionRecipeKind,
    program: &[i32],
) -> ConstructionRecipe {
    let name = match kind {
        ConstructionRecipeKind::Edge => "edge_recipe_data",
        _ => "face_recipe_data",
    };
    indexed_header(bytes, *b"289", record_index);
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let name_at = bytes.len();
    bytes.extend_from_slice(name.as_bytes());
    for word in program {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{name_at}"),
        byte_offset: u64_from_index(name_at),
        kind,
        design: None,
        recipe_index: 0,
        record_index: None,
    }
}

#[test]
fn an_edge_member_with_a_separate_marker_reads_its_recipe_at_the_second_record() {
    const PROGRAM: [i32; 8] = [-1, -1, 2, 0, -1, 1, -1, 7];
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#60"),
        DesignFeatureKind::Fillet,
        SCOPE,
    )
    .unwrap();
    let build = |payload: &[u8]| {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"311", MEMBER);
        close_member(&mut bytes, MEMBER, MARKER);
        let own = recipe_record(
            &mut bytes,
            MEMBER + 2,
            ConstructionRecipeKind::Edge,
            &PROGRAM,
        );
        let other = recipe_record(
            &mut bytes,
            MEMBER + 3,
            ConstructionRecipeKind::Edge,
            &PROGRAM,
        );
        indexed_header(&mut bytes, *b"324", MEMBER + 4);
        marker_record(&mut bytes, payload);
        (bytes, [own, other])
    };
    let parse = |bytes: &[u8], recipes: &[ConstructionRecipe]| {
        with_test_decode_context(|ctx| {
            parse_edge_operand(
                ctx,
                bytes,
                &indexed_record_offsets_for_test(bytes),
                &scope,
                (0, &header()),
                recipes,
                (None, false),
            )
            .map(|operand| operand.expect("recipe allocation admitted"))
        })
    };
    let (bytes, recipes) = build(&[0; 18]);
    let operand = parse(&bytes, &recipes).expect("edge operand with a separate marker");
    assert_eq!(operand.recipe_record_index(), MEMBER + 2);
    assert_eq!(operand.recipe_id, recipes[0].id);
    assert_eq!(operand.next_record_index, MEMBER + 3);

    let mut wire = json::to_value(&operand).unwrap();
    let reloaded: DesignEdgeOperand = json::from_value(wire.clone()).unwrap();
    assert_eq!(reloaded, operand);
    wire["recipe_record_index"] = (MEMBER + 1).into();
    assert!(json::from_value::<DesignEdgeOperand>(wire).is_err());

    let mut payload = [0; 18];
    payload[4] = 1;
    let (bytes, recipes) = build(&payload);
    let ordinary = parse(&bytes, &recipes).expect("ordinary envelope");
    assert_eq!(ordinary.recipe_record_index(), MEMBER + 3);
}

#[derive(Clone, Copy)]
enum Selected {
    Region(u32),
    Text,
}

fn profile_member(bytes: &mut Vec<u8>, member: u32, marker: u32, selected: Selected) {
    indexed_header(bytes, *b"306", member);
    bytes.extend_from_slice(&[0; 10]);
    push_marked_reference(bytes, member + 2);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(bytes, "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b");
    lp_utf16(bytes, "172");
    let tail_at = bytes.len();
    for word in [1u32, 0, 1] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    push_marked_reference(bytes, 500);
    bytes.extend_from_slice(&0x0000_0041_0000_0000u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&5u32.to_le_bytes());
    bytes.extend_from_slice(&0.0f64.to_le_bytes());
    bytes.extend_from_slice(&5u32.to_le_bytes());
    close_member(bytes, member, marker);
    assert_eq!(bytes.len() - 22 - tail_at, 94);
    indexed_header(bytes, *b"449", member + 2);
    bytes.extend_from_slice(&[0; 10]);
    match selected {
        Selected::Region(kind) => {
            push_marked_reference(bytes, member);
            for word in [1u32, 1, 1, kind, 81] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            bytes.extend_from_slice(&[0; 12]);
            for word in [0u32, 1, 1] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            bytes.extend_from_slice(&[0; 8]);
            bytes.push(1);
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        Selected::Text => bytes.extend_from_slice(&700u64.to_le_bytes()),
    }
    indexed_header(bytes, *b"283", member + 2);
}

fn sketch_entity(stream: &str) -> DesignEntityHeader {
    DesignEntityHeader {
        id: format!("{stream}:entity#172"),
        byte_offset: 1000,
        entity_id: "0_172".to_owned().try_into().expect("valid entity ID"),
        class_tag: "269".to_owned().try_into().unwrap(),
        optional_slot_present: false,
        registration: DesignEntityRegistration::new(
            Some(DESIGN_MODULE_SKETCH.to_owned()),
            Some(SketchHeaderReferences {
                record_reference: Some(200),
                record_reference_offset: 1010,
                references: Vec::new(),
            }),
            ReferenceRun::unlocated(Vec::new()),
        )
        .expect("valid module registration"),
    }
}

#[test]
fn one_unread_region_selection_leaves_the_profile_of_the_extrude_unread() {
    const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
    let bind = |selections: &[Selected]| {
        let mut bytes = Vec::new();
        let mut headers = Vec::new();
        for (member, selected) in [100u32, 200].into_iter().zip(selections) {
            headers.push(DesignRecordHeader {
                id: format!("{STREAM}:design-record-header#{}", bytes.len()),
                byte_offset: u64_from_index(bytes.len()),
                class_tag: "306".to_owned().try_into().unwrap(),
                record_index: member,
            });
            profile_member(&mut bytes, member, MARKER, *selected);
        }
        marker_record(&mut bytes, &[0; 18]);
        let mut scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#1"),
            DesignFeatureKind::Extrude,
            1,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(
                    headers.iter().map(|header| header.record_index).collect(),
                );
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
        let mut texts = Vec::new();
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            bind_sketch_profiles(
                scan,
                std::slice::from_mut(&mut scope),
                &crate::design::decode::operands::face_sources::indexed_operand_headers(&headers),
                &[sketch_entity(STREAM)],
                &mut texts,
            )
            .unwrap()
        });
        (
            scope.extrude_profile().map(|profile| profile.record_index),
            scope.extrude_native_profiles().map(<[_]>::len),
            texts.len(),
        )
    };
    assert_eq!(bind(&[Selected::Region(3)]), (Some(100), None, 0));
    assert_eq!(bind(&[Selected::Text]), (Some(100), None, 1));
    assert_eq!(bind(&[Selected::Region(9)]), (None, None, 0));
    let both = [Selected::Region(3), Selected::Region(3)];
    assert_eq!(bind(&both), (None, Some(2), 0));
    let one_unread = [Selected::Region(3), Selected::Region(9)];
    assert_eq!(bind(&one_unread), (None, None, 0));
}

#[test]
fn a_curve_member_with_a_separate_status_record_takes_no_later_recipe() {
    let build = |kind: ConstructionRecipeKind, next_index: u32| {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"306", MEMBER);
        close_member(&mut bytes, MEMBER, MARKER);
        indexed_header(&mut bytes, *b"449", MEMBER + 2);
        bytes.extend_from_slice(&[0; 10]);
        indexed_header(&mut bytes, *b"304", next_index);
        bytes.extend_from_slice(&[0; 8]);
        let program: &[i32] = match kind {
            ConstructionRecipeKind::Edge => &[-1, -1, 2, 0, -1, 1, -1, 7],
            _ => &[0, -1],
        };
        let recipe = recipe_record(&mut bytes, 700, kind, program);
        indexed_header(&mut bytes, *b"304", 701);
        marker_record(&mut bytes, &[0; 18]);
        (bytes, recipe)
    };
    let scope = |kind: DesignFeatureKind| {
        DesignParameterScope::try_empty(&format!("{STREAM}:design-parameter-scope#60"), kind, SCOPE)
            .unwrap()
    };
    for next_index in [MEMBER + 3, 650] {
        let (bytes, recipe) = build(ConstructionRecipeKind::Face, next_index);
        let face = with_test_decode_context(|ctx| {
            parse_face_operand(
                ctx,
                &bytes,
                &indexed_record_offsets_for_test(&bytes),
                FaceOperandFrame {
                    scope: &scope(DesignFeatureKind::Loft),
                    scope_reference_ordinal: 0,
                    group_ownership: Some((99, 0)),
                    next_byte_offset: None,
                    registered_frame: None,
                    header: &header(),
                },
                std::slice::from_ref(&recipe),
            )
            .map(|operand| operand.expect("recipe allocation admitted"))
        });
        assert_eq!(face, None, "face recipe after record {next_index}");

        let (bytes, recipe) = build(ConstructionRecipeKind::Edge, next_index);
        let edge = with_test_decode_context(|ctx| {
            parse_edge_operand(
                ctx,
                &bytes,
                &indexed_record_offsets_for_test(&bytes),
                &scope(DesignFeatureKind::Fillet),
                (0, &header()),
                std::slice::from_ref(&recipe),
                (Some(u64_from_index(bytes.len())), true),
            )
            .map(|operand| operand.expect("recipe allocation admitted"))
        });
        assert_eq!(edge, None, "edge recipe after record {next_index}");
    }
}

/// A face member with three edge recipes before its own recipe. The own record
/// lists them in the first of its two runs, and the second run is empty.
#[test]
fn a_face_member_with_recipes_of_its_edges_reads_the_recipe_that_follows_them() {
    let names: &[Name<'_>] = &[("4", &[501, -502, 503]), ("4", &[504, 505])];
    let parse = |first: u32| {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"311", MEMBER);
        bytes.extend_from_slice(&[0; 12]);
        push_marked_reference(&mut bytes, MEMBER + 6);
        close_member(&mut bytes, MEMBER, MEMBER + 2);
        indexed_header(&mut bytes, *b"273", MEMBER + 2);
        bytes.extend_from_slice(&[0; 18]);
        let edge = [-1, -1, 2, 0, -1, 1, -1, 7];
        let mut recipes = (3..6)
            .map(|delta| {
                recipe_record(
                    &mut bytes,
                    MEMBER + delta,
                    ConstructionRecipeKind::Edge,
                    &edge,
                )
            })
            .collect::<Vec<_>>();
        let mut prefix = recipe_prefix(&[names], &[&[("", &[601])]]);
        let mut runs = 3u32.to_le_bytes().to_vec();
        for delta in 0..3 {
            push_marked_reference(&mut runs, first + delta);
        }
        runs.extend_from_slice(&0u32.to_le_bytes());
        prefix.splice(10..10, runs);
        indexed_header(&mut bytes, *b"354", MEMBER + 6);
        bytes.extend_from_slice(&prefix);
        bytes.extend_from_slice(&16u32.to_le_bytes());
        let name_at = bytes.len();
        bytes.extend_from_slice(b"face_recipe_data");
        bytes.extend_from_slice(&[0; 8]);
        recipes.push(ConstructionRecipe {
            id: format!("{STREAM}:construction-recipe#{name_at}"),
            byte_offset: u64_from_index(name_at),
            kind: ConstructionRecipeKind::Face,
            design: None,
            recipe_index: 3,
            record_index: None,
        });
        indexed_header(&mut bytes, *b"276", MEMBER + 7);
        let scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#60"),
            DesignFeatureKind::SurfaceDeleteFace,
            SCOPE,
        )
        .unwrap();
        with_test_decode_context(|ctx| {
            parse_face_operand(
                ctx,
                &bytes,
                &indexed_record_offsets_for_test(&bytes),
                FaceOperandFrame {
                    scope: &scope,
                    scope_reference_ordinal: 0,
                    group_ownership: Some((99, 0)),
                    next_byte_offset: None,
                    registered_frame: None,
                    header: &header(),
                },
                &recipes,
            )
            .map(|operand| operand.expect("recipe allocation admitted"))
        })
    };
    let operand = parse(MEMBER + 3).expect("face operand after the recipes of its edges");
    assert_eq!(operand.recipe_record_index(), MEMBER + 6);
    assert_eq!(operand.next_record_index, MEMBER + 7);
    assert_eq!(operand.recipe_kind, ConstructionRecipeKind::Face);
    let references = operand
        .recipe_references
        .iter()
        .map(|reference| reference.design_reference)
        .collect::<Vec<_>>();
    assert_eq!(references, [501, -502, 503, 504, 505]);
    // The run names other records than those before the own recipe.
    assert_eq!(parse(MEMBER + 30), None);
}
