// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

mod angular_three_picks;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Alignment, Joint, JointConnector, JointKind};
use cadmpeg_ir::design::refs::Member;
use serde_json::Value;

use crate::test_support::messages;
use crate::test_support::{
    assembly_document_with_list, assembly_document_with_relations, relation_list_body,
    OccurrenceSpec, RelationSpec, SiteSpec,
};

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

const EPS_VALUE: f64 = 1e-9;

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
fn a_relation_listed_twice_is_transferred_once() {
    let relations = [ground_first()];
    let bytes =
        assembly_document_with_relations(&occurrences(), &sites(), &[30, 30], &relations, &PICKS);
    let result = crate::test_support::decode(bytes);
    assert_eq!(count(&result, "assembly.relation-unread"), 1);
    assert_eq!(records(&result).len(), 1);
}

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

fn placed_at(result: &DecodeResult) -> Option<[f64; 3]> {
    let transform = result.ir().model.occurrences[0].transform?;
    Some(transform.affine_rows().map(|row| row[3]))
}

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

fn point_relation(len: usize, state: u32) -> RelationSpec {
    let mut bytes = Vec::new();
    for (operand, picked, selector) in [(FIRST, PICKS[0], 1_u8), (SECOND, PICKS[1], 2)] {
        bytes.extend(operand.to_le_bytes());
        bytes.extend(picked.to_le_bytes());
        bytes.push(selector);
    }
    bytes.extend(state.to_le_bytes());
    bytes.extend(0x3040_u32.to_le_bytes());
    bytes.resize(len - 8, 0);
    RelationSpec::Raw {
        id: 35,
        form: 10,
        bytes,
    }
}

#[test]
fn both_lengths_of_a_point_relation_state_operands_state_and_flags() {
    for len in [34, 62] {
        for (state, suppressed) in [
            (1, Some(false)),
            (0x8000_0200, Some(true)),
            (0x8000_0002, None),
        ] {
            let result = decode(&[point_relation(len, state)]);
            let records = records(&result);
            let [record] = records.as_slice() else {
                panic!("one relation record of length {len}")
            };
            assert_eq!(record["kind"], "point");
            assert_eq!(record["operands"][0]["reference"], FIRST);
            assert_eq!(record["operands"][0]["pick"], PICKS[0]);
            assert_eq!(record["operands"][1]["reference"], SECOND);
            assert_eq!(record["operands"][1]["pick"], PICKS[1]);
            assert_eq!(record["selectors"], cadmpeg_core::json!([1, 2]));
            assert_eq!(record["flags"], 0x3040);
            assert_eq!(record["range"], false);
            assert_eq!(
                record.get("suppressed").and_then(Value::as_bool),
                suppressed
            );
            let range_note = 1;
            let state_note = usize::from(suppressed.is_none());
            assert_eq!(
                count(&result, "assembly.relation-unread"),
                range_note + state_note
            );
        }
    }
}

