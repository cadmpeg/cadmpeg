// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Joint, JointConnector, JointKind};
use cadmpeg_ir::design::refs::Member;
use serde_json::Value;

use crate::test_support::messages;
use crate::test_support::{
    assembly_document_with_list, assembly_document_with_relations, relation_list_body,
    OccurrenceSpec, RelationSpec, SiteSpec,
};

/// The joints of the container that the root scope lists for the relations.
fn joints(result: &DecodeResult) -> Vec<&Joint> {
    let design = &result.ir().design;
    let listed = |container: &cadmpeg_ir::design::container::Container| {
        design
            .scopes
            .iter()
            .any(|scope| scope.roots.contains(container.id()))
    };
    design
        .containers
        .iter()
        .filter(|container| listed(container))
        .flat_map(cadmpeg_ir::design::container::Container::members)
        .filter_map(|member| match member {
            Member::Feature(id) => design.features.iter().find(|feature| feature.id == *id),
            Member::Container(_) => None,
        })
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some(&**joint),
            _ => None,
        })
        .collect()
}

/// Agreement of a computed value with the hand-computed one.
const EPS_VALUE: f64 = 1e-9;

/// The occurrence objects, the pick objects and the relation objects.
const FIRST: u32 = 20;
const SECOND: u32 = 21;
const PICKS: [u32; 2] = [40, 41];
const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

fn sites() -> [SiteSpec<'static>; 2] {
    [
        SiteSpec {
            id: 10,
            links: Some(["C:\\x\\a.par", "a.par"]),
            long: [None, None],
        },
        SiteSpec {
            id: 11,
            links: Some(["C:\\x\\b.par", "b.par"]),
            long: [None, None],
        },
    ]
}

/// The two occurrences: the first grounded at identity and the second free,
/// 10 mm along x.
fn occurrences() -> [OccurrenceSpec; 2] {
    let mut first = OccurrenceSpec::at_identity(FIRST, 10);
    first.state = 2;
    let mut second = OccurrenceSpec::at_identity(SECOND, 11);
    second.state = 4;
    second.translation = [0.01, 0.0, 0.0];
    [first, second]
}

fn ground_first() -> RelationSpec {
    RelationSpec::Ground {
        id: 30,
        reference: FIRST,
        rotation: IDENTITY,
        translation: [0.0; 3],
    }
}

fn decode_with(
    occurrences: &[OccurrenceSpec],
    relations: &[RelationSpec],
    picks: &[u32],
) -> DecodeResult {
    let listed: Vec<u32> = relations
        .iter()
        .filter(|r| !matches!(r, RelationSpec::Raw { form: 16, .. }))
        .map(RelationSpec::id)
        .collect();
    let bytes = assembly_document_with_relations(occurrences, &sites(), &listed, relations, picks);
    let prefixed = crate::test_support::decode(bytes);
    let unprefixed = crate::test_support::decode(
        crate::test_support::assembly_document_with_relation_classes(
            occurrences,
            &sites(),
            Some(relation_list_body(&listed)),
            relations,
            picks,
            true,
        ),
    );
    assert_eq!(records(&unprefixed), records(&prefixed));
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(&unprefixed.ir().design.features).unwrap(),
        cadmpeg_core::serde_erase::json::to_value(&prefixed.ir().design.features).unwrap(),
    );
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(unprefixed.report()).unwrap(),
        cadmpeg_core::serde_erase::json::to_value(prefixed.report()).unwrap(),
    );
    prefixed
}

fn decode(relations: &[RelationSpec]) -> DecodeResult {
    decode_with(&occurrences(), relations, &PICKS)
}

fn count(result: &DecodeResult, code: &str) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .count()
}

/// The records of the native arena of relations.
fn records(result: &DecodeResult) -> Vec<serde_json::Map<String, Value>> {
    result
        .ir()
        .native
        .namespace_any("solidedge")
        .and_then(|namespace| namespace.arenas().get("assembly_relations"))
        .map(|records| {
            records
                .iter()
                .map(|record| record.fields().unwrap())
                .collect()
        })
        .unwrap_or_default()
}

fn planar(flags: u32, offset: f64) -> RelationSpec {
    RelationSpec::Planar {
        id: 31,
        operands: [SECOND, FIRST],
        picks: PICKS,
        offset,
        flags,
        dimension: 50,
    }
}

/// §9.6: a ground relation states the fact of the state word, which is
/// occurrence state and no joint.
#[test]
fn a_ground_relation_is_a_native_record_of_a_grounded_occurrence() {
    let result = decode(&[ground_first()]);
    assert_eq!(grounded(&result), [Some(true), Some(false)]);
    assert!(result.ir().design.features.is_empty());
    assert!(result.ir().design.containers.is_empty());
    let records = records(&result);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["kind"], "ground");
    assert_eq!(
        records[0]["operands"][0]["occurrence"],
        result.ir().model.occurrences[0].id.as_str()
    );
    assert_eq!(count(&result, "assembly.ground-disagrees"), 0);
    assert_eq!(count(&result, "assembly.relation-unread"), 0);
    assert_eq!(count(&result, "assembly.relation-not-typed"), 0);
}

#[test]
fn the_state_word_holds_over_a_ground_relation() {
    let mut free = occurrences();
    free[0].state = 4;
    let result = decode_with(&free, &[ground_first()], &PICKS);
    assert_eq!(grounded(&result), [Some(false), Some(false)]);
    assert_eq!(count(&result, "assembly.ground-disagrees"), 1);
    assert_eq!(records(&result).len(), 1);
}

#[test]
fn a_grounded_occurrence_without_a_ground_relation_adds_a_loss() {
    let result = decode(&[]);
    assert_eq!(grounded(&result), [Some(true), Some(false)]);
    assert_eq!(count(&result, "assembly.ground-disagrees"), 1);
    assert!(records(&result).is_empty());
}

#[test]
fn an_occurrence_keeps_its_placement_over_another_one_in_its_ground_relation() {
    let relation = RelationSpec::Ground {
        id: 30,
        reference: FIRST,
        rotation: IDENTITY,
        translation: [0.5, 0.0, 0.0],
    };
    let result = decode(&[relation]);
    assert_eq!(grounded(&result), [Some(true), Some(false)]);
    assert_eq!(placed_at(&result), Some([0.0; 3]));
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
    assert_eq!(count(&result, "assembly.ground-disagrees"), 0);
}

