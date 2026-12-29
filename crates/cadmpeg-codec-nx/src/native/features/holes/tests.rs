// SPDX-License-Identifier: Apache-2.0

use super::{
    FeatureSimpleHoleConstructionGroup, FeatureSimpleHoleRepeatedScalarLane,
    FeatureSimpleHoleRepeatedScalarLaneBlockReferences,
};
use crate::test_support::test_wire::assert_canonical_wire;
use crate::test_support::test_wire::with_member;
use cadmpeg_core::serde_erase::json;

use crate::native::features::test_support::check_lane_wire;

fn simple_hole_construction_groups(
    labels: &[crate::native::features::FeatureOperationLabel],
    lanes: &[FeatureSimpleHoleRepeatedScalarLane],
    references: &[FeatureSimpleHoleRepeatedScalarLaneBlockReferences],
) -> Vec<FeatureSimpleHoleConstructionGroup> {
    {
        crate::native::features::holes::feature_simple_hole_construction_groups(
            labels, lanes, references,
        )
    }
    .expect("simple hole construction groups")
}

fn hole_package_group_uses(
    lanes: &[crate::native::features::holes::FeatureHolePackageConstructionGroupLane],
    groups: &[FeatureSimpleHoleConstructionGroup],
) -> Vec<crate::native::features::holes::FeatureHolePackageConstructionGroupUse> {
    crate::native::features::holes::feature_hole_package_construction_group_uses(lanes, groups)
}

#[test]
fn symbolic_thread_text_frame_derives_marker() {
    let json = r#"{"id":"frame","symbolic_thread":"thread","ordinal":0,"marker":3,"value":"CUT","source_offset":10}"#;
    assert_canonical_wire::<crate::native::features::holes::FeatureSymbolicThreadTextFrame>(json);
    for marker in [0, 4, 255] {
        let invalid = json.replace("\"marker\":3", &format!("\"marker\":{marker}"));
        let error = serde_json::from_str::<
            crate::native::features::holes::FeatureSymbolicThreadTextFrame,
        >(&invalid)
        .unwrap_err();
        assert!(error.to_string().contains("marker"));
    }
}

#[test]
fn nx_symbolic_thread_retains_all_complete_type_three_text_frames() {
    let label = "SYMBOLIC_THREAD";
    let payload = b"\x03\x0bM Profile\0\x03\x0aM3_x_0.5\0\x03\x05CUT\0";
    let record = crate::om::operation_record::OperationPayload::new(payload, 500, label).unwrap();

    let frames = crate::native::features::holes::symbolic_thread_text_frames(record).unwrap();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0].marker, crate::om::OperationTextMarker::Text);
    assert_eq!(frames[0].offset, 500);
    assert_eq!(frames[0].value.as_str(), "M Profile");
    assert_eq!(frames[1].offset, 512);
    assert_eq!(frames[1].value.as_str(), "M3_x_0.5");
    assert_eq!(frames[2].offset, 523);
    assert_eq!(frames[2].value.as_str(), "CUT");
}

#[test]
fn nx_symbolic_thread_requires_two_complete_type_three_text_frames() {
    let label = "SYMBOLIC_THREAD";
    let payload = b"\x03\x0bM Profile\0\x03\x0aM3_x_0.5";
    let record = crate::om::operation_record::OperationPayload::new(payload, 500, label).unwrap();

    assert!(crate::native::features::holes::symbolic_thread_text_frames(record).is_none());
}

#[test]
fn repeated_scalar_lane_preserves_parallel_wire_and_requires_complete_tokens() {
    check_lane_wire::<FeatureSimpleHoleRepeatedScalarLane>(
        r#"{"id":"lane","operation_label":"operation","values":[2.5,4.0],"raw_values":["3004000000000000","3010000000000000"],"first_witness_offsets":[10,18],"second_witness_offsets":[40,48]}"#,
        &[
            "values",
            "raw_values",
            "first_witness_offsets",
            "second_witness_offsets",
        ],
    );
}

#[test]
fn hole_group_preserves_parallel_wire_and_requires_complete_members() {
    check_lane_wire::<FeatureSimpleHoleConstructionGroup>(
        r#"{"id":"group","first_data_blocks":["a","b"],"second_data_blocks":["c","d"],"operation_labels":["first","second"],"scalar_lanes":["scalar-a","scalar-b"],"block_references":["refs-a","refs-b"]}"#,
        &["operation_labels", "scalar_lanes", "block_references"],
    );
}

