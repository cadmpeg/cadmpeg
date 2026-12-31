// SPDX-License-Identifier: Apache-2.0

use super::{decode, decode_with, ground_first, occurrences, records, FIRST, PICKS, SECOND};
use crate::loss::SolidEdgeLossCode;
use crate::test_support::RelationSpec;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde_json::{Map, Value};

const THIRD_PICK: u32 = 47;
const EPS_ANGLE: f64 = 1e-12;

fn loss_count(result: &DecodeResult, code: SolidEdgeLossCode) -> usize {
    super::count(result, code.note("").code.local_code())
}

fn three_picks(dimension: Option<u32>) -> RelationSpec {
    RelationSpec::angular_three_picks(
        34,
        [FIRST, SECOND],
        [PICKS[0], PICKS[1], THIRD_PICK],
        0.5,
        0x3700,
        dimension,
    )
}

fn angular_record(result: &DecodeResult) -> Map<String, Value> {
    let mut angular = records(result)
        .into_iter()
        .filter(|r| r["kind"] == "angular");
    let record = angular.next().unwrap();
    assert!(angular.next().is_none());
    record
}

fn assert_fields(result: &DecodeResult, dimension: Option<u32>, suppressed: Option<bool>) {
    let angular = angular_record(result);
    assert!((angular["angle"].as_f64().unwrap() - 0.5).abs() <= EPS_ANGLE);
    assert_eq!(angular["flags"], 0x3700);
    assert_eq!(angular.contains_key("dimension"), dimension.is_some());
    assert_eq!(
        angular.get("dimension").and_then(Value::as_u64),
        dimension.map(u64::from)
    );
    assert_eq!(
        angular.get("suppressed").and_then(Value::as_bool),
        suppressed
    );
    let operands = angular["operands"].as_array().unwrap();
    assert_eq!(operands.len(), 2);
    for (operand, (reference, pick)) in operands.iter().zip([(FIRST, PICKS[0]), (SECOND, PICKS[1])])
    {
        assert_eq!(operand["reference"], reference);
        assert_eq!(operand["pick"], pick);
        assert_eq!(
            operand["occurrence"],
            crate::assembly::occurrence_id(reference).as_str()
        );
        assert!(operand.get("reversed").is_none());
    }
    assert_eq!(
        loss_count(result, SolidEdgeLossCode::AssemblyAngularThirdPickAssumed),
        1
    );
    assert_eq!(
        loss_count(result, SolidEdgeLossCode::AssemblyOldRelationPrefixAssumed),
        0
    );
    assert_eq!(
        loss_count(result, SolidEdgeLossCode::AssemblyRelationNotTyped),
        1
    );
    assert!(result.ir().design.features.is_empty());
}

fn controls(record: &Map<String, Value>) -> NativeBytes {
    cadmpeg_core::serde_erase::json::from_value(record["unread_controls"].clone()).unwrap()
}

#[test]
fn both_three_pick_lengths_keep_operands_angle_and_optional_dimension() {
    for dimension in [None, Some(63)] {
        let result = decode(&[ground_first(), three_picks(dimension)]);
        assert_fields(&result, dimension, Some(false));
        assert_eq!(
            loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
            0
        );
        let kept = controls(&angular_record(&result));
        assert_eq!(
            &*kept,
            &[2, 0, 0, 0, 0, 21, 0, 0, 0, 41, 0, 0, 0, 0x12, 47, 0, 0, 0]
        );
    }
}

#[test]
fn three_pick_controls_and_unknown_states_add_notes_without_dropping_fields() {
    for dimension in [None, Some(63)] {
        for (at, bytes, suppressed, notes) in [
            (16, vec![0x73], Some(false), 1),
            (16, vec![3], Some(false), 1),
            (29, vec![2], Some(false), 1),
            (17, 9_u32.to_le_bytes().to_vec(), Some(false), 1),
            (29, vec![0x74], Some(false), 1),
            (42, 0x8000_0200_u32.to_le_bytes().to_vec(), Some(true), 0),
            (42, 19_u32.to_le_bytes().to_vec(), None, 1),
        ] {
            let result = decode(&[
                ground_first(),
                RelationSpec::Patched {
                    spec: Box::new(three_picks(dimension)),
                    at,
                    bytes: bytes.clone(),
                },
            ]);
            assert_fields(&result, dimension, suppressed);
            assert_eq!(
                loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
                notes
            );
            if at < 34 {
                let kept = controls(&angular_record(&result));
                assert_eq!(&kept[at - 16..at - 16 + bytes.len()], bytes.as_slice());
            }
        }
    }
}

#[test]
fn missing_or_wrong_class_operand_picks_keep_the_angular_relation() {
    for dimension in [None, Some(63)] {
        for available in [Vec::new(), vec![PICKS[0]], vec![PICKS[1]]] {
            let result = decode_with(
                &occurrences(),
                &[ground_first(), three_picks(dimension)],
                &available,
            );
            assert_fields(&result, dimension, Some(false));
            assert_eq!(
                loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
                2 - available.len()
            );
        }
        let result = decode(&[
            ground_first(),
            RelationSpec::Patched {
                spec: Box::new(three_picks(dimension)),
                at: 12,
                bytes: FIRST.to_le_bytes().to_vec(),
            },
        ]);
        let angular = angular_record(&result);
        assert_eq!(angular["operands"][0]["pick"], FIRST);
        assert_eq!(angular["operands"][1]["pick"], PICKS[1]);
        assert!((angular["angle"].as_f64().unwrap() - 0.5).abs() <= EPS_ANGLE);
        assert_eq!(
            loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
            1
        );
    }
}