#[test]
fn a_planar_relation_states_its_operands_offset_and_sense() {
    let result = decode(&[ground_first(), planar(0x3002, 0.005)]);
    let records = records(&result);
    assert_eq!(records.len(), 2);
    let record = records.iter().find(|r| r["kind"] == "planar").unwrap();
    assert!((record["offset"].as_f64().unwrap() - 5.0).abs() <= EPS_VALUE);
    assert_eq!(record["opposed"], true);
    assert_eq!(record["flags"], 0x3002);
    assert_eq!(record["dimension"], 50);
    let operands = record["operands"].as_array().unwrap();
    assert_eq!(operands[0]["reference"], SECOND);
    assert_eq!(operands[0]["pick"], PICKS[0]);
    assert_eq!(operands[1]["reference"], FIRST);
    assert_eq!(operands[1]["pick"], PICKS[1]);
    let second = &result.ir().model.occurrences[1];
    assert_eq!(operands[0]["occurrence"], second.id.as_str());
    assert!(result.ir().design.features.is_empty());
    assert_eq!(count(&result, "assembly.relation-not-typed"), 1);
}

#[test]
fn a_flush_planar_relation_is_not_opposed() {
    let result = decode(&[ground_first(), planar(0x3000, 0.0)]);
    let records = records(&result);
    let record = records.iter().find(|r| r["kind"] == "planar").unwrap();
    assert_eq!(record["opposed"], false);
    assert!(record["offset"].as_f64().unwrap().abs() <= EPS_VALUE);
}

#[test]
fn axial_and_tangent_relations_keep_their_flags() {
    let result = decode(&[
        ground_first(),
        RelationSpec::Axial {
            id: 32,
            operands: [SECOND, FIRST],
            picks: PICKS,
            flags: 0x8000_3000,
            offset: 0.0,
        },
        RelationSpec::Tangent {
            id: 33,
            operands: [SECOND, FIRST],
            picks: PICKS,
            flags: 0x3040,
            dimension: 51,
        },
    ]);
    let records = records(&result);
    let axial = records.iter().find(|r| r["kind"] == "axial").unwrap();
    assert_eq!(axial["flags"], 0x8000_3000_u32);
    assert!(axial.get("dimension").is_none());
    let tangent = records.iter().find(|r| r["kind"] == "tangent").unwrap();
    assert_eq!(tangent["flags"], 0x3040);
    assert_eq!(tangent["dimension"], 51);
    assert_eq!(count(&result, "assembly.relation-not-typed"), 1);
    assert_eq!(count(&result, "assembly.relation-unread"), 0);
}

#[test]
fn an_angular_relation_states_radians_and_its_operand_groups() {
    let result = decode(&[
        ground_first(),
        RelationSpec::Angular {
            id: 34,
            operands: [FIRST, SECOND],
            picks: PICKS,
            angle: std::f64::consts::FRAC_PI_6,
            flags: 0x3700,
            dimension: 52,
        },
    ]);
    let records = records(&result);
    let angular = records.iter().find(|r| r["kind"] == "angular").unwrap();
    assert!((angular["angle"].as_f64().unwrap() - std::f64::consts::FRAC_PI_6).abs() <= EPS_VALUE);
    assert_eq!(angular["flags"], 0x3700);
    assert_eq!(angular["dimension"], 52);
    let operands = angular["operands"].as_array().unwrap();
    assert_eq!(operands[0]["reference"], FIRST);
    assert_eq!(operands[1]["pick"], PICKS[1]);
}

#[test]
fn a_relation_whose_pick_is_not_a_pick_object_is_not_transferred() {
    let result = decode_with(
        &occurrences(),
        &[ground_first(), planar(0x3002, 0.0)],
        &[40],
    );
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
    assert_eq!(records(&result).len(), 1);
}

#[test]
fn a_relation_that_names_no_occurrence_is_not_transferred() {
    let relation = RelationSpec::Planar {
        id: 31,
        operands: [99, FIRST],
        picks: PICKS,
        offset: 0.0,
        flags: 0x3002,
        dimension: 50,
    };
    let result = decode(&[ground_first(), relation]);
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
    assert_eq!(records(&result).len(), 1);
}

#[test]
fn an_angular_relation_that_names_no_occurrence_is_not_transferred() {
    let spec = RelationSpec::Angular {
        id: 34,
        operands: [98, SECOND],
        picks: PICKS,
        angle: 0.5,
        flags: 0x3700,
        dimension: 52,
    };
    let result = decode(&[ground_first(), spec]);
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
}

#[test]
fn a_relation_listed_twice_is_transferred_once() {
    let relations = [ground_first()];
    let bytes =
        assembly_document_with_relations(&occurrences(), &sites(), &[30, 30], &relations, &PICKS);
    let result = crate::test_support::decode(bytes);
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
    assert_eq!(records(&result).len(), 1);
}

#[test]
fn a_listed_object_that_is_not_a_relation_is_not_transferred() {
    let relations = [ground_first()];
    let bytes =
        assembly_document_with_relations(&occurrences(), &sites(), &[30, 40], &relations, &PICKS);
    let result = crate::test_support::decode(bytes);
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
}

#[test]
fn a_document_without_a_relation_list_leaves_its_grounded_occurrence_unrelated() {
    let bytes = crate::test_support::assembly_document(
        &[FIRST],
        &[OccurrenceSpec::at_identity(FIRST, 10)],
        &sites()[..1],
    );
    let result = crate::test_support::decode(bytes);
    // §9.6: an occurrence has a ground relation if and only if its state word
    // is 2. The occurrence has state 2 and the document has no relation.
    assert_eq!(count(&result, "assembly.ground-disagrees"), 1);
    assert!(records(&result).is_empty());
}

/// The grounding of each occurrence, in stored order.
fn grounded(result: &DecodeResult) -> Vec<Option<bool>> {
    let [scope] = result.ir().design.scopes.as_slice() else {
        panic!("one scope")
    };
    result
        .ir()
        .model
        .occurrences
        .iter()
        .map(|occurrence| scope.occurrences[&occurrence.id].grounded)
        .collect()
}

/// The translation of the first occurrence, in millimetres.
fn placed_at(result: &DecodeResult) -> Option<[f64; 3]> {
    let transform = result.ir().model.occurrences[0].transform?;
    Some(transform.affine_rows().map(|row| row[3]))
}

/// Decodes the assembly of `occurrences` that stores `list` as its relation
/// list, or none.
fn decode_list(
    occurrences: &[OccurrenceSpec],
    list: Option<Vec<u8>>,
    relations: &[RelationSpec],
) -> DecodeResult {
    crate::test_support::decode(assembly_document_with_list(
        occurrences,
        &sites(),
        list,
        relations,
        &PICKS,
    ))
}