#[test]
fn hole_group_rejects_short_and_duplicate_members_at_deserialization() {
    for labels in [vec![], vec!["first"], vec!["first", "first"]] {
        let count = labels.len();
        let wire = cadmpeg_core::json!({
            "id": "group",
            "first_data_blocks": ["a", "b"],
            "second_data_blocks": ["c", "d"],
            "operation_labels": labels,
            "scalar_lanes": (0..count).map(|index| format!("scalar-{index}")).collect::<Vec<_>>(),
            "block_references": (0..count).map(|index| format!("refs-{index}")).collect::<Vec<_>>(),
        });
        let error = json::from_value::<FeatureSimpleHoleConstructionGroup>(wire).unwrap_err();
        assert!(error.to_string().contains("operation_labels"));
    }
}

#[test]
fn repeated_scalar_lane_rejects_empty_and_inconsistent_atoms() {
    let empty = r#"{"id":"lane","operation_label":"operation","values":[],"raw_values":[],"first_witness_offsets":[],"second_witness_offsets":[]}"#;
    assert!(
        serde_json::from_str::<FeatureSimpleHoleRepeatedScalarLane>(empty)
            .unwrap_err()
            .to_string()
            .contains("values")
    );
    let invalid = r#"{"id":"lane","operation_label":"operation","values":[4.0],"raw_values":["3004000000000000"],"first_witness_offsets":[10],"second_witness_offsets":[40]}"#;
    assert!(
        serde_json::from_str::<FeatureSimpleHoleRepeatedScalarLane>(invalid)
            .unwrap_err()
            .to_string()
            .contains("raw_values")
    );
}

#[test]
fn nx_simple_hole_construction_groups_require_shared_four_block_identity() {
    use crate::native::features::holes::FeatureSimpleHoleRepeatedScalarLane;
    use crate::native::features::holes::{
        FeatureSimpleHoleRepeatedScalarLaneBlockReferences, SimpleHoleBlockReference,
        SimpleHoleReferencePair,
    };
    use crate::native::features::FeatureOperationLabel;
    let label = |id: &str, ordinal: u32| FeatureOperationLabel {
        id: id.into(),
        section_link: "section#1".into(),
        ordinal,
        value: "SIMPLE HOLE".into(),
        objects: crate::om::header_references::HeaderReferences([None; 4]),
        stable_identity: None,
        chain_place: None,
        source_offset: u64::from(ordinal),
    };
    let lane = |operation: &str| FeatureSimpleHoleRepeatedScalarLane {
        id: format!("lane-{operation}"),
        operation_label: operation.into(),
        values: cadmpeg_core::nonempty::NonEmpty::new([crate::om::scalar::RepeatedScalar {
            scalar: {
                let mut raw = 25.4_f64.to_be_bytes();
                raw[0] -= 0x10;
                crate::om::scalar::ShiftedBinary64::read(&raw).unwrap()
            },
            witness_offsets: [1, 2],
        }])
        .unwrap(),
    };
    let reference =
        |operation: &str, last: &str| FeatureSimpleHoleRepeatedScalarLaneBlockReferences {
            id: format!("reference-{operation}"),
            operation_label: operation.into(),
            first: SimpleHoleReferencePair {
                references: [
                    SimpleHoleBlockReference {
                        data_block: "block-1".into(),
                        source_offset: 3,
                    },
                    SimpleHoleBlockReference {
                        data_block: "block-2".into(),
                        source_offset: 4,
                    },
                ],
                wrapped: false,
            },
            second: SimpleHoleReferencePair {
                references: [
                    SimpleHoleBlockReference {
                        data_block: "block-3".into(),
                        source_offset: 5,
                    },
                    SimpleHoleBlockReference {
                        data_block: last.into(),
                        source_offset: 6,
                    },
                ],
                wrapped: false,
            },
        };
    let lanes = [
        lane("operation#1-2"),
        lane("operation#1-3"),
        lane("operation#1-4"),
    ];
    let references = [
        reference("operation#1-4", "block-5"),
        reference("operation#1-3", "block-4"),
        reference("operation#1-2", "block-4"),
    ];
    let labels = [
        label("operation#1-2", 0),
        label("operation#1-3", 1),
        label("operation#1-4", 2),
    ];
    let groups = simple_hole_construction_groups(&labels, &lanes, &references);
    assert_eq!(groups.len(), 1);
    assert_eq!(
        groups[0]
            .members
            .iter()
            .map(|member| member.operation_label.as_str())
            .collect::<Vec<_>>(),
        ["operation#1-3", "operation#1-2"]
    );
    assert_eq!(
        groups[0]
            .members
            .iter()
            .map(|member| member.scalar_lane.as_str())
            .collect::<Vec<_>>(),
        ["lane-operation#1-3", "lane-operation#1-2"]
    );
    assert_eq!(
        groups[0]
            .members
            .iter()
            .map(|member| member.block_reference.as_str())
            .collect::<Vec<_>>(),
        ["reference-operation#1-3", "reference-operation#1-2"]
    );

    let duplicate_references = [
        reference("operation#1-2", "block-4"),
        reference("operation#1-2", "block-4"),
    ];
    assert!(simple_hole_construction_groups(&labels, &lanes, &duplicate_references).is_empty());

    let duplicate_lanes = [
        lane("operation#1-2"),
        lane("operation#1-2"),
        lane("operation#1-3"),
        lane("operation#1-4"),
    ];
    let shared_references = [
        reference("operation#1-2", "block-4"),
        reference("operation#1-3", "block-4"),
        reference("operation#1-4", "block-4"),
    ];
    assert!(
        simple_hole_construction_groups(&labels, &duplicate_lanes, &shared_references).is_empty()
    );

    let unknown_lanes = [lane("operation#1-8"), lane("operation#1-9")];
    let unknown_references = [
        reference("operation#1-8", "block-4"),
        reference("operation#1-9", "block-4"),
    ];
    assert!(
        simple_hole_construction_groups(&labels, &unknown_lanes, &unknown_references).is_empty()
    );
}

