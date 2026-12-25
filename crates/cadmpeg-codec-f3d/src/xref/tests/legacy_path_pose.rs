// SPDX-License-Identifier: Apache-2.0
//! Current poses from component paths with a legacy target element.

mod owner_chain;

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
    use crate::test_support::path_carrier::{carrier_record, element};

    let elements: Vec<_> = elements
        .iter()
        .zip(0..)
        .map(|(&elem, discriminator)| {
            let mut bytes = Vec::new();
            push_legacy_elem(&mut bytes, elem);
            element(bytes, discriminator)
        })
        .collect();
    let mut closing_bytes = u32::try_from(closing.len()).unwrap().to_le_bytes().to_vec();
    for &elem in closing {
        push_legacy_elem(&mut closing_bytes, elem);
    }
    carrier_record(
        b"300",
        entity_id,
        &elements,
        Some(transform),
        &closing_bytes,
    )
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