#[test]
fn a_ground_relation_grounds_an_occurrence_with_an_unknown_state_word() {
    // §9.6: only the state words 1, 2 and 4 say whether a ground relation exists.
    let mut odd = occurrences();
    odd[0].state = 6;
    odd[1].state = 0;
    let result = decode_with(&odd, &[], &PICKS);
    assert_eq!(count(&result, "assembly.ground-disagrees"), 0);
    assert_eq!(count(&result, "assembly.grounding-unread"), 2);
    assert_eq!(grounded(&result), [None, None]);
    let result = decode_with(&odd, &[ground_first()], &PICKS);
    assert_eq!(count(&result, "assembly.ground-disagrees"), 0);
    assert_eq!(count(&result, "assembly.grounding-unread"), 2);
    assert_eq!(grounded(&result), [Some(true), None]);
}

#[test]
fn an_unreadable_occurrence_placement_takes_the_frame_of_its_ground_relation() {
    let mut unreadable = occurrences();
    unreadable[0].unit = 2.0;
    // The stored translation is in metres and the frame is in millimetres.
    let relation = RelationSpec::Ground {
        id: 30,
        reference: FIRST,
        rotation: IDENTITY,
        translation: [0.5, 0.0, 0.0],
    };
    let result = decode_with(&unreadable, &[relation], &PICKS);
    let translation = placed_at(&result).unwrap();
    assert!((translation[0] - 500.0).abs() <= EPS_VALUE);
    assert!(translation[1].abs() <= EPS_VALUE && translation[2].abs() <= EPS_VALUE);
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
    assert_eq!(count(&result, "assembly.relation-unread"), 0);
    assert_eq!(count(&result, "assembly.ground-disagrees"), 0);
}

#[test]
fn an_absent_relation_list_leaves_a_grounded_occurrence_without_a_relation() {
    // §9.6: an occurrence has a ground relation if and only if its state word is 2.
    let result = decode_list(&occurrences(), None, &[]);
    assert_eq!(count(&result, "assembly.ground-disagrees"), 1);
    assert_eq!(count(&result, "assembly.relation-unread"), 0);
    assert_eq!(grounded(&result), [Some(true), Some(false)]);
}

#[test]
fn an_absent_relation_list_with_no_grounded_occurrence_adds_nothing() {
    let mut free = occurrences();
    free[0].state = 4;
    let result = decode_list(&free, None, &[]);
    assert_eq!(count(&result, "assembly.ground-disagrees"), 0);
    assert_eq!(count(&result, "assembly.relation-unread"), 0);
}

#[test]
fn a_relation_list_without_a_readable_count_adds_one_loss() {
    // The count is the `u32` at object offset 16; the object ends at offset 18.
    let mut list = relation_list_body(&[30]);
    list.truncate(10);
    let result = decode_list(&occurrences(), Some(list), &[ground_first()]);
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
    assert!(records(&result).is_empty());
    // The ground set is empty, so the grounded occurrence has no relation.
    assert_eq!(count(&result, "assembly.ground-disagrees"), 1);
}

#[test]
fn a_ground_relation_longer_than_its_fields_is_read() {
    // §9.6 states the fields through offset 116; the object can continue.
    let relation = RelationSpec::Patched {
        spec: Box::new(ground_first()),
        at: 127,
        bytes: vec![0xAB; 9],
    };
    let result = decode(&[relation]);
    assert_eq!(count(&result, "assembly.relation-unread"), 0);
    assert_eq!(records(&result).len(), 1);
}

#[test]
fn an_unexpected_constant_word_adds_a_loss_and_keeps_the_relation() {
    let planar_spec = RelationSpec::Patched {
        spec: Box::new(planar(0x3002, 0.0)),
        at: 40,
        bytes: 2_u32.to_le_bytes().to_vec(),
    };
    let tangent_spec = RelationSpec::Patched {
        spec: Box::new(RelationSpec::Tangent {
            id: 33,
            operands: [SECOND, FIRST],
            picks: PICKS,
            flags: 0x3040,
            dimension: 51,
        }),
        at: 52,
        bytes: 5_u32.to_le_bytes().to_vec(),
    };
    let result = decode(&[ground_first(), planar_spec, tangent_spec]);
    let records = records(&result);
    assert!(records.iter().any(|r| r["kind"] == "planar"));
    assert!(records.iter().any(|r| r["kind"] == "tangent"));
    let notes = messages(&result, "assembly.relation-unread");
    assert_eq!(notes.len(), 2);
    assert!(notes
        .iter()
        .any(|m| m.contains("offset 40") && m.contains("0x2")));
    assert!(notes
        .iter()
        .any(|m| m.contains("offset 52") && m.contains("0x5")));
}

#[test]
fn a_count_above_the_entries_present_reads_the_entries_present() {
    // The count is the `u32` at object offset 16, which is offset 8 of the body.
    let mut list = relation_list_body(&[30]);
    list[8..12].copy_from_slice(&3_u32.to_le_bytes());
    let result = decode_list(&occurrences(), Some(list), &[ground_first()]);
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
    assert_eq!(records(&result).len(), 1);
}

#[test]
fn a_bad_entry_mark_skips_that_entry_and_continues() {
    // Three entries of five bytes follow the count and one bitmap byte, that is
    // from object offset 21. The mark of entry 1 is at offset 21 + 5 + 4.
    let axial = RelationSpec::Axial {
        id: 32,
        operands: [SECOND, FIRST],
        picks: PICKS,
        flags: 0x8000_3000,
        offset: 0.0,
    };
    let relations = [ground_first(), planar(0x3002, 0.0), axial];
    let mut list = relation_list_body(&[30, 31, 32]);
    list[30 - 8] = 1;
    let result = decode_list(&occurrences(), Some(list), &relations);
    let notes = messages(&result, "assembly.relation-unread");
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("entry 1"));
    let records = records(&result);
    assert_eq!(records.len(), 2);
    assert!(records.iter().any(|r| r["kind"] == "ground"));
    assert!(records.iter().any(|r| r["kind"] == "axial"));
}

#[test]
fn an_occurrence_uses_its_first_ground_relation() {
    let again = RelationSpec::Ground {
        id: 35,
        reference: FIRST,
        rotation: IDENTITY,
        translation: [0.0; 3],
    };
    let result = decode(&[ground_first(), again]);
    assert_eq!(grounded(&result), [Some(true), Some(false)]);
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
    assert_eq!(count(&result, "assembly.ground-disagrees"), 0);
}

