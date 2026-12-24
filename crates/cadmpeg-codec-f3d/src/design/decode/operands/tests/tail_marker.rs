// SPDX-License-Identifier: Apache-2.0
//! Members whose tail names a separate status record.

use crate::design::decode::operands::face_operand_frames::{parse_face_operand, FaceOperandFrame};
use crate::design::decode::operands::recipe_operands::parse_edge_operand;
use crate::design::decode::operands::sketch_profiles::{
    bind_sketch_profiles, parse_sketch_profile,
};
use crate::design::decode::operands::tail_marker::nested_record_delta;
use crate::design::test_support::{indexed_record_offsets_for_test, with_test_decode_context};
use crate::records::decal::DesignRecordHeader;
use crate::records::entity_header::{
    DesignEntityHeader, DesignEntityRegistration, SketchHeaderReferences, DESIGN_MODULE_SKETCH,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::test_support::{indexed_header, lp_ascii, lp_utf16, push_marked_reference};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: u32 = 98;
const MEMBER: u32 = 100;
const MARKER: u32 = 900;

/// The end of a member body, its paired header, and record `N + 1`.
fn close_member(bytes: &mut Vec<u8>, member: u32, marker: u32) {
    push_marked_reference(bytes, marker);
    bytes.extend_from_slice(&[1, 0, 0]);
    push_marked_reference(bytes, member + 1);
    bytes.push(0);
    push_marked_reference(bytes, SCOPE);
    indexed_header(bytes, *b"271", member);
    indexed_header(bytes, *b"375", member + 1);
}

/// The marker record and the header that ends it.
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

/// Append a recipe record and return its recipe.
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
    let scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#60"),
        DesignFeatureKind::Fillet,
        SCOPE,
    );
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
        // The next member stores its own edge recipe.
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
                None,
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

    // Without a status layout the reader keeps the ordinary arrangement.
    let mut payload = [0; 18];
    payload[4] = 1;
    let (bytes, recipes) = build(&payload);
    let ordinary = parse(&bytes, &recipes).expect("ordinary envelope");
    assert_eq!(ordinary.recipe_record_index(), MEMBER + 3);
}

#[test]
fn a_separate_status_record_can_hold_properties_references_and_a_status_word() {
    let mut legacy = vec![0; 9];
    legacy.push(1);
    legacy.extend_from_slice(&1u32.to_le_bytes());
    lp_ascii(&mut legacy, "IsLegacyStatus");
    lp_ascii(&mut legacy, "IntrinsicMetaTypebool");
    legacy.push(1);
    legacy.extend_from_slice(&1u32.to_le_bytes());
    push_marked_reference(&mut legacy, 950);
    legacy.extend_from_slice(&2u32.to_le_bytes());

    let mut no_properties = vec![0; 9];
    no_properties.push(1);
    no_properties.extend_from_slice(&[0; 12]);

    let mut status_word = vec![0; 14];
    status_word.extend_from_slice(&3u32.to_le_bytes());

    let mut trailing_byte = vec![0; 19];
    trailing_byte[18] = 1;
    let mut count_without_references = vec![0; 18];
    count_without_references[10] = 1;

    for (payload, admitted) in [
        (vec![0; 18], true),
        (legacy, true),
        (no_properties, true),
        (status_word, true),
        (trailing_byte, false),
        (count_without_references, false),
    ] {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"311", MEMBER);
        close_member(&mut bytes, MEMBER, MARKER);
        indexed_header(&mut bytes, *b"289", MEMBER + 2);
        marker_record(&mut bytes, &payload);
        let delta =
            nested_record_delta(&bytes, &indexed_record_offsets_for_test(&bytes), 0, MEMBER);
        assert_eq!(delta, if admitted { 2 } else { 3 }, "{payload:?}");
    }
}

#[test]
fn a_face_member_with_a_separate_marker_reads_its_first_recipe_record() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"311", MEMBER);
    close_member(&mut bytes, MEMBER, MARKER);
    let recipes = [2, 3].map(|delta| {
        recipe_record(
            &mut bytes,
            MEMBER + delta,
            ConstructionRecipeKind::Face,
            &[0, -1],
        )
    });
    indexed_header(&mut bytes, *b"288", MEMBER + 4);
    marker_record(&mut bytes, &[0; 18]);
    let scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#60"),
        DesignFeatureKind::OffsetFaces,
        SCOPE,
    );
    let operand = with_test_decode_context(|ctx| {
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
    .expect("face operand with a separate marker");
    assert_eq!(operand.recipe_record_index(), MEMBER + 2);
    assert_eq!(operand.recipe_id, recipes[0].id);
    assert_eq!(operand.next_record_index, MEMBER + 3);
}

/// Append a face-recipe record whose one operand carries `token` with
/// `references`. `runs` are the reference runs before the recipe.
fn named_face_recipe(
    bytes: &mut Vec<u8>,
    record_index: u32,
    runs: &[Vec<u32>],
    token: &str,
    references: &[i32],
) -> ConstructionRecipe {
    indexed_header(bytes, *b"288", record_index);
    bytes.extend_from_slice(&[0; 10]);
    for run in runs {
        bytes.extend_from_slice(&u32::try_from(run.len()).unwrap().to_le_bytes());
        for record in run {
            push_marked_reference(bytes, *record);
        }
    }
    for word in [1u32, 3, 1, 1] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    lp_ascii(bytes, token);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(references.len()).unwrap().to_le_bytes());
    for reference in references {
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let name_at = bytes.len();
    bytes.extend_from_slice(b"face_recipe_data");
    for word in [0i32, -1] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{name_at}"),
        byte_offset: u64_from_index(name_at),
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 0,
        record_index: None,
    }
}

