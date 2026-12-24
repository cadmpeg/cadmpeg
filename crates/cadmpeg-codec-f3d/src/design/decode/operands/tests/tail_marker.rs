// SPDX-License-Identifier: Apache-2.0
//! Members whose tail names a separate status record.

use crate::design::decode::operands::face_operand_frames::{parse_face_operand, FaceOperandFrame};
use crate::design::decode::operands::recipe_operands::parse_edge_operand;
use crate::design::decode::operands::sketch_profiles::parse_sketch_profile;
use crate::design::decode::operands::tail_marker::nested_record_delta;
use crate::design::test_support::{indexed_record_offsets_for_test, with_test_decode_context};
use crate::records::decal::DesignRecordHeader;
use crate::records::entity_header::{
    DesignEntityHeader, DesignEntityRegistration, SketchHeaderReferences, DESIGN_MODULE_SKETCH,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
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
fn close_member(bytes: &mut Vec<u8>, marker: u32) {
    push_marked_reference(bytes, marker);
    bytes.extend_from_slice(&[1, 0, 0]);
    push_marked_reference(bytes, MEMBER + 1);
    bytes.push(0);
    push_marked_reference(bytes, SCOPE);
    indexed_header(bytes, *b"271", MEMBER);
    indexed_header(bytes, *b"375", MEMBER + 1);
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
        close_member(&mut bytes, MARKER);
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
        close_member(&mut bytes, MARKER);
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
    close_member(&mut bytes, MARKER);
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

#[test]
fn a_sketch_profile_with_a_94_byte_tail_reads_its_regions_after_a_separate_marker() {
    let build = |marker: u32, payload: &[u8]| {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"306", MEMBER);
        bytes.extend_from_slice(&[0; 10]);
        push_marked_reference(&mut bytes, MEMBER + 2);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        lp_utf16(&mut bytes, "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b");
        lp_utf16(&mut bytes, "172");
        let tail_at = bytes.len();
        for word in [1u32, 0, 1] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        push_marked_reference(&mut bytes, 500);
        bytes.extend_from_slice(&0x0000_0041_0000_0000u64.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&5u32.to_le_bytes());
        bytes.extend_from_slice(&0.0f64.to_le_bytes());
        bytes.extend_from_slice(&5u32.to_le_bytes());
        close_member(&mut bytes, marker);
        // Without the two headers that `close_member` appends.
        assert_eq!(bytes.len() - 22 - tail_at, 94);
        indexed_header(&mut bytes, *b"449", MEMBER + 2);
        bytes.extend_from_slice(&[0; 10]);
        push_marked_reference(&mut bytes, MEMBER);
        for word in [1u32, 1, 1, 3, 81] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 12]);
        for word in [0u32, 1, 1] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 8]);
        bytes.push(1);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        indexed_header(&mut bytes, *b"283", MEMBER + 2);
        marker_record(&mut bytes, payload);
        bytes
    };
    let entity = DesignEntityHeader {
        id: format!("{STREAM}:entity#172"),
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
            crate::records::identity::ReferenceRun::unlocated(Vec::new()),
        )
        .expect("valid module registration"),
    };
    let parse = |bytes: &[u8]| {
        parse_sketch_profile(bytes, STREAM, 1, &header(), std::slice::from_ref(&entity))
    };
    let profile = parse(&build(MARKER, &[0; 18])).expect("profile with a separate marker");
    assert_eq!(profile.entity_id.suffix(), 172);
    let selection = profile.region_selection.expect("selected region");
    assert_eq!(selection.record_index, MEMBER + 2);
    assert_eq!(selection.regions[0].members[0].curve_primary_id.get(), 81);

    // The selection index is taken by the marker, or no marker is stored.
    assert!(parse(&build(MEMBER + 2, &[0; 18])).is_none());
    assert!(parse(&build(MARKER, &[1; 18])).is_none());
}

#[test]
fn a_curve_member_with_a_separate_status_record_takes_no_later_recipe() {
    // Record `N + 2` holds no recipe; a later record holds one of each kind.
    let build = |kind: ConstructionRecipeKind, next_index: u32| {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"306", MEMBER);
        close_member(&mut bytes, MARKER);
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