#[test]
fn plane_pick_keeps_local_point_and_outward_normal() {
    let point = [0.007, -0.013, 0.029];
    let normal = [0.0, 1.0, 0.0];
    let bytes = crate::test_support::plane_pick_bytes(point, normal);
    let plane = super::plane_pick(&bytes).unwrap();
    for (actual, expected) in plane.point.into_iter().zip([7.0, -13.0, 29.0]) {
        assert!((actual - expected).abs() <= EPS_VALUE);
    }
    assert_eq!(plane.normal, normal);
}

#[test]
fn plane_pick_requires_its_form_and_finite_fields() {
    let mut bytes = crate::test_support::plane_pick_bytes([0.0; 3], [0.0, 0.0, -1.0]);
    assert!(super::plane_pick(&bytes[..super::assembly_plane_pick::LEN - 1]).is_none());
    bytes[super::assembly_plane_pick::TAG] = 0;
    assert!(super::plane_pick(&bytes).is_none());
    bytes[super::assembly_plane_pick::TAG] = super::assembly_plane_pick::TAG_VALUE;
    bytes[super::assembly_plane_pick::POINT..super::assembly_plane_pick::POINT + 8]
        .copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(super::plane_pick(&bytes).is_none());
}

#[test]
fn point_connect_keeps_operand_selectors() {
    let result = decode(&[
        ground_first(),
        RelationSpec::Point {
            id: 35,
            operands: [SECOND, FIRST],
            picks: PICKS,
            selectors: [7, 9],
            flags: 0x1234,
        },
    ]);
    let records = records(&result);
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
    assert_eq!(records[1]["kind"], "point");
    assert_eq!(records[1]["selectors"], cadmpeg_core::json!([7, 9]));
    assert_eq!(records[1]["operands"][0]["reference"], SECOND);
    assert_eq!(records[1]["operands"][1]["pick"], PICKS[1]);
}

#[test]
fn point_range_reads_the_high_flag_byte_under_a_loss() {
    for (flags, range) in [
        (0x0000_1234, false),
        (0x0100_1234, true),
        (0x8000_0000, true),
    ] {
        let result = decode(&[
            ground_first(),
            RelationSpec::Point {
                id: 35,
                operands: [SECOND, FIRST],
                picks: PICKS,
                selectors: [7, 9],
                flags,
            },
        ]);
        let records = records(&result);
        assert_eq!(records[1]["range"], range);
        assert_eq!(records[1]["flags"], flags);
        assert_eq!(count(&result, "assembly.relation-unread"), 1);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("range switch")));
    }
}

#[test]
fn gear_ratio_values_are_dimensionless_and_independent() {
    for values in [[7.0, 11.0], [13.0, 17.0]] {
        let result = decode(&[
            ground_first(),
            RelationSpec::Gear {
                id: 35,
                operands: [SECOND, FIRST],
                picks: PICKS,
                values,
                flags: 0x4321,
            },
        ]);
        let records = records(&result);
        assert_eq!(count(&result, "assembly.relation-unread"), 0);
        assert_eq!(records[1]["kind"], "gear");
        assert_eq!(records[1]["ratio_values"], cadmpeg_core::json!(values));
        assert_eq!(
            records[1]["ratio_objects"],
            cadmpeg_core::json!([1035, 1036])
        );
    }
}

#[test]
fn gear_keeps_valid_ratio_when_other_value_is_not_finite() {
    let result = decode(&[
        ground_first(),
        RelationSpec::Gear {
            id: 35,
            operands: [SECOND, FIRST],
            picks: PICKS,
            values: [f64::NAN, 19.0],
            flags: 0,
        },
    ]);
    assert_eq!(count(&result, "assembly.ratio-unread"), 1);
    assert_eq!(
        records(&result)[1]["ratio_values"],
        cadmpeg_core::json!([null, 19.0])
    );
}

#[test]
fn suppressed_placement_relations_keep_their_operands() {
    let cases = [
        (planar(0x3004, 0.012), 40, "planar"),
        (
            RelationSpec::Axial {
                id: 32,
                operands: [SECOND, FIRST],
                picks: PICKS,
                flags: 0x8000_3008,
                offset: 0.0,
            },
            32,
            "axial",
        ),
        (
            RelationSpec::Tangent {
                id: 33,
                operands: [SECOND, FIRST],
                picks: PICKS,
                flags: 0x3000,
                dimension: 51,
            },
            32,
            "tangent",
        ),
        (
            RelationSpec::Angular {
                id: 34,
                operands: [FIRST, SECOND],
                picks: PICKS,
                angle: std::f64::consts::FRAC_PI_4,
                flags: 0x3200,
                dimension: 52,
            },
            42,
            "angular",
        ),
    ];
    for (spec, at, kind) in cases {
        let active = decode(std::slice::from_ref(&spec));
        assert_eq!(records(&active)[0]["suppressed"], false);
        let result = decode(&[RelationSpec::Patched {
            spec: Box::new(spec),
            at,
            bytes: 0x8000_0200_u32.to_le_bytes().to_vec(),
        }]);
        let records = records(&result);
        let record = &records[0];
        assert_eq!(record["kind"], kind);
        assert_eq!(record["suppressed"], true);
        assert_eq!(record["operands"].as_array().unwrap().len(), 2);
        assert_eq!(count(&result, "assembly.relation-unread"), 0);
    }
}

#[test]
fn angular_operand_directions_are_independent() {
    for first in [2_u8, 3] {
        for second in [2_u8, 3] {
            let spec = RelationSpec::Angular {
                id: 34,
                operands: [FIRST, SECOND],
                picks: PICKS,
                angle: std::f64::consts::FRAC_PI_4,
                flags: 0x3100,
                dimension: 52,
            };
            let result = decode(&[RelationSpec::Patched {
                spec: Box::new(RelationSpec::Patched {
                    spec: Box::new(spec),
                    at: 16,
                    bytes: vec![first],
                }),
                at: 29,
                bytes: vec![second],
            }]);
            let records = records(&result);
            let angular = &records[0];
            assert_eq!(angular["operands"][0]["reversed"], first == 3);
            assert_eq!(angular["operands"][1]["reversed"], second == 3);
            assert_eq!(angular["flags"], 0x3100);
            assert_eq!(count(&result, "assembly.relation-unread"), 0);
        }
    }
}