#[test]
fn nx_hole_package_group_uses_require_one_exact_lane_and_group() {
    use crate::native::features::holes::FeatureHolePackageConstructionGroupLane;
    use crate::native::features::holes::FeatureSimpleHoleConstructionGroup;
    let blocks = [
        "block-1".to_string(),
        "block-2".to_string(),
        "block-3".to_string(),
        "block-4".to_string(),
    ];
    let lane = FeatureHolePackageConstructionGroupLane {
        id: "package-lane".into(),
        operation_label: "package-operation".into(),
        selector: std::num::NonZeroU8::new(0x46).unwrap(),
        branch: std::num::NonZeroU8::new(0x11).unwrap(),
        references: std::array::from_fn(|index| {
            crate::native::features::reference::ConstructionReference {
                token: crate::om::reference_index::ReferenceIndexToken::from_wire(
                    u32::try_from(index).expect("fixture value fits u32") + 1,
                    &[
                        0xf0,
                        u8::try_from(index).expect("fixture value fits u8") + 1,
                    ],
                )
                .unwrap(),
                data_block: blocks[index].clone(),
                source_offset: [132, 134, 141, 143][index],
            }
        }),
        payload_offset: 20,
        source_offset: 120,
    };
    let group = FeatureSimpleHoleConstructionGroup {
        id: "simple-hole-group".into(),
        first_data_blocks: [blocks[0].clone(), blocks[1].clone()],
        second_data_blocks: [blocks[2].clone(), blocks[3].clone()],
        members: crate::native::features::holes::SimpleHoleConstructionMembers::new(vec![
            crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                operation_label: "simple-hole-1".into(),
                scalar_lane: "scalar-1".into(),
                block_reference: "references-1".into(),
            },
            crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                operation_label: "simple-hole-2".into(),
                scalar_lane: "scalar-2".into(),
                block_reference: "references-2".into(),
            },
        ])
        .unwrap(),
    };

    let uses = hole_package_group_uses(std::slice::from_ref(&lane), std::slice::from_ref(&group));
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].operation_label, lane.operation_label);
    assert_eq!(uses[0].construction_group_lane, lane.id);
    assert_eq!(uses[0].simple_hole_construction_group, group.id);

    assert!(
        hole_package_group_uses(&[lane.clone(), lane.clone()], std::slice::from_ref(&group),)
            .is_empty()
    );
    assert!(
        hole_package_group_uses(std::slice::from_ref(&lane), &[group.clone(), group],).is_empty()
    );
}

