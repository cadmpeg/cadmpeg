// SPDX-License-Identifier: Apache-2.0
//! Current poses from component paths with a legacy target element.

mod owner_chain;

/// A component-path carrier whose path is a legacy target and then a local
/// element that names placement record 10.
pub(super) fn legacy_root_component_path_carrier(
    type_guid: &str,
    identity: u64,
    transform: [[f64; 4]; 4],
) -> Vec<u8> {
    use crate::test_support::local_reference;

    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"257");
    bytes.extend_from_slice(&11_u64.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&3_u64.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&identity.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    bytes.extend_from_slice(type_guid.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&20_u32.to_le_bytes());
    bytes.extend(local_reference(10));
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.push(0);
    bytes.push(0);
    for value in transform.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend(local_reference(10));
    bytes.push(2);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&42_u32.to_le_bytes());
    bytes.extend(local_reference(8));
    bytes.extend(local_reference(3));
    bytes.extend(local_reference(6));
    bytes
}

#[test]
fn a_legacy_root_component_path_supplies_the_current_pose_of_its_placement() {
    use crate::test_support::legacy_attributed_external_placement;

    const ROOT_COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
    const IDENTITY: u64 = 0x0102_0304_0506_0708;
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let stored = [
        [1.0, 0.0, 0.0, 1.6],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let current = [
        [1.0, 0.0, 0.0, 0.5],
        [0.0, 0.0, -1.0, 1.0],
        [0.0, 1.0, 0.0, 0.4],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let frame = legacy_attributed_external_placement(role, false, Some(stored));
    let placements =
        super::super::occurrence_placements(&frame, &super::super::indexed_records(&frame), None);
    let [placement] = placements.as_slice() else {
        panic!("one placement");
    };

    let carrier = legacy_root_component_path_carrier(ROOT_COMPONENT, IDENTITY, current);
    let pose = super::super::component_path_pose(&carrier, magic).expect("legacy pose");
    assert_eq!(pose.carrier_record_index, 11);
    assert_eq!(pose.placement_record_index, 10);
    assert_eq!(pose.legacy_target, Some((3, IDENTITY)));
    assert_eq!(pose.transform, Some(current));
    let super::super::CurrentPose::One(selected) =
        super::super::current_pose(&[pose], placement, role)
    else {
        panic!("one current pose");
    };
    assert_eq!(selected.carrier_record_index, 11);
    assert_eq!(
        selected
            .transform
            .map(crate::records::xref::XrefPlacementTransform::rows),
        Some(current)
    );

    // A target with another source occurrence identity names another design.
    let other = legacy_root_component_path_carrier(ROOT_COMPONENT, IDENTITY + 1, current);
    let other = super::super::component_path_pose(&other, magic).expect("legacy pose");
    assert!(matches!(
        super::super::current_pose(&[other], placement, role),
        super::super::CurrentPose::None
    ));
    // A legacy target of another type is not a root component.
    let untyped = legacy_root_component_path_carrier(
        "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
        IDENTITY,
        current,
    );
    assert!(super::super::component_path_pose(&untyped, magic).is_none());
}

const OCCURRENCE_PLACEMENT: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";

#[derive(Clone, Copy)]
pub(super) enum LegacyTestElem<'a> {
    Local(u64),
    Xdoc {
        entity: u64,
        identity: u64,
        type_guid: &'a str,
    },
}

fn push_legacy_elem(out: &mut Vec<u8>, elem: LegacyTestElem<'_>) {
    match elem {
        LegacyTestElem::Local(target) => out.extend(crate::test_support::local_reference(target)),
        LegacyTestElem::Xdoc {
            entity,
            identity,
            type_guid,
        } => {
            out.push(1);
            out.extend_from_slice(&entity.to_le_bytes());
            out.push(1);
            out.extend_from_slice(&identity.to_le_bytes());
            out.push(0);
            out.extend_from_slice(&u32::try_from(type_guid.len()).unwrap().to_le_bytes());
            out.extend_from_slice(type_guid.as_bytes());
            out.push(0);
        }
    }
}

pub(super) fn legacy_carrier_bytes(
    entity_id: u64,
    elements: &[LegacyTestElem<'_>],
    closing: &[LegacyTestElem<'_>],
    transform: [[f64; 4]; 4],
) -> Vec<u8> {
    use crate::test_support::local_reference;

    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"300");
    bytes.extend_from_slice(&entity_id.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&u32::try_from(elements.len()).unwrap().to_le_bytes());
    for (idx, &elem) in elements.iter().enumerate() {
        push_legacy_elem(&mut bytes, elem);
        bytes.extend_from_slice(&u32::try_from(idx).unwrap().to_le_bytes());
    }
    bytes.push(0);
    bytes.push(0);
    for value in transform.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&u32::try_from(closing.len()).unwrap().to_le_bytes());
    for &elem in closing {
        push_legacy_elem(&mut bytes, elem);
    }
    bytes.extend(local_reference(3));
    bytes.extend(local_reference(6));
    bytes
}

fn ownerless_legacy_placement(
    role: &str,
    entity_id: u64,
    type_guid: &str,
    identity: u64,
) -> Vec<u8> {
    let mut frame = super::legacy_occurrence_record(role, entity_id, None);
    let placeholder = b"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    let mut at = 0;
    while at + placeholder.len() <= frame.len() {
        if &frame[at..at + placeholder.len()] == placeholder {
            frame[at..at + type_guid.len()].copy_from_slice(type_guid.as_bytes());
            at += placeholder.len();
        } else {
            at += 1;
        }
    }
    let old_sid = 0x0102_0304_0506_0708_u64.to_le_bytes();
    let new_sid = identity.to_le_bytes();
    let mut i = 0;
    while i + old_sid.len() <= frame.len() {
        if frame[i..i + old_sid.len()] == old_sid {
            frame[i..i + new_sid.len()].copy_from_slice(&new_sid);
            i += old_sid.len();
        } else {
            i += 1;
        }
    }
    frame
}

#[test]
fn ownerless_legacy_occurrence_placement_supplies_current_pose() {
    const ROOT_COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
    const IDENTITY: u64 = 0x1234_5678_9abc_def0;
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let frame = ownerless_legacy_placement(role, 10, ROOT_COMPONENT, IDENTITY);
    let placements =
        super::super::occurrence_placements(&frame, &super::super::indexed_records(&frame), None);
    let [placement] = placements.as_slice() else {
        panic!("one placement");
    };
    assert_eq!(
        super::super::legacy_placement_target(&frame),
        Some((3, IDENTITY))
    );

    let pose_matrix = [
        [0.0, -1.0, 0.0, 4.5],
        [1.0, 0.0, 0.0, -2.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let carrier = legacy_root_component_path_carrier(ROOT_COMPONENT, IDENTITY, pose_matrix);
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let pose = super::super::component_path_pose(&carrier, magic).expect("current pose");
    let super::super::CurrentPose::One(selected) =
        super::super::current_pose(&[pose], placement, role)
    else {
        panic!("expected current pose for ownerless legacy placement");
    };
    assert_eq!(
        selected
            .transform
            .map(crate::records::xref::XrefPlacementTransform::rows),
        Some(pose_matrix)
    );
}

#[test]
fn legacy_contained_component_path_decodes_ordered_nested_and_deep_forms() {
    const ROOT_COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
    const SID_TOWER: u64 = 0xc34d_18aa_2f80_2aa3;
    const SID_NESTED: u64 = 0xb911_b437_292f_0a83;
    let pose_matrix = [
        [0.0, -1.0, 0.0, -13.5798],
        [1.0, 0.0, 0.0, 0.5],
        [0.0, 0.0, 1.0, -27.8],
        [0.0, 0.0, 0.0, 1.0],
    ];

    // 1. Locals-first ordered contained path with owner (`[placement, owner, root, occ]`)
    let ordered = legacy_carrier_bytes(
        50645,
        &[
            LegacyTestElem::Local(10774),
            LegacyTestElem::Local(50555),
            LegacyTestElem::Xdoc {
                entity: 629,
                identity: SID_TOWER,
                type_guid: ROOT_COMPONENT,
            },
            LegacyTestElem::Xdoc {
                entity: 679,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
        ],
        &[
            LegacyTestElem::Local(50555),
            LegacyTestElem::Local(10774),
            LegacyTestElem::Xdoc {
                entity: 679,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
        ],
        pose_matrix,
    );
    let parsed = super::super::contained_component_path_pose(&ordered, None).expect("ordered");
    assert_eq!(parsed.placement_record_index, 10774);
    assert_eq!(parsed.owner_record_indices, [50555]);
    assert_eq!(parsed.component_record_index, 629);
    assert_eq!(parsed.contained_record_index, 679);
    assert_eq!(parsed.legacy_identity, Some(SID_TOWER));
    let retained = crate::records::xref::XrefContainedPose {
        carrier_record_index: parsed.carrier_record_index,
        frame_bytes: parsed.frame_bytes.clone().into(),
        contained_record_index: parsed.contained_record_index,
        owner_record_indices: parsed.owner_record_indices.clone(),
        transform: parsed.transform.map(|m| m.try_into().unwrap()),
    };
    assert!(!super::super::contained_pose_is_nested(&retained));

    // 2. Xdoc-first ordered contained path (`[root, occ, placement, owner]`)
    let xdoc_first = legacy_carrier_bytes(
        50646,
        &[
            LegacyTestElem::Xdoc {
                entity: 629,
                identity: SID_TOWER,
                type_guid: ROOT_COMPONENT,
            },
            LegacyTestElem::Xdoc {
                entity: 679,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
            LegacyTestElem::Local(10774),
            LegacyTestElem::Local(50555),
        ],
        &[
            LegacyTestElem::Local(50555),
            LegacyTestElem::Local(10774),
            LegacyTestElem::Xdoc {
                entity: 679,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
        ],
        pose_matrix,
    );
    let parsed_xfirst =
        super::super::contained_component_path_pose(&xdoc_first, None).expect("xdoc_first");
    assert_eq!(parsed_xfirst.placement_record_index, 10774);
    assert_eq!(parsed_xfirst.owner_record_indices, [50555]);

    // 3. Locals-first nested contained path (`SID_NESTED != SID_TOWER`)
    let nested = legacy_carrier_bytes(
        29682,
        &[
            LegacyTestElem::Local(10774),
            LegacyTestElem::Xdoc {
                entity: 159,
                identity: SID_NESTED,
                type_guid: ROOT_COMPONENT,
            },
            LegacyTestElem::Xdoc {
                entity: 1180,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
        ],
        &[
            LegacyTestElem::Local(10774),
            LegacyTestElem::Xdoc {
                entity: 1180,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
        ],
        pose_matrix,
    );
    let parsed_nested = super::super::contained_component_path_pose(&nested, None).expect("nested");
    assert_eq!(parsed_nested.legacy_identity, Some(SID_TOWER));
    assert_eq!(parsed_nested.contained_record_index, 1180);
    let retained_nested = crate::records::xref::XrefContainedPose {
        carrier_record_index: parsed_nested.carrier_record_index,
        frame_bytes: parsed_nested.frame_bytes.clone().into(),
        contained_record_index: parsed_nested.contained_record_index,
        owner_record_indices: parsed_nested.owner_record_indices.clone(),
        transform: parsed_nested.transform.map(|m| m.try_into().unwrap()),
    };
    assert!(super::super::contained_pose_is_nested(&retained_nested));
    assert_eq!(
        super::super::contained_component_path(&nested)
            .expect("nested path")
            .contained_record_index,
        None
    );

    // 4. Multi-occurrence ordered legacy path (`[owner, placement, root, inner, outer]`)
    let deep = legacy_carrier_bytes(
        103_825,
        &[
            LegacyTestElem::Local(50827),
            LegacyTestElem::Local(103_313),
            LegacyTestElem::Xdoc {
                entity: 202,
                identity: SID_TOWER,
                type_guid: ROOT_COMPONENT,
            },
            LegacyTestElem::Xdoc {
                entity: 2224,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
            LegacyTestElem::Xdoc {
                entity: 2233,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
        ],
        &[
            LegacyTestElem::Local(50827),
            LegacyTestElem::Local(103_313),
            LegacyTestElem::Xdoc {
                entity: 2233,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
            LegacyTestElem::Xdoc {
                entity: 2224,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
        ],
        pose_matrix,
    );
    let parsed_deep = super::super::contained_component_path_pose(&deep, None).expect("deep");
    assert_eq!(parsed_deep.placement_record_index, 103_313);
    assert_eq!(parsed_deep.owner_record_indices, [50827]);
    assert_eq!(parsed_deep.contained_record_index, 2224);

    // Negative refusals:
    // (a) Xdoc-first nested path (`SID_NESTED != SID_TOWER` with both xdocs first) is refused.
    let bad_nested = legacy_carrier_bytes(
        99,
        &[
            LegacyTestElem::Xdoc {
                entity: 159,
                identity: SID_NESTED,
                type_guid: ROOT_COMPONENT,
            },
            LegacyTestElem::Xdoc {
                entity: 1180,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
            LegacyTestElem::Local(10774),
        ],
        &[LegacyTestElem::Local(10774)],
        pose_matrix,
    );
    assert!(super::super::contained_component_path_pose(&bad_nested, None).is_none());

    // (b) Multi-occurrence path with differing SID on outer element is refused.
    let bad_deep = legacy_carrier_bytes(
        100,
        &[
            LegacyTestElem::Local(103_313),
            LegacyTestElem::Xdoc {
                entity: 202,
                identity: SID_TOWER,
                type_guid: ROOT_COMPONENT,
            },
            LegacyTestElem::Xdoc {
                entity: 2224,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
            LegacyTestElem::Xdoc {
                entity: 2233,
                identity: SID_NESTED,
                type_guid: OCCURRENCE_PLACEMENT,
            },
        ],
        &[LegacyTestElem::Local(103_313)],
        pose_matrix,
    );
    assert!(super::super::contained_component_path_pose(&bad_deep, None).is_none());

    // (c) Closing chain whose local elements mismatch the path locals is refused.
    let bad_closing = legacy_carrier_bytes(
        101,
        &[
            LegacyTestElem::Local(10774),
            LegacyTestElem::Local(50555),
            LegacyTestElem::Xdoc {
                entity: 629,
                identity: SID_TOWER,
                type_guid: ROOT_COMPONENT,
            },
            LegacyTestElem::Xdoc {
                entity: 679,
                identity: SID_TOWER,
                type_guid: OCCURRENCE_PLACEMENT,
            },
        ],
        &[LegacyTestElem::Local(50555), LegacyTestElem::Local(99999)],
        pose_matrix,
    );
    assert!(super::super::contained_component_path_pose(&bad_closing, None).is_none());
}

#[test]
fn legacy_owned_component_path_resolves_local_chain_via_closing_run() {
    const ROOT_COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
    const SID: u64 = 0xd380_19cb_739e_80ec;
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let pose_matrix = [
        [1.0, 0.0, 0.0, -2.8518],
        [0.0, 1.0, 0.0, -1.3448],
        [0.0, 0.0, 1.0, 5.2303],
        [0.0, 0.0, 0.0, 1.0],
    ];

    // Owner-first path order (`[50827, 103313, xdoc]`) resolved by closing chain `[50827, 103313]`.
    let owner_first = legacy_carrier_bytes(
        103_823,
        &[
            LegacyTestElem::Local(50827),
            LegacyTestElem::Local(103_313),
            LegacyTestElem::Xdoc {
                entity: 3,
                identity: SID,
                type_guid: ROOT_COMPONENT,
            },
        ],
        &[LegacyTestElem::Local(50827), LegacyTestElem::Local(103_313)],
        pose_matrix,
    );
    let parsed_of =
        super::super::owned_component_path_pose(&owner_first, None).expect("owner first");
    assert_eq!(parsed_of.placement_record_index, 103_313);
    assert_eq!(parsed_of.owner_record_indices, [50827]);
    assert_eq!(parsed_of.legacy_identity, Some(SID));

    // Placement-first order (`[24400, 44053, xdoc]`) with forward closing chain `[44053, 24400]`.
    let placement_first = legacy_carrier_bytes(
        54843,
        &[
            LegacyTestElem::Local(24400),
            LegacyTestElem::Local(44053),
            LegacyTestElem::Xdoc {
                entity: 159,
                identity: SID,
                type_guid: ROOT_COMPONENT,
            },
        ],
        &[LegacyTestElem::Local(44053), LegacyTestElem::Local(24400)],
        pose_matrix,
    );
    let parsed_pf =
        super::super::owned_component_path_pose(&placement_first, None).expect("placement first");
    assert_eq!(parsed_pf.placement_record_index, 24400);
    assert_eq!(parsed_pf.owner_record_indices, [44053]);

    // `owned_poses_match` matches by `source_occurrence_identity` and refuses wrong SID.
    let frame = ownerless_legacy_placement(role, 103_313, ROOT_COMPONENT, SID);
    let source = crate::records::xref::XrefPlacementSource {
        frame_bytes: frame.into(),
        occurrence_guid: None,
        stream: "s".to_owned(),
        carrier_record_index: 103_313,
        owner: None,
    };
    let mut reference = crate::records::xref::XrefReference {
        id: "f3d:xref:reference#0".to_owned(),
        ordinal: 0,
        occurrence_ordinal: 0,
        placement_source: Some(source),
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: "part.f3d".to_owned().try_into().unwrap(),
        neutron_role: role.to_owned().try_into().unwrap(),
        neutron_data: String::new(),
        transform: None,
        current_pose: None,
        operation_pose: None,
        contained_poses: Vec::new(),
        owned_poses: vec![crate::records::xref::XrefOwnedPose {
            carrier_record_index: parsed_of.carrier_record_index,
            frame_bytes: parsed_of.frame_bytes.into(),
            owner_record_indices: parsed_of.owner_record_indices,
            transform: parsed_of.transform.map(|m| m.try_into().unwrap()),
            superseded: false,
        }],
        hidden_contained: Vec::new(),
    };
    assert!(super::super::owned_poses_match(&reference));
    if let Some(src) = &mut reference.placement_source {
        src.frame_bytes = ownerless_legacy_placement(role, 103_313, ROOT_COMPONENT, SID + 1).into();
    }
    assert!(!super::super::owned_poses_match(&reference));
}