#[test]
fn short_relations_keep_operand_slots_and_control_bytes() {
    for (spec, len, kind) in [
        (planar(0x3002, 0.005), 40, "planar"),
        (
            RelationSpec::Axial {
                id: 31,
                operands: [SECOND, FIRST],
                picks: PICKS,
                flags: 0x3000,
                offset: 0.0,
            },
            32,
            "axial",
        ),
        (
            RelationSpec::Axial {
                id: 31,
                operands: [SECOND, FIRST],
                picks: PICKS,
                flags: 0x3000,
                offset: 0.0,
            },
            52,
            "axial",
        ),
    ] {
        let result = decode(&[
            ground_first(),
            RelationSpec::Short {
                spec: Box::new(RelationSpec::Patched {
                    spec: Box::new(spec),
                    at: 24,
                    bytes: vec![0x5a; len - 24],
                }),
                len,
            },
        ]);
        let rows = records(&result);
        let row = rows.iter().find(|r| r["kind"] == kind).unwrap();
        assert_eq!(row["operands"][0]["reference"], SECOND);
        assert_eq!(row["operands"][1]["reference"], FIRST);
        assert_eq!(row["operands"][0]["pick"], PICKS[0]);
        assert_eq!(row["operands"][1]["pick"], PICKS[1]);
        assert_eq!(
            row["unread_controls"],
            cadmpeg_core::json!("5a".repeat(len - 24))
        );
        assert!(row.get("offset").is_none());
        assert!(row.get("flags").is_none());
        assert_eq!(count(&result, "assembly.old-relation-prefix-assumed"), 1);
    }
}

#[test]
fn old_byte_list_frame() {
    let mut bytes = [0; 24];
    bytes[15] = 3;
    assert_eq!(super::list_frame(&bytes, 19), (Some(23), 5, false));
    assert_eq!(super::list_frame(&bytes, 4), (Some(21), 5, false));
}

#[test]
fn old_word_list_frame() {
    let mut bytes = [0; 24];
    bytes[15] = 1;
    assert_eq!(super::list_frame(&bytes, 16), (Some(24), 8, true));
    assert_eq!(super::list_frame(&bytes, 4), (Some(24), 8, true));
}

#[test]
fn relation_length_mismatches_charge_the_length_for_both_class_spellings() {
    for form in [4_u16, 5, 6, 7, 8, 10, 11] {
        let result = decode(&[RelationSpec::Raw {
            id: 30,
            form,
            bytes: Vec::new(),
        }]);
        assert!(records(&result).is_empty());
        let notes = messages(&result, "assembly.relation-unread");
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("8 bytes"));
    }
}

#[test]
fn old_collection_keeps_entries_and_bounds_truncated_lists() {
    for (declared, expected_unread) in [(2_u32, 0), (3, 1)] {
        let mut body = vec![0; 16];
        body[7] = 1;
        body[8..12].copy_from_slice(&declared.to_le_bytes());
        for (id, control) in [(30_u32, 0_u32), (31, 1)] {
            body.extend_from_slice(&id.to_le_bytes());
            body.extend_from_slice(&control.to_le_bytes());
        }
        let result = decode_list(
            &occurrences(),
            Some(body),
            &[ground_first(), planar(0x3002, 0.005)],
        );
        assert_eq!(records(&result).len(), 2);
        assert_eq!(count(&result, "assembly.old-list-assumed"), 3);
        assert_eq!(count(&result, "assembly.relation-unread"), expected_unread);
        let notes = messages(&result, "assembly.old-list-assumed");
        assert!(notes.iter().any(|note| note.contains("Some(0)")));
        assert!(notes.iter().any(|note| note.contains("Some(1)")));
    }
}

#[test]
fn reference_plane_pick_keeps_the_assembly_frame_reference() {
    let result = decode_with(
        &occurrences(),
        &[
            RelationSpec::Raw {
                id: PICKS[0],
                form: 16,
                bytes: Vec::new(),
            },
            RelationSpec::Planar {
                id: 31,
                operands: [0, FIRST],
                picks: PICKS,
                offset: 0.005,
                flags: 0x3002,
                dimension: 50,
            },
        ],
        &[PICKS[1]],
    );
    let rows = records(&result);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["operands"][0]["reference"], 0);
    assert_eq!(rows[0]["operands"][0]["pick"], PICKS[0]);
    assert!(rows[0]["operands"][0].get("occurrence").is_none());
    assert_eq!(rows[0]["operands"][1]["reference"], FIRST);
    assert_eq!(count(&result, "assembly.ref-plane-pick-assumed"), 1);
}

#[test]
fn axial_parallel_offsets_use_millimetres() {
    for (offset, expected) in [(0.0, 0.0), (0.013, 13.0), (0.027, 27.0)] {
        let result = decode(&[RelationSpec::Axial {
            id: 32,
            operands: [SECOND, FIRST],
            picks: PICKS,
            flags: 0x3000,
            offset,
        }]);
        let records = records(&result);
        let axial = records.iter().find(|r| r["kind"] == "axial").unwrap();
        assert!((axial["offset"].as_f64().unwrap() - expected).abs() <= EPS_VALUE);
        assert_eq!(axial["operands"].as_array().unwrap().len(), 2);
    }
}

#[test]
fn further_relation_operand_slots_keep_order_and_repeats() {
    for (form, len, kind, groups) in [
        (13, 28, "rigid-set", vec![(20, None, 2)]),
        (
            14,
            180,
            "coordinate-system",
            vec![(8, Some(16), 2), (60, Some(68), 2), (124, Some(132), 2)],
        ),
        (15, 52, "centre-plane", vec![(8, Some(24), 4)]),
    ] {
        let mut words = Vec::new();
        let mut expected = Vec::new();
        for (references, picks, count) in groups {
            for slot in 0..count {
                let reference = if slot % 2 == 0 { SECOND } else { FIRST };
                words.push((references + slot * 4, reference));
                let picked = picks.map(|at| {
                    let id = PICKS[1 - slot % 2];
                    words.push((at + slot * 4, id));
                    id
                });
                expected.push((reference, picked));
            }
        }
        let result = decode(&[RelationSpec::OperandSlots {
            id: 30,
            form,
            len,
            words,
        }]);
        let records = records(&result);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["kind"], kind);
        let operands = records[0]["operands"].as_array().unwrap();
        assert_eq!(operands.len(), expected.len());
        for (operand, (reference, picked)) in operands.iter().zip(expected) {
            assert_eq!(operand["reference"], reference);
            if let Some(pick) = picked {
                assert_eq!(operand["pick"], pick);
            } else {
                assert!(operand.get("pick").is_none());
            }
        }
        assert!(count(&result, "assembly.relation-unread") > 0);
    }
}