#[test]
fn repeated_reference_structure_keeps_the_existing_54_byte_reading() {
    let result = decode(&[
        ground_first(),
        RelationSpec::Patched {
            spec: Box::new(RelationSpec::Patched {
                spec: Box::new(RelationSpec::angular_three_picks(
                    34,
                    [FIRST, SECOND],
                    [PICKS[0], PICKS[1], SECOND],
                    0.5,
                    0x3700,
                    Some(63),
                )),
                at: 17,
                bytes: FIRST.to_le_bytes().to_vec(),
            }),
            at: 29,
            bytes: vec![3],
        },
    ]);
    let angular = angular_record(&result);
    assert_eq!(angular["dimension"], 63);
    assert!((angular["angle"].as_f64().unwrap() - 0.5).abs() <= EPS_ANGLE);
    assert_eq!(angular["operands"][0]["reversed"], false);
    assert_eq!(angular["operands"][1]["reversed"], true);
    assert!(angular.get("unread_controls").is_none());
    assert_eq!(
        loss_count(&result, SolidEdgeLossCode::AssemblyAngularThirdPickAssumed),
        0
    );
    assert_eq!(
        loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
        0
    );
}

#[test]
fn unknown_three_pick_controls_together_keep_the_native_bytes() {
    let mut spec = three_picks(Some(63));
    for (at, bytes) in [
        (16, vec![0x73]),
        (17, 9_u32.to_le_bytes().to_vec()),
        (29, vec![0x74]),
    ] {
        spec = RelationSpec::Patched {
            spec: Box::new(spec),
            at,
            bytes,
        };
    }
    let result = decode(&[ground_first(), spec]);
    assert_fields(&result, Some(63), Some(false));
    let kept = controls(&angular_record(&result));
    assert_eq!(kept[0], 0x73);
    assert_eq!(&kept[1..5], &9_u32.to_le_bytes());
    assert_eq!(kept[13], 0x74);
    assert_eq!(
        loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
        3
    );
}

#[test]
fn other_lengths_and_nonfinite_angles_keep_the_existing_refusal() {
    for spec in [
        RelationSpec::Short {
            spec: Box::new(three_picks(None)),
            len: 49,
        },
        RelationSpec::Short {
            spec: Box::new(three_picks(None)),
            len: 33,
        },
        RelationSpec::Short {
            spec: Box::new(three_picks(Some(63))),
            len: 51,
        },
        RelationSpec::Patched {
            spec: Box::new(three_picks(Some(63))),
            at: 54,
            bytes: vec![0],
        },
        RelationSpec::Patched {
            spec: Box::new(three_picks(None)),
            at: 34,
            bytes: f64::NAN.to_le_bytes().to_vec(),
        },
    ] {
        let result = decode(&[spec]);
        assert!(records(&result).is_empty());
        assert_eq!(
            loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
            1
        );
        assert_eq!(
            loss_count(&result, SolidEdgeLossCode::AssemblyAngularThirdPickAssumed),
            0
        );
    }
}

#[test]
fn unread_operand_picks_also_keep_the_repeated_reference_form() {
    let result = decode_with(
        &occurrences(),
        &[
            ground_first(),
            RelationSpec::Angular {
                id: 34,
                operands: [FIRST, SECOND],
                picks: PICKS,
                angle: 0.5,
                flags: 0x3700,
                dimension: 63,
            },
        ],
        &[],
    );
    let angular = angular_record(&result);
    assert!((angular["angle"].as_f64().unwrap() - 0.5).abs() <= EPS_ANGLE);
    assert_eq!(angular["operands"][0]["reference"], FIRST);
    assert_eq!(angular["operands"][1]["reference"], SECOND);
    assert_eq!(angular["operands"][0]["pick"], PICKS[0]);
    assert_eq!(angular["operands"][1]["pick"], PICKS[1]);
    assert_eq!(angular["dimension"], 63);
    assert!(angular.get("unread_controls").is_none());
    assert_eq!(
        loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
        2
    );
    assert_eq!(
        loss_count(&result, SolidEdgeLossCode::AssemblyAngularThirdPickAssumed),
        0
    );
}

#[test]
fn unknown_occurrence_references_keep_the_existing_refusal() {
    for dimension in [None, Some(63)] {
        let result = decode(&[RelationSpec::Patched {
            spec: Box::new(three_picks(dimension)),
            at: 8,
            bytes: 800_u32.to_le_bytes().to_vec(),
        }]);
        assert!(records(&result).is_empty());
        assert_eq!(
            loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
            1
        );
        assert_eq!(
            loss_count(&result, SolidEdgeLossCode::AssemblyAngularThirdPickAssumed),
            0
        );
    }
}

#[test]
fn repeated_words_with_the_three_pick_tag_keep_the_three_pick_reading() {
    let result = decode(&[
        ground_first(),
        RelationSpec::Patched {
            spec: Box::new(RelationSpec::angular_three_picks(
                34,
                [FIRST, SECOND],
                [PICKS[0], PICKS[1], SECOND],
                0.5,
                0x3700,
                Some(63),
            )),
            at: 17,
            bytes: FIRST.to_le_bytes().to_vec(),
        },
    ]);
    assert_fields(&result, Some(63), Some(false));
    let kept = controls(&angular_record(&result));
    assert_eq!(&kept[14..18], &SECOND.to_le_bytes());
    assert_eq!(
        loss_count(&result, SolidEdgeLossCode::AssemblyRelationUnread),
        1
    );
}