/// The distance to the recipe record that a face member reads, with the token
/// and the Design references of that recipe. The nested record is `nested`
/// records after the member. Two records hold the recipes of adjacent faces and
/// the next one the recipe of the selected face, after `runs`. The member names
/// that record at `prefix_offset`.
fn selected_face_recipe(
    nested: u32,
    prefix_offset: usize,
    runs: &[Vec<u32>],
) -> (u32, String, Vec<i64>) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"311", MEMBER);
    bytes.resize(prefix_offset, 0);
    push_marked_reference(&mut bytes, MEMBER + nested + 2);
    let marker = if nested == 2 { MARKER } else { MEMBER + 2 };
    close_member(&mut bytes, MEMBER, marker);
    if nested == 3 {
        indexed_header(&mut bytes, *b"273", MEMBER + 2);
        bytes.extend_from_slice(&[0; 18]);
    }
    let recipes = [
        named_face_recipe(&mut bytes, MEMBER + nested, &[], "5", &[41, 42]),
        named_face_recipe(&mut bytes, MEMBER + nested + 1, &[], "6", &[41]),
        named_face_recipe(&mut bytes, MEMBER + nested + 2, runs, "8", &[51, -61]),
    ];
    indexed_header(&mut bytes, *b"324", MEMBER + nested + 3);
    marker_record(&mut bytes, &[0; 18]);
    let scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#60"),
        DesignFeatureKind::DeleteFace,
        SCOPE,
    );
    let operand = with_test_decode_context(|ctx| {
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
    .expect("face operand");
    assert_eq!(operand.next_record_index, operand.recipe_record_index() + 1);
    let references = &operand.recipe_references;
    for reference in references {
        let at = usize::try_from(reference.design_reference_offset).unwrap();
        let stored = i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(i64::from(stored), reference.design_reference);
    }
    (
        operand.recipe_record_index() - MEMBER,
        references[0].token.clone(),
        references
            .iter()
            .map(|reference| reference.design_reference)
            .collect(),
    )
}

#[test]
fn a_face_member_reads_the_recipe_that_follows_the_recipes_of_the_adjacent_faces() {
    for nested in [2, 3] {
        let adjacent = vec![MEMBER + nested, MEMBER + nested + 1];
        let selected = (nested + 2, "8".to_owned(), vec![51, -61]);
        for prefix_offset in [22, 23] {
            for repeated in [Vec::new(), adjacent.clone()] {
                assert_eq!(
                    selected_face_recipe(nested, prefix_offset, &[repeated, adjacent.clone()]),
                    selected
                );
            }
        }
    }
}

#[test]
fn a_face_member_keeps_its_nested_recipe_when_the_named_record_lists_other_records() {
    for nested in [2, 3] {
        let first = MEMBER + nested;
        for listed in [vec![first], vec![first + 1], vec![first, 700]] {
            assert_eq!(
                selected_face_recipe(nested, 23, &[Vec::new(), listed]),
                (nested, "5".to_owned(), vec![41, 42])
            );
        }
        assert_eq!(
            selected_face_recipe(nested, 23, &[vec![first], vec![first, first + 1]]),
            (nested, "5".to_owned(), vec![41, 42])
        );
    }
}

/// What record `N + 2` of a sketch-profile operand holds.
#[derive(Clone, Copy)]
enum Selected {
    /// One region of one entry of the kind.
    Region(u32),
    Text,
}

/// Append a sketch-profile operand of Sketch 172 with a 94-byte tail.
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
    // Without the two headers that `close_member` appends.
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
fn a_sketch_profile_with_a_94_byte_tail_reads_its_selection_after_a_separate_marker() {
    let entity = sketch_entity(STREAM);
    let parse = |marker, payload: &[u8], selected| {
        let mut bytes = Vec::new();
        profile_member(&mut bytes, MEMBER, marker, selected);
        marker_record(&mut bytes, payload);
        parse_sketch_profile(&bytes, STREAM, 1, &header(), std::slice::from_ref(&entity))
    };
    let profile =
        parse(MARKER, &[0; 18], Selected::Region(3)).expect("profile with a separate marker");
    assert_eq!(profile.entity_id.suffix(), 172);
    let selection = profile.region_selection.expect("selected region");
    assert_eq!(selection.record_index, MEMBER + 2);
    assert_eq!(selection.regions[0].members[0].curve_primary_id.get(), 81);

    let text = parse(MARKER, &[0; 18], Selected::Text).expect("text selection");
    assert!(text.region_selection.is_none());

    // A region selection that does not read selects no whole Sketch.
    assert!(parse(MARKER, &[0; 18], Selected::Region(9)).is_none());
    // The selection index is taken by the marker, or no marker is stored.
    assert!(parse(MEMBER + 2, &[0; 18], Selected::Region(3)).is_none());
    assert!(parse(MARKER, &[1; 18], Selected::Region(3)).is_none());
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
        let mut scope = DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#1"),
            DesignFeatureKind::Extrude,
            1,
        );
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
                &headers,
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
    // Record `N + 2` holds no recipe; a later record holds one of each kind.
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
        DesignParameterScope::empty(&format!("{STREAM}:design-parameter-scope#60"), kind, SCOPE)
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
                Some(u64_from_index(bytes.len())),
            )
            .map(|operand| operand.expect("recipe allocation admitted"))
        });
        assert_eq!(edge, None, "edge recipe after record {next_index}");
    }
}