#[test]
fn further_relation_states_use_the_placement_values() {
    for (form, len, state, words) in [
        (13, 28, 8, vec![(20, SECOND), (24, FIRST)]),
        (
            14,
            180,
            24,
            vec![
                (8, SECOND),
                (12, FIRST),
                (16, PICKS[0]),
                (20, PICKS[1]),
                (60, SECOND),
                (64, FIRST),
                (68, PICKS[0]),
                (72, PICKS[1]),
                (124, SECOND),
                (128, FIRST),
                (132, PICKS[0]),
                (136, PICKS[1]),
            ],
        ),
        (
            15,
            52,
            40,
            vec![
                (8, SECOND),
                (12, SECOND),
                (16, FIRST),
                (20, FIRST),
                (24, PICKS[0]),
                (28, PICKS[1]),
                (32, PICKS[0]),
                (36, PICKS[1]),
            ],
        ),
    ] {
        for (value, suppressed) in [(1, Some(false)), (0x8000_0200, Some(true)), (0x200, None)] {
            let mut words = words.clone();
            words.push((state, value));
            let result = decode(&[RelationSpec::OperandSlots {
                id: 30,
                form,
                len,
                words,
            }]);
            let records = records(&result);
            assert_eq!(records.len(), 1);
            match suppressed {
                Some(suppressed) => assert_eq!(records[0]["suppressed"], suppressed),
                None => assert!(records[0].get("suppressed").is_none()),
            }
            let messages = messages(&result, "assembly.relation-unread");
            assert!(messages.iter().any(|message| message.contains(&format!(
                "the word at offset {state} is read as the relation state"
            ))));
            assert_eq!(
                messages
                    .iter()
                    .any(|message| message.contains("is unknown")),
                suppressed.is_none()
            );
            assert_eq!(
                messages
                    .iter()
                    .any(|message| message.contains("pick slots are associated")),
                form == 14 || form == 15
            );
        }
    }
}

#[test]
fn gear_mode_byte_is_kept_apart_from_the_flags() {
    for mode in [0_u8, 1, 2, 0xff] {
        let result = decode(&[
            ground_first(),
            RelationSpec::Patched {
                spec: Box::new(RelationSpec::Gear {
                    id: 35,
                    operands: [SECOND, FIRST],
                    picks: PICKS,
                    values: [7.0, 11.0],
                    flags: 0x4321,
                }),
                at: 40,
                bytes: vec![mode],
            },
        ]);
        let records = records(&result);
        assert_eq!(count(&result, "assembly.relation-unread"), 0);
        assert_eq!(records[1]["kind"], "gear");
        assert_eq!(records[1]["mode"], mode);
        assert_eq!(records[1]["flags"], 0x4321);
        assert_eq!(records[1]["ratio_values"], cadmpeg_core::json!([7.0, 11.0]));
    }
}

#[test]
fn unknown_collection_form_is_read_as_form_3_with_a_loss() {
    let mut list = relation_list_body(&[30]);
    list[7] = 2;
    let result = decode_list(&occurrences(), Some(list), &[ground_first()]);
    assert_eq!(records(&result).len(), 1);
    assert_eq!(count(&result, "assembly.old-list-assumed"), 1);
}

#[test]
fn point_relation_with_a_zero_reference_is_not_transferred() {
    let result = decode_with(
        &occurrences(),
        &[
            RelationSpec::Raw {
                id: PICKS[0],
                form: 16,
                bytes: Vec::new(),
            },
            RelationSpec::Point {
                id: 31,
                operands: [0, FIRST],
                picks: PICKS,
                selectors: [0, 0],
                flags: 0,
            },
        ],
        &[PICKS[1]],
    );
    assert!(records(&result).is_empty());
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
}

#[test]
fn compact_axial_relation_reads_its_fields_and_tail_values() {
    use crate::layout::assembly_axial_compact as axial;
    for tail in [0_u32, 1, 3] {
        let mut bytes = [0_u8; axial::LEN];
        bytes[axial::OPERAND_FIRST..axial::OPERAND_FIRST + 4]
            .copy_from_slice(&SECOND.to_le_bytes());
        bytes[axial::OPERAND_SECOND..axial::OPERAND_SECOND + 4]
            .copy_from_slice(&FIRST.to_le_bytes());
        bytes[axial::PICK_FIRST..axial::PICK_FIRST + 4].copy_from_slice(&PICKS[0].to_le_bytes());
        bytes[axial::PICK_SECOND..axial::PICK_SECOND + 4].copy_from_slice(&PICKS[1].to_le_bytes());
        bytes[axial::ONE..axial::ONE + 4].copy_from_slice(&1_u32.to_le_bytes());
        bytes[axial::FLAGS..axial::FLAGS + 4].copy_from_slice(&0x8000_3000_u32.to_le_bytes());
        bytes[axial::OFFSET..axial::OFFSET + 8].copy_from_slice(&0.012_f64.to_le_bytes());
        bytes[axial::TAIL..axial::TAIL + 4].copy_from_slice(&tail.to_le_bytes());
        let result = decode(&[
            ground_first(),
            RelationSpec::Raw {
                id: 32,
                form: 6,
                bytes: bytes[8..].to_vec(),
            },
        ]);
        let records = records(&result);
        let axial_rec = records.iter().find(|r| r["kind"] == "axial").unwrap();
        assert_eq!(axial_rec["flags"], 0x8000_3000_u32);
        assert_eq!(axial_rec["suppressed"], false);
        assert!((axial_rec["offset"].as_f64().unwrap() - 12.0).abs() <= EPS_VALUE);
        assert_eq!(count(&result, "assembly.relation-unread"), 0);
    }
}