#[test]
fn simple_hole_construction_groups_follow_chain_order_over_offset() {
    let label = |id: &str, ordinal: u32, source_offset: u64, chain_place: u32| {
        crate::native::features::FeatureOperationLabel {
            id: id.into(),
            section_link: "section#1".into(),
            ordinal,
            value: "SIMPLE HOLE".into(),
            objects: crate::om::header_references::HeaderReferences([None; 4]),
            stable_identity: None,
            chain_place: Some(chain_place),
            source_offset,
        }
    };
    let lane = |operation: &str| FeatureSimpleHoleRepeatedScalarLane {
        id: format!("lane-{operation}"),
        operation_label: operation.into(),
        values: cadmpeg_core::nonempty::NonEmpty::new([crate::om::scalar::RepeatedScalar {
            scalar: {
                let mut raw = 10.0_f64.to_be_bytes();
                raw[0] -= 0x10;
                crate::om::scalar::ShiftedBinary64::read(&raw).unwrap()
            },
            witness_offsets: [1, 2],
        }])
        .unwrap(),
    };
    let reference = |operation: &str| FeatureSimpleHoleRepeatedScalarLaneBlockReferences {
        id: format!("reference-{operation}"),
        operation_label: operation.into(),
        first: super::SimpleHoleReferencePair {
            references: [
                super::SimpleHoleBlockReference {
                    data_block: "block-1".into(),
                    source_offset: 3,
                },
                super::SimpleHoleBlockReference {
                    data_block: "block-2".into(),
                    source_offset: 4,
                },
            ],
            wrapped: false,
        },
        second: super::SimpleHoleReferencePair {
            references: [
                super::SimpleHoleBlockReference {
                    data_block: "block-3".into(),
                    source_offset: 5,
                },
                super::SimpleHoleBlockReference {
                    data_block: "block-4".into(),
                    source_offset: 6,
                },
            ],
            wrapped: false,
        },
    };
    // Lower offset has the earlier chain place; chain order must win over descending offset.
    let labels = [
        label("operation#1-2", 2, 100, 5),
        label("operation#1-3", 3, 200, 6),
    ];
    let lanes = [lane("operation#1-2"), lane("operation#1-3")];
    let references = [reference("operation#1-3"), reference("operation#1-2")];
    let groups = simple_hole_construction_groups(&labels, &lanes, &references);
    assert_eq!(groups.len(), 1);
    assert_eq!(
        groups[0]
            .members
            .iter()
            .map(|member| member.operation_label.as_str())
            .collect::<Vec<_>>(),
        ["operation#1-2", "operation#1-3"]
    );
}

#[test]
fn simple_hole_reference_pairs_preserve_wire_and_reject_wrong_witness_wrappers() {
    use crate::om::simple_hole_references::{FIRST_PREFIX, SECOND_PREFIX};
    let json = r#"{"id":"references","operation_label":"operation","first_data_blocks":["a","b"],"second_data_blocks":["c","d"],"first_reference_offsets":[10,13],"second_reference_offsets":[30,32]}"#;
    let base: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_canonical_wire::<FeatureSimpleHoleRepeatedScalarLaneBlockReferences>(json);
    for first in [false, true] {
        for second in [false, true] {
            let mut wire = base.clone();
            if first {
                wire["first_reference_prefix"] =
                    cadmpeg_core::json!(cadmpeg_ir::native::bytes::NativeBytes::from(FIRST_PREFIX));
            }
            if second {
                wire["second_reference_prefix"] = cadmpeg_core::json!(
                    cadmpeg_ir::native::bytes::NativeBytes::from(SECOND_PREFIX)
                );
            }
            let record: FeatureSimpleHoleRepeatedScalarLaneBlockReferences =
                json::from_value(wire.clone()).unwrap();
            assert_eq!(json::to_value(record).unwrap(), wire);
        }
    }
    for (field, prefix) in [
        ("first_reference_prefix", SECOND_PREFIX),
        ("second_reference_prefix", FIRST_PREFIX),
    ] {
        let error =
            json::from_value::<FeatureSimpleHoleRepeatedScalarLaneBlockReferences>(with_member(
                &base,
                field,
                cadmpeg_core::json!(cadmpeg_ir::native::bytes::NativeBytes::from(prefix)),
            ))
            .unwrap_err();
        assert!(error.to_string().contains(field));
    }
}

#[test]
fn plain_simple_through_hole_template_is_refused_by_spec() {
    assert_eq!(
        super::parse_simple_hole_template("Hole_GeneralHole_Simple_Through"),
        None
    );
    assert!(super::parse_simple_hole_template(
        "Hole_GeneralHole_Simple_Through_StartChamfer_EndChamfer"
    )
    .is_some());
}
