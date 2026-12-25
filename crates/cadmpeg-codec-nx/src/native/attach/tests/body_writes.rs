// SPDX-License-Identifier: Apache-2.0
//! Feature-output lineage from operation body-write frames.

use crate::native::attach::merge_operation_body_outputs;
use crate::native::attach::operation_body_identity_outputs;
use crate::native::attach::operation_body_write_result_group_members;
use crate::native::attach::BodyId;
use crate::native::parasolid::group_member::{GroupMemberTarget, GroupNodeFamily};
use crate::test_support::decode_prt;
use crate::test_support::nx_arena;
use crate::test_support::test_om::composed_feature_history_payload;
use crate::test_support::test_prt::prt_with_named_payloads;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;

fn body_write(group: u8, image: u8) -> Vec<u8> {
    vec![
        0x01, 0x02, 0x11, group, 0x97, 0x75, 0x01, 0x02, 0x10, image, 0xff,
    ]
}

fn body_identity_use(
    id: &str,
    write: &str,
    binding: &str,
) -> crate::native::features::FeatureOperationBodyIdentitySegmentUse {
    crate::native::features::FeatureOperationBodyIdentitySegmentUse {
        id: id.into(),
        operation_body_write: write.into(),
        body_identity: 17,
        segment_body_binding: binding.into(),
    }
}

#[test]
fn disagreeing_identity_uses_do_not_assign_an_output() {
    let uses = [
        body_identity_use("use-a", "write", "binding-a"),
        body_identity_use("use-b", "write", "binding-b"),
        body_identity_use("use-c", "write", "binding-a"),
    ];
    let body = |name: &str| BodyId::mint(format!("test:model:entity#{name}")).expect("identity");
    let bodies = BTreeMap::from([
        ("binding-a", vec![body("body-a")]),
        ("binding-b", vec![body("body-b")]),
    ]);
    let mut outputs = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    merge_operation_body_outputs(
        &mut outputs,
        &mut conflicts,
        operation_body_identity_outputs(&uses, &bodies),
    );
    assert!(outputs.is_empty());
    assert_eq!(conflicts, BTreeSet::from(["write"]));
}

#[test]
fn conflicting_body_output_witnesses_remain_unresolved() {
    ({
        let mut outputs = BTreeMap::from([(
            "write",
            BodyId::mint("test:model:entity#body-a").expect("identity grammar"),
        )]);
        let mut conflicts = BTreeSet::new();

        merge_operation_body_outputs(
            &mut outputs,
            &mut conflicts,
            BTreeMap::from([(
                "write",
                BodyId::mint("test:model:entity#body-b").expect("identity grammar"),
            )]),
        );
        merge_operation_body_outputs(
            &mut outputs,
            &mut conflicts,
            BTreeMap::from([(
                "write",
                BodyId::mint("test:model:entity#body-a").expect("identity grammar"),
            )]),
        );

        assert!(!outputs.contains_key("write"));
        assert!(conflicts.contains("write"));
    });
}

fn member_index(
    members: &[crate::native::parasolid::ParasolidGroupMember],
) -> HashMap<&str, Option<&crate::native::parasolid::ParasolidGroupMember>> {
    cadmpeg_core::decode::unique_index(members.iter().map(|member| (member.id.as_str(), member)))
}

fn group_member(
    id: &str,
    family: GroupNodeFamily,
    current_member_xmt: Option<u32>,
) -> crate::native::parasolid::ParasolidGroupMember {
    crate::native::parasolid::ParasolidGroupMember {
        id: id.into(),
        primary_stream_ordinal: 4,
        group_xmt: 10,
        group_node_id: 7,
        ordinal: 0,
        list_record_xmt: 20,
        member_xmt: 30,
        target: GroupMemberTarget {
            family,
            node_id: 50,
            current_xmt: current_member_xmt,
        },
    }
}