#[test]
fn compact_axial_relation_notes_an_unexpected_tail_value() {
    use crate::layout::assembly_axial_compact as axial;
    let mut bytes = [0_u8; axial::LEN];
    bytes[axial::OPERAND_FIRST..axial::OPERAND_FIRST + 4].copy_from_slice(&SECOND.to_le_bytes());
    bytes[axial::OPERAND_SECOND..axial::OPERAND_SECOND + 4].copy_from_slice(&FIRST.to_le_bytes());
    bytes[axial::PICK_FIRST..axial::PICK_FIRST + 4].copy_from_slice(&PICKS[0].to_le_bytes());
    bytes[axial::PICK_SECOND..axial::PICK_SECOND + 4].copy_from_slice(&PICKS[1].to_le_bytes());
    bytes[axial::ONE..axial::ONE + 4].copy_from_slice(&1_u32.to_le_bytes());
    bytes[axial::FLAGS..axial::FLAGS + 4].copy_from_slice(&0x3000_u32.to_le_bytes());
    bytes[axial::TAIL..axial::TAIL + 4].copy_from_slice(&2_u32.to_le_bytes());
    let result = decode(&[
        ground_first(),
        RelationSpec::Raw {
            id: 32,
            form: 6,
            bytes: bytes[8..].to_vec(),
        },
    ]);
    assert!(records(&result).iter().any(|r| r["kind"] == "axial"));
    let notes = messages(&result, "assembly.relation-unread");
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("offset 52") && notes[0].contains("0x2"));
}