#[test]
fn a_point_relation_of_another_length_is_not_transferred() {
    for len in [33, 35, 61, 63] {
        let result = decode(&[point_relation(len, 1)]);
        assert!(records(&result).is_empty());
        assert_eq!(count(&result, "assembly.relation-unread"), 1);
    }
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
fn unknown_collection_form_is_read_as_form_3_with_a_loss() {
    let mut list = relation_list_body(&[30]);
    list[7] = 2;
    let result = decode_list(&occurrences(), Some(list), &[ground_first()]);
    assert_eq!(records(&result).len(), 1);
    assert_eq!(count(&result, "assembly.old-list-assumed"), 1);
}

#[test]
fn a_relation_entry_can_store_a_flag_or_a_name() {
    let mut list = relation_list_body(&[]);
    list[8] = 3;
    list.push(0b001);
    list.extend_from_slice(&30_u32.to_le_bytes());
    list.extend_from_slice(&31_u32.to_le_bytes());
    list.extend_from_slice(b"\x0cR1\0");
    list.extend_from_slice(&32_u32.to_le_bytes());
    list.push(0);
    let relation = |id| RelationSpec::Ground {
        id,
        reference: FIRST,
        rotation: IDENTITY,
        translation: [0.0; 3],
    };
    let relations = [relation(30), relation(31), relation(32)];
    let result = decode_list(&occurrences(), Some(list), &relations);
    let objects: Vec<_> = records(&result)
        .iter()
        .map(|record| record["object"].as_u64())
        .collect();
    assert_eq!(objects, [Some(30), Some(31), Some(32)]);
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
fn fixed_offset_planar_relations_emit_typed_coincident_joints_and_refuse_free_or_mismatched() {
    let pick = |id, point, normal| RelationSpec::Raw {
        id,
        form: 9,
        bytes: crate::test_support::plane_pick_bytes(point, normal)[8..].to_vec(),
    };
    // SECOND is at x=0.01 (10 mm), FIRST is at x=0.
    // First pick on SECOND at (0,0,0) -> world x=10, normal (-1,0,0).
    // Second pick on FIRST at (0.004,0,0) -> world x=4, normal (1,0,0).
    // Signed distance (p2 - p1) . n1 = (4 - 10) * (-1) = +6 mm.
    let opposed_ok = decode_with_picks(
        &occurrences(),
        &[30, 31],
        &[
            ground_first(),
            planar(0x3002, 0.006),
            pick(PICKS[0], [0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            pick(PICKS[1], [0.004, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ],
    );
    let found = joints(&opposed_ok);
    assert_eq!(found.len(), 1);
    let JointKind::Coincident {
        offset: Some(Dimension::Literal(length)),
    } = &found[0].kind
    else {
        panic!("expected offset coincident joint: {:?}", found[0].kind);
    };
    assert!((length.get() - 6.0).abs() <= EPS_VALUE);
    assert_eq!(count(&opposed_ok, "assembly.relation-not-typed"), 0);

    // Aligned negative offset: first pick world x=10, n=(1,0,0); second pick world x=4, n=(1,0,0) -> -6 mm.
    let aligned_neg = decode_with_picks(
        &occurrences(),
        &[30, 31],
        &[
            ground_first(),
            planar(0x3000, -0.006),
            pick(PICKS[0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            pick(PICKS[1], [0.004, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ],
    );
    let found_neg = joints(&aligned_neg);
    assert_eq!(found_neg.len(), 1);
    let JointKind::Coincident {
        offset: Some(Dimension::Literal(length)),
    } = &found_neg[0].kind
    else {
        panic!("expected negative offset joint: {:?}", found_neg[0].kind);
    };
    assert!((length.get() + 6.0).abs() <= EPS_VALUE);
    assert_eq!(count(&aligned_neg, "assembly.relation-not-typed"), 0);

    // Free-offset flag bit 0x4 emits a Parallel joint with matching alignment.
    let free_off = decode_with_picks(
        &occurrences(),
        &[30, 31],
        &[
            ground_first(),
            planar(0x3006, 0.002),
            pick(PICKS[0], [0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            pick(PICKS[1], [0.004, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ],
    );
    let found_free = joints(&free_off);
    assert_eq!(found_free.len(), 1);
    assert_eq!(found_free[0].kind, JointKind::Parallel);
    assert_eq!(found_free[0].alignment, Some(Alignment::Opposed));
    assert_eq!(count(&free_off, "assembly.relation-not-typed"), 0);

    // Free-offset flag with mismatched normal sense fails verification and stays native.
    let free_bad_sense = decode_with_picks(
        &occurrences(),
        &[30, 31],
        &[
            ground_first(),
            planar(0x3004, 0.006),
            pick(PICKS[0], [0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            pick(PICKS[1], [0.004, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ],
    );
    assert!(joints(&free_bad_sense).is_empty());
    assert_eq!(count(&free_bad_sense, "assembly.relation-not-typed"), 1);

    // Wrong stored offset fails verification and stays native.
    let wrong_off = decode_with_picks(
        &occurrences(),
        &[30, 31],
        &[
            ground_first(),
            planar(0x3002, 0.002),
            pick(PICKS[0], [0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            pick(PICKS[1], [0.004, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ],
    );
    assert!(joints(&wrong_off).is_empty());
    assert_eq!(count(&wrong_off, "assembly.relation-not-typed"), 1);
}

fn asm_ref_plane_body(name: &str, point: [f64; 3], normal: [f64; 3], x_axis: [f64; 3]) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut body = Vec::new();
    body.extend_from_slice(&0x4101_u32.to_le_bytes());
    body.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for u in units {
        body.extend_from_slice(&u.to_le_bytes());
    }
    body.extend_from_slice(&[0x01, 0x19, 0x00, 0x07, 0x00, 0x00, 0x00, 0x0E]);
    for v in point.into_iter().chain(normal).chain(x_axis) {
        body.extend_from_slice(&v.to_le_bytes());
    }
    body.extend_from_slice(&[0_u8; 32]);
    body
}

#[test]
fn jasm_ref_plane_planar_relation_emits_typed_joint_and_refuses_bad_header() {
    let pick = |id, point, normal| RelationSpec::Raw {
        id,
        form: 9,
        bytes: crate::test_support::plane_pick_bytes(point, normal)[8..].to_vec(),
    };
    let ref_plane = RelationSpec::Raw {
        id: PICKS[1],
        form: 16,
        bytes: asm_ref_plane_body(
            "Front (xz)",
            [0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
        ),
    };
    let ok = decode_with_picks(
        &occurrences(),
        &[30, 31],
        &[
            ground_first(),
            RelationSpec::Planar {
                id: 31,
                operands: [FIRST, 0],
                picks: PICKS,
                offset: 0.0,
                flags: 0x3000,
                dimension: 50,
            },
            pick(PICKS[0], [0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
            ref_plane,
        ],
    );
    assert_eq!(count(&ok, "assembly.ref-plane-pick-assumed"), 0);
    assert_eq!(count(&ok, "assembly.relation-not-typed"), 0);
    let found = joints(&ok);
    assert_eq!(found.len(), 1);
    assert!(matches!(
        found[0].kind,
        JointKind::Coincident { offset: None }
    ));
    let JointConnector::Plane(ref p2) = found[0].connectors[1] else {
        panic!("expected plane connector");
    };
    assert_eq!(
        p2.after,
        vec![cadmpeg_ir::design::construction::PostStep::Flip(
            Dimension::Literal(true)
        )]
    );
    let report = cadmpeg_check::validate::validate_neutral(ok.ir()).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|f| f.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );

    // Corrupted header falls back to ref-plane-pick-assumed and native-only.
    let mut bad_bytes = asm_ref_plane_body(
        "Front (xz)",
        [0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
        [1.0, 0.0, 0.0],
    );
    bad_bytes[0] = 0xFF;
    let bad = decode_with_picks(
        &occurrences(),
        &[30, 31],
        &[
            ground_first(),
            RelationSpec::Planar {
                id: 31,
                operands: [FIRST, 0],
                picks: PICKS,
                offset: 0.0,
                flags: 0x3000,
                dimension: 50,
            },
            pick(PICKS[0], [0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
            RelationSpec::Raw {
                id: PICKS[1],
                form: 16,
                bytes: bad_bytes,
            },
        ],
    );
    assert_eq!(count(&bad, "assembly.ref-plane-pick-assumed"), 1);
    assert_eq!(count(&bad, "assembly.relation-not-typed"), 1);
    assert!(joints(&bad).is_empty());
}

#[test]
fn parallel_offset_axial_relation_emits_distance_joint_and_refuses_mismatched_or_negative() {
    let axis = |id| RelationSpec::Raw {
        id,
        form: 9,
        bytes: axis_pick_bytes(0, 3, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0])[8..].to_vec(),
    };
    // FIRST at (0,0,0), SECOND at (10 mm, 0, 0): parallel Z axes separated by 10 mm.
    let ok = decode_with_picks(
        &occurrences(),
        &[30, 32],
        &[
            ground_first(),
            RelationSpec::Axial {
                id: 32,
                operands: [SECOND, FIRST],
                picks: PICKS,
                flags: 0x8020_3000,
                offset: 0.01,
            },
            axis(PICKS[0]),
            axis(PICKS[1]),
        ],
    );
    assert_eq!(count(&ok, "assembly.relation-not-typed"), 0);
    let found = joints(&ok);
    assert_eq!(found.len(), 1);
    let JointKind::Distance {
        distance: Some(Dimension::Literal(dist)),
        limits: None,
    } = &found[0].kind
    else {
        panic!("expected Distance joint: {:?}", found[0].kind);
    };
    assert!((dist.get() - 10.0).abs() <= EPS_VALUE);
    let report = cadmpeg_check::validate::validate_neutral(ok.ir()).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|f| f.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );

    // Wrong offset and negative offset stay native.
    for bad_offset in [0.025, -0.01] {
        let bad = decode_with_picks(
            &occurrences(),
            &[30, 32],
            &[
                ground_first(),
                RelationSpec::Axial {
                    id: 32,
                    operands: [SECOND, FIRST],
                    picks: PICKS,
                    flags: 0x8020_3000,
                    offset: bad_offset,
                },
                axis(PICKS[0]),
                axis(PICKS[1]),
            ],
        );
        assert!(joints(&bad).is_empty());
        assert_eq!(count(&bad, "assembly.relation-not-typed"), 1);
    }
}

fn cylinder_pick_bytes(point: [f64; 3], axis: [f64; 3], radius_vec: [f64; 3], tag: u8) -> Vec<u8> {
    use crate::layout::assembly_axis_pick as ap;
    let mut bytes = [0_u8; 96];
    bytes[ap::MARKER..ap::MARKER + 2].copy_from_slice(&ap::MARKER_VALUE.to_le_bytes());
    bytes[ap::TAG] = tag;
    for (at, values) in [(ap::POINT, point), (ap::DIRECTION, axis), (71, radius_vec)] {
        for (index, value) in values.into_iter().enumerate() {
            bytes[at + index * 8..at + (index + 1) * 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes[8..].to_vec()
}

fn tangent_bytes(
    operands: [u32; 2],
    picks: [u32; 2],
    offset_m: f64,
    state: u32,
    flags: u32,
    dimension: u32,
) -> Vec<u8> {
    let mut raw = [0_u8; 60];
    raw[8..12].copy_from_slice(&operands[0].to_le_bytes());
    raw[12..16].copy_from_slice(&operands[1].to_le_bytes());
    raw[16..20].copy_from_slice(&picks[0].to_le_bytes());
    raw[20..24].copy_from_slice(&picks[1].to_le_bytes());
    raw[24..32].copy_from_slice(&offset_m.to_le_bytes());
    raw[32..36].copy_from_slice(&state.to_le_bytes());
    raw[36..40].copy_from_slice(&flags.to_le_bytes());
    raw[40..44].copy_from_slice(&dimension.to_le_bytes());
    raw[52..56].copy_from_slice(&4_u32.to_le_bytes());
    raw[8..].to_vec()
}

#[test]
fn cylinder_tangent_relation_emits_typed_joint_and_rejects_invalid_cases() {
    use cadmpeg_ir::design::ops::shared::TangentContact;

    // FIRST at (0,0,0), SECOND at (10 mm, 0, 0).
    // External tangent: r1 = 4 mm, r2 = 6 mm => |r1 + r2| = 10 mm.
    let ext = decode_with_picks(
        &occurrences(),
        &[30, 33],
        &[
            ground_first(),
            RelationSpec::Raw {
                id: 33,
                form: 7,
                bytes: tangent_bytes([FIRST, SECOND], PICKS, 0.0, 1, 0x3002, 51),
            },
            RelationSpec::Raw {
                id: PICKS[0],
                form: 9,
                bytes: cylinder_pick_bytes([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.004, 0.0, 0.0], 23),
            },
            RelationSpec::Raw {
                id: PICKS[1],
                form: 9,
                bytes: cylinder_pick_bytes([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.006, 0.0, 0.0], 23),
            },
        ],
    );
    assert_eq!(count(&ext, "assembly.relation-not-typed"), 0);
    let found = joints(&ext);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].kind,
        JointKind::Tangent {
            contact: Some(TangentContact::Outside)
        }
    );
    assert!(matches!(found[0].connectors[0], JointConnector::Entity(_)));
    assert!(matches!(found[0].connectors[1], JointConnector::Entity(_)));
    let report = cadmpeg_check::validate::validate_neutral(ext.ir()).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|f| f.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );

    // Internal tangent: r1 = 14 mm, r2 = 4 mm => |r1 - r2| = 10 mm.
    let inner = decode_with_picks(
        &occurrences(),
        &[30, 33],
        &[
            ground_first(),
            RelationSpec::Raw {
                id: 33,
                form: 7,
                bytes: tangent_bytes([FIRST, SECOND], PICKS, 0.0, 1, 0x3002, 51),
            },
            RelationSpec::Raw {
                id: PICKS[0],
                form: 9,
                bytes: cylinder_pick_bytes([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.014, 0.0, 0.0], 23),
            },
            RelationSpec::Raw {
                id: PICKS[1],
                form: 9,
                bytes: cylinder_pick_bytes(
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, -1.0],
                    [0.004, 0.0, 0.0],
                    23,
                ),
            },
        ],
    );
    assert_eq!(count(&inner, "assembly.relation-not-typed"), 0);
    assert_eq!(
        joints(&inner)[0].kind,
        JointKind::Tangent {
            contact: Some(TangentContact::Inside)
        }
    );

    // Non-zero offset, suppressed, non-tangent radii, and non-perpendicular radius vector stay native.
    let cases = [
        (0.005, 1, [0.004, 0.0, 0.0], [0.006, 0.0, 0.0]),
        (0.0, 0x8000_0200, [0.004, 0.0, 0.0], [0.006, 0.0, 0.0]),
        (0.0, 1, [0.004, 0.0, 0.0], [0.004, 0.0, 0.0]),
        (0.0, 1, [0.004, 0.0, 0.004], [0.006, 0.0, 0.0]),
    ];
    for (offset, state, rv1, rv2) in cases {
        let bad = decode_with_picks(
            &occurrences(),
            &[30, 33],
            &[
                ground_first(),
                RelationSpec::Raw {
                    id: 33,
                    form: 7,
                    bytes: tangent_bytes([FIRST, SECOND], PICKS, offset, state, 0x3002, 51),
                },
                RelationSpec::Raw {
                    id: PICKS[0],
                    form: 9,
                    bytes: cylinder_pick_bytes([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], rv1, 23),
                },
                RelationSpec::Raw {
                    id: PICKS[1],
                    form: 9,
                    bytes: cylinder_pick_bytes([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], rv2, 23),
                },
            ],
        );
        assert!(joints(&bad).is_empty());
        assert_eq!(count(&bad, "assembly.relation-not-typed"), 1);
    }
}