fn group_use(member_ids: &[&str]) -> crate::native::features::FeatureOperationBodyPartitionUse {
    crate::native::features::FeatureOperationBodyPartitionUse {
        id: "partition-use".into(),
        operation_body_write: "write".into(),
        body_image_segment_use: "image-use".into(),
        segment_body_binding: "binding".into(),
        partition_stream_ordinal: 4,
        group_node: 7,
        parasolid_group_records: Vec::new(),
        parasolid_group_members: member_ids.iter().map(|id| (*id).into()).collect(),
    }
}

fn direct_group_use(
    member_ids: &[&str],
) -> crate::native::features::FeatureBodyWriteGroupPartitionUse {
    crate::native::features::FeatureBodyWriteGroupPartitionUse {
        id: "direct-partition-use".into(),
        body_write: "write".into(),
        body_identity: 17,
        group_node: 7,
        partition_stream_ordinal: 4,
        parasolid_group_records: Vec::new(),
        parasolid_group_members: member_ids.iter().map(|id| (*id).into()).collect(),
    }
}

#[test]
fn result_topology_accepts_either_partition_witness_and_rejects_disagreement() {
    let members = [
        group_member("face", GroupNodeFamily::Face, Some(40)),
        group_member("edge", GroupNodeFamily::Edge, Some(41)),
    ];
    let image = group_use(&["face"]);
    let direct = direct_group_use(&["face"]);

    let from_image = operation_body_write_result_group_members(
        "write",
        std::slice::from_ref(&image),
        &[],
        &member_index(&members),
    )
    .unwrap();
    let from_direct = operation_body_write_result_group_members(
        "write",
        &[],
        std::slice::from_ref(&direct),
        &member_index(&members),
    )
    .unwrap();
    assert_eq!(from_image.faces, ["nx:s4:face#40"]);
    assert_eq!(from_direct.faces, from_image.faces);

    let conflict = direct_group_use(&["edge"]);
    let rejected = operation_body_write_result_group_members(
        "write",
        &[image],
        &[conflict],
        &member_index(&members),
    )
    .unwrap();
    assert!(rejected.faces.is_empty());
    assert!(rejected.edges.is_empty());
}

#[test]
fn repeated_body_identity_builds_output_lineage() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let payload = composed_feature_history_payload(
        &[
            (&[0xff; 4], "BLOCK", body_write(0x31, 0x41)),
            (&[0xff; 4], "EXTRUDE", body_write(0x32, 0x42)),
        ],
        &[],
    );
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    let result = decode_prt(file);

    let features = &result.ir().design.features;
    let block = features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("BLOCK"))
        .unwrap();
    let extrude = features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("EXTRUDE"))
        .unwrap();
    let FeatureOperation::Primitive(primitive) = &block.definition.operation else {
        panic!("block operation");
    };
    let NativeOption::OrderedSelection(parents) = &primitive.native_options["nx:parents"] else {
        panic!("body writer dependency");
    };
    let Picks::Named(picks) = &parents.picks else {
        panic!("named dependency");
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Feature(extrude.id.clone())
    );
    let namespace = result.ir().native.namespace_any("nx").unwrap();
    let writes = nx_arena::<crate::native::features::FeatureOperationBodyWrite>(
        result.ir(),
        "feature_operation_body_writes",
    );
    assert_eq!(writes.len(), 2);
    assert_eq!(
        writes[0].frame.body_identity(),
        writes[1].frame.body_identity()
    );
    assert_ne!(writes[0].operation_label, writes[1].operation_label);
    for feature in [block, extrude] {
        let label = namespace.arenas()["feature_operation_labels"]
            .iter()
            .find(|label| {
                Some(label.id())
                    == feature
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
            })
            .unwrap();
        let expected = writes
            .iter()
            .find(|write| write.operation_label.as_deref() == Some(label.id()))
            .unwrap();
        let entry = namespace.arenas()["feature_operation_body_writes"]
            .iter()
            .find(|entry| entry.id() == expected.id)
            .unwrap();
        assert_eq!(
            entry.field("body_identity").unwrap().as_u64(),
            Some(u64::from(expected.frame.body_identity()))
        );
    }
    let (ir, _report, fidelity) = result.into_parts();
    let validation = cadmpeg_ir::validate_neutral_with_source_fidelity(&ir, &fidelity).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
}