fn axis_pick_bytes(high_word: u16, tag: u8, point: [f64; 3], direction: [f64; 3]) -> Vec<u8> {
    use crate::layout::assembly_axis_pick as axis;
    let mut bytes = [0_u8; axis::LEN];
    bytes[axis::MARKER..axis::MARKER + 2].copy_from_slice(&axis::MARKER_VALUE.to_le_bytes());
    bytes[axis::MARKER + 2..axis::MARKER + 4].copy_from_slice(&high_word.to_le_bytes());
    bytes[axis::TAG] = tag;
    for (at, values) in [(axis::POINT, point), (axis::DIRECTION, direction)] {
        for (index, value) in values.into_iter().enumerate() {
            bytes[at + index * 8..at + (index + 1) * 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes.to_vec()
}

#[test]
fn plane_pick_matches_low_marker_with_varying_high_bytes() {
    let mut bytes = crate::test_support::plane_pick_bytes([0.01, 0.0, 0.0], [1.0, 0.0, 0.0]);
    bytes[10..12].copy_from_slice(&0x5102_u16.to_le_bytes());
    let plane = super::plane_pick(&bytes).unwrap();
    assert!((plane.point[0] - 10.0).abs() <= EPS_VALUE);
    assert_eq!(plane.normal, [1.0, 0.0, 0.0]);
}

fn decode_with_picks(
    occurrences: &[OccurrenceSpec],
    listed: &[u32],
    objects: &[RelationSpec],
) -> DecodeResult {
    crate::test_support::decode(assembly_document_with_relations(
        occurrences,
        &sites(),
        listed,
        objects,
        &[],
    ))
}

#[test]
fn verified_planar_and_axial_relations_emit_typed_joints() {
    let mut occ = occurrences();
    occ[1].translation = [0.01, 0.0, 0.0];
    let p_first = RelationSpec::Raw {
        id: PICKS[0],
        form: 9,
        bytes: crate::test_support::plane_pick_bytes([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0])[8..]
            .to_vec(),
    };
    let p_second = RelationSpec::Raw {
        id: PICKS[1],
        form: 9,
        bytes: crate::test_support::plane_pick_bytes([0.01, 0.0, 0.0], [1.0, 0.0, 0.0])[8..]
            .to_vec(),
    };
    let result = decode_with_picks(
        &occ,
        &[30, 31],
        &[ground_first(), planar(0x3002, 0.0), p_first, p_second],
    );
    let found_joints = joints(&result);
    assert_eq!(found_joints.len(), 1);
    let coincident = found_joints[0];
    assert_eq!(coincident.kind, JointKind::Coincident { offset: None });
    assert_eq!(
        coincident.alignment,
        Some(cadmpeg_ir::design::ops::shared::Alignment::Opposed)
    );
    assert!(matches!(coincident.connectors[0], JointConnector::Plane(_)));
    assert_eq!(count(&result, "assembly.relation-not-typed"), 0);
    assert_eq!(records(&result).len(), 2);
    // The relation list is a set of relations, and state 1 is active.
    let design = &result.ir().design;
    let [Container::Unordered { kind, members, .. }] = design.containers.as_slice() else {
        panic!("one unordered container: {:?}", design.containers);
    };
    assert_eq!(*kind, UnorderedKind::Group);
    let members = members.iter().collect::<Vec<_>>();
    let [Member::Feature(member)] = members.as_slice() else {
        panic!("one member: {members:?}");
    };
    let feature = design.features.iter().find(|feature| feature.id == *member);
    assert_eq!(
        feature.and_then(|feature| feature.suppressed.clone()),
        Some(Dimension::Literal(false))
    );

    // Axis pick tags 3 and 23 emit a Concentric joint when collinear.
    let a_first = RelationSpec::Raw {
        id: PICKS[0],
        form: 9,
        bytes: axis_pick_bytes(0x4E28, 3, [0.0, 0.005, 0.0], [1.0, 0.0, 0.0])[8..].to_vec(),
    };
    let a_second = RelationSpec::Raw {
        id: PICKS[1],
        form: 9,
        bytes: axis_pick_bytes(0x5109, 23, [0.02, 0.005, 0.0], [-1.0, 0.0, 0.0])[8..].to_vec(),
    };
    let mut axial_bytes = [0_u8; 56];
    axial_bytes[8..12].copy_from_slice(&SECOND.to_le_bytes());
    axial_bytes[12..16].copy_from_slice(&FIRST.to_le_bytes());
    axial_bytes[16..20].copy_from_slice(&PICKS[0].to_le_bytes());
    axial_bytes[20..24].copy_from_slice(&PICKS[1].to_le_bytes());
    axial_bytes[32..36].copy_from_slice(&1_u32.to_le_bytes());
    axial_bytes[36..40].copy_from_slice(&0x8000_3000_u32.to_le_bytes());
    axial_bytes[52..56].copy_from_slice(&1_u32.to_le_bytes());
    let axial_res = decode_with_picks(
        &occ,
        &[30, 32],
        &[
            ground_first(),
            RelationSpec::Raw {
                id: 32,
                form: 6,
                bytes: axial_bytes[8..].to_vec(),
            },
            a_first,
            a_second,
        ],
    );
    let axial_joints = joints(&axial_res);
    assert_eq!(axial_joints.len(), 1);
    let concentric = axial_joints[0];
    assert_eq!(concentric.kind, JointKind::Concentric);
    assert_eq!(concentric.alignment, None);
    assert!(matches!(concentric.connectors[0], JointConnector::Axis(_)));
    assert_eq!(count(&axial_res, "assembly.relation-not-typed"), 0);
}

/// §9.6: the picks of a planar relation state directions. Two stored normals
/// whose length is `1.00008` have the angle of the unit normals.
#[test]
fn a_planar_relation_compares_the_angle_of_its_normals_and_not_their_length() {
    let decode_tilted = |tilt: f64| {
        let normal = [1.000_08 * tilt.cos(), 1.000_08 * tilt.sin(), 0.0];
        let pick = |id, point, normal| RelationSpec::Raw {
            id,
            form: 9,
            bytes: crate::test_support::plane_pick_bytes(point, normal)[8..].to_vec(),
        };
        decode_with_picks(
            &occurrences(),
            &[30, 31],
            &[
                ground_first(),
                planar(0x3002, 0.0),
                pick(PICKS[0], [0.0; 3], [-1.000_08, 0.0, 0.0]),
                pick(PICKS[1], [0.01, 0.0, 0.0], normal),
            ],
        )
    };
    let parallel = decode_tilted(0.0);
    let found = joints(&parallel);
    let [joint] = found.as_slice() else {
        panic!("one joint: {found:?}");
    };
    let x_axes = joint.connectors.each_ref().map(|connector| {
        let JointConnector::Plane(plane) = connector else {
            panic!("a plane connector: {connector:?}");
        };
        let x_axis = *plane.resolved.as_ref().unwrap().x_axis.as_raw();
        [x_axis.x, x_axis.y, x_axis.z]
    });
    assert_eq!(x_axes, [[0.0, 0.0, -1.0], [0.0, 0.0, 1.0]]);

    let tilted = decode_tilted(1.0_f64.to_radians());
    assert!(joints(&tilted).is_empty());
    let notes = messages(&tilted, "assembly.relation-not-typed");
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].contains("plane normal sense mismatch"),
        "{notes:?}"
    );
}

#[test]
fn unverified_planar_or_offset_relation_remains_native_only() {
    let mut occ = occurrences();
    occ[1].translation = [0.025, 0.0, 0.0];
    let p_first = RelationSpec::Raw {
        id: PICKS[0],
        form: 9,
        bytes: crate::test_support::plane_pick_bytes([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0])[8..]
            .to_vec(),
    };
    let p_second = RelationSpec::Raw {
        id: PICKS[1],
        form: 9,
        bytes: crate::test_support::plane_pick_bytes([0.01, 0.0, 0.0], [1.0, 0.0, 0.0])[8..]
            .to_vec(),
    };
    // Gap of 15 mm contradicts zero offset.
    let mismatch = decode_with_picks(
        &occ,
        &[30, 31],
        &[ground_first(), planar(0x3002, 0.0), p_first, p_second],
    );
    assert!(joints(&mismatch).is_empty());
    let notes = messages(&mismatch, "assembly.relation-not-typed");
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].contains("failed geometric verification (non-coplanar planes)"),
        "{notes:?}"
    );

    // Suppressed planar relation emits no joint and states it is suppressed.
    let suppressed = decode_with_picks(
        &occ,
        &[30, 31],
        &[
            ground_first(),
            RelationSpec::Patched {
                spec: Box::new(planar(0x3002, 0.0)),
                at: 40,
                bytes: 0x8000_0200_u32.to_le_bytes().to_vec(),
            },
            RelationSpec::Raw {
                id: PICKS[0],
                form: 9,
                bytes: crate::test_support::plane_pick_bytes([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0])
                    [8..]
                    .to_vec(),
            },
            RelationSpec::Raw {
                id: PICKS[1],
                form: 9,
                bytes: crate::test_support::plane_pick_bytes([0.01, 0.0, 0.0], [1.0, 0.0, 0.0])
                    [8..]
                    .to_vec(),
            },
        ],
    );
    assert!(joints(&suppressed).is_empty());
    let notes = messages(&suppressed, "assembly.relation-not-typed");
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("1 suppressed"), "{notes:?}");

    // Non-collinear axial relation emits no joint and names the failed check.
    let mut axial_bytes = [0_u8; 56];
    axial_bytes[8..12].copy_from_slice(&SECOND.to_le_bytes());
    axial_bytes[12..16].copy_from_slice(&FIRST.to_le_bytes());
    axial_bytes[16..20].copy_from_slice(&PICKS[0].to_le_bytes());
    axial_bytes[20..24].copy_from_slice(&PICKS[1].to_le_bytes());
    axial_bytes[32..36].copy_from_slice(&1_u32.to_le_bytes());
    axial_bytes[36..40].copy_from_slice(&0x8000_3000_u32.to_le_bytes());
    axial_bytes[52..56].copy_from_slice(&1_u32.to_le_bytes());
    let non_collinear = decode_with_picks(
        &occ,
        &[30, 32],
        &[
            ground_first(),
            RelationSpec::Raw {
                id: 32,
                form: 6,
                bytes: axial_bytes[8..].to_vec(),
            },
            RelationSpec::Raw {
                id: PICKS[0],
                form: 9,
                bytes: axis_pick_bytes(0x4E28, 3, [0.0, 0.005, 0.0], [1.0, 0.0, 0.0])[8..].to_vec(),
            },
            RelationSpec::Raw {
                id: PICKS[1],
                form: 9,
                bytes: axis_pick_bytes(0x5109, 23, [0.0, 0.025, 0.0], [1.0, 0.0, 0.0])[8..]
                    .to_vec(),
            },
        ],
    );
    assert!(joints(&non_collinear).is_empty());
    let notes = messages(&non_collinear, "assembly.relation-not-typed");
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].contains("failed geometric verification (non-collinear axes)"),
        "{notes:?}"
    );

    // Non-zero offset stays native-only and states non-zero offset.
    let mut occ_off = occurrences();
    occ_off[1].translation = [0.01, 0.0, 0.0];
    let p_first = RelationSpec::Raw {
        id: PICKS[0],
        form: 9,
        bytes: crate::test_support::plane_pick_bytes([0.005, 0.0, 0.0], [-1.0, 0.0, 0.0])[8..]
            .to_vec(),
    };
    let p_second = RelationSpec::Raw {
        id: PICKS[1],
        form: 9,
        bytes: crate::test_support::plane_pick_bytes([0.01, 0.0, 0.0], [1.0, 0.0, 0.0])[8..]
            .to_vec(),
    };
    let offset_res = decode_with_picks(
        &occ_off,
        &[30, 31],
        &[ground_first(), planar(0x3002, 0.005), p_first, p_second],
    );
    assert!(joints(&offset_res).is_empty());
    let notes = messages(&offset_res, "assembly.relation-not-typed");
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("1 with non-zero offset"), "{notes:?}");
}
