// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::record_identity::Located;
use crate::test_support::test_fixtures::{content_at, parse, stamped_content};
use cadmpeg_test_support::ids::mint;

#[test]
fn retained_features_report_unresolved_construction_controls_by_family() {
    use crate::feature::node::{Node, NodeKind, Nodes};
    use crate::loss::InventorLossCode;

    let nodes = |kinds: &[&str], record: &str| Nodes {
        nodes: Box::leak(
            kinds
                .iter()
                .map(|kind| Node {
                    id: mint::<cadmpeg_ir::design::ids::FeatureId>("test:model:feature#native"),
                    record: record.to_owned(),
                    ordinal: 0,
                    name: None,
                    suppressed: None,
                    placed: false,
                    below_end: false,
                    flat_pattern: false,
                    holder: crate::feature::history::WorkGeometryHolder::User,
                    inputs: Vec::new(),
                    shown: None,
                    kind: NodeKind::Feature((*kind).to_owned()),
                })
                .collect(),
        ),
        ..Nodes::EMPTY
    };
    let losses = retained_control_losses(
        nodes(&["Sweep", "Loft", "LoftSurface", "Sweep", "Revolve"], "any"),
        &std::collections::HashSet::new(),
    );
    assert_eq!(losses.len(), 3);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureSweepControlsUnresolved.kind()
    );
    assert!(losses[0]
        .message
        .starts_with("Retained 2 native Inventor sweep"));
    assert_eq!(
        losses[1].code,
        InventorLossCode::FeatureLoftControlsUnresolved.kind()
    );
    assert!(losses[1]
        .message
        .starts_with("Construction operands remain native for 1 Inventor loft"));
    assert_eq!(
        losses[2].code,
        InventorLossCode::FeatureSurfaceLoftSectionsNative.kind()
    );
    assert_eq!(
        losses[2].code.local_code(),
        "feature.surface-loft-sections-native"
    );
    assert!(losses[2]
        .message
        .starts_with("Retained 1 native Inventor surface loft"));
    let refused = std::collections::HashSet::from(["surface".to_owned()]);
    assert!(retained_control_losses(nodes(&["LoftSurface"], "surface"), &refused).is_empty());
    assert_eq!(
        retained_control_losses(nodes(&["LoftSurface"], "other"), &refused).len(),
        1
    );
    let refused_all = std::collections::HashSet::from(["refused".to_owned()]);
    assert!(retained_control_losses(
        nodes(&["Sweep", "Loft", "LoftSurface"], "refused"),
        &refused_all
    )
    .is_empty());
    assert!(retained_control_losses(Nodes::EMPTY, &std::collections::HashSet::new()).is_empty());
    assert!(retained_control_losses(
        nodes(&["Revolve"], "any"),
        &std::collections::HashSet::new()
    )
    .is_empty());
}

#[test]
fn decoded_sweeps_report_native_paths_separately_from_native_controls() {
    use crate::feature::maps::ProfileRead;
    use crate::feature::operation::BodyBoolean;
    use crate::feature::operation::{Operation, PathRead};
    use cadmpeg_ir::design::ids::SketchEntityId;

    let sweep = |path: PathRead| Operation::Sweep {
        profile: ProfileRead::Native("test:pmdc:profile#section".to_owned()),
        path,
        op: BodyBoolean::NewBody,
    };
    let operations = [
        sweep(PathRead::Native("test:pmdc:path#first".to_owned())),
        sweep(PathRead::Native("test:pmdc:path#second".to_owned())),
        sweep(PathRead::Curves {
            curves: vec![mint::<SketchEntityId>("test:design:entity#curve")],
        }),
    ];
    let losses = native_path_losses(&operations);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSweepPathNative.kind()
    );
    assert!(losses[0]
        .message
        .starts_with("Retained 2 native Inventor sweep path"));
    assert!(native_path_losses(&operations[2..]).is_empty());

    let wire = [sweep(PathRead::Wire {
        native: "test:pmdc:path#wire".to_owned(),
        edges: Vec::new(),
    })];
    let losses = native_path_losses(&wire);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSweepPathWireAssumed.kind()
    );
    assert!(losses[0]
        .message
        .starts_with("Retained 1 Inventor sweep path(s) as stored straight wire edges"));
    assert!(losses[0].message.contains(
        "the chain order and travel direction run from the stored first edge, and the tangents are the chord directions"
    ));
    let mixed = native_path_losses([&operations[0], &wire[0]]);
    assert_eq!(mixed.len(), 2);
    assert_eq!(
        mixed[0].code,
        crate::loss::InventorLossCode::FeatureSweepPathNative.kind()
    );
    assert_eq!(mixed[1].code, losses[0].code);
}

fn list_bytes(version: u8, members: &[u32]) -> Vec<u8> {
    let mut bytes = stamped_content(2, version, 0);
    bytes.extend_from_slice(&0x3000_0002u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(members.len()).expect("count").to_le_bytes());
    if !members.is_empty() {
        for value in [2u32, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    for member in members {
        bytes.extend_from_slice(&member.to_le_bytes());
    }
    bytes
}

pub(super) fn edited<T: Clone>(record: &Located<T>, edit: impl FnOnce(&mut T)) -> Located<T> {
    let mut payload = (**record).clone();
    edit(&mut payload);
    Located::new(
        payload,
        record.identity.type_id.clone(),
        record.identity.segment_token.clone(),
        record.identity.record_ordinal,
    )
}

#[test]
fn section_list_dispatch_keeps_order_and_bounds_the_count() {
    let parser = crate::feature::feature_property_parser(SECTION_LIST_TYPE).expect("list parser");
    for version in [16, 23, 25, 28, 31] {
        let bytes = list_bytes(version, &[0x8000_0003, 2]);
        let parsed = parse(&bytes, |ctx, source| {
            parser.parse(ctx, source, version).expect("list")
        });
        assert!(matches!(parsed.kind, PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections, items,
        } if items.references().iter().map(|reference| (reference.index(), reference.qualified())).collect::<Vec<_>>()
            == [(3, true), (2, false)]));
        let entry_bytes = 2 * 4;
        for length in 0..bytes.len() {
            parse(&bytes[..length], |ctx, source| {
                let err = parser
                    .parse(ctx, source, version)
                    .expect_err("truncated section list must fail");
                if length < bytes.len() - entry_bytes {
                    assert!(
                        matches!(
                            err,
                            cadmpeg_core::CodecError::Truncated { location, .. }
                                if location.offset <= cadmpeg_core::decode::u64_from_index(length)
                        ),
                        "expected CodecError::Truncated for length {length}, got {err:?}"
                    );
                } else {
                    assert!(
                        matches!(
                            err,
                            cadmpeg_core::CodecError::Malformed(ref detail)
                                if detail.contains("count exceeds remaining payload")
                        ),
                        "expected count-overflow CodecError::Malformed for length {length}, got {err:?}"
                    );
                }
            });
        }
        let mut trailing = bytes;
        trailing.push(0);
        parse(&trailing, |ctx, source| {
            let err = parser
                .parse(ctx, source, version)
                .expect_err("trailing byte must fail");
            assert!(
                matches!(err, cadmpeg_core::CodecError::Malformed(ref detail) if detail.contains("trailing bytes")),
                "expected trailing-bytes CodecError::Malformed, got {err:?}"
            );
        });
        parse(&list_bytes(version, &[]), |ctx, source| {
            assert!(
                matches!(parser.parse(ctx, source, version).expect("empty list").kind,
                PmDcFeaturePropertyKind::References { items, .. } if items.references().is_empty())
            );
        });
    }
    let mut excessive = stamped_content(2, 16, 0);
    for value in [0x3000_0002u32, u32::MAX, 0, 0] {
        excessive.extend_from_slice(&value.to_le_bytes());
    }
    parse(&excessive, |ctx, source| {
        let err = parser
            .parse(ctx, source, 16)
            .expect_err("excessive section list count must fail");
        assert!(
            matches!(err, cadmpeg_core::CodecError::Malformed(ref detail) if detail.contains("count exceeds remaining payload")),
            "expected count-overflow CodecError::Malformed, got {err:?}"
        );
    });
    let mut wrong_marker = stamped_content(2, 16, 0);
    for value in [0x3000_0007u32, 0] {
        wrong_marker.extend_from_slice(&value.to_le_bytes());
    }
    parse(&wrong_marker, |ctx, source| {
        let err = parser
            .parse(ctx, source, 16)
            .expect_err("wrong section list marker must fail");
        assert!(
            matches!(err, cadmpeg_core::CodecError::Malformed(ref detail) if detail.contains("marker is")),
            "expected wrong-marker CodecError::Malformed, got {err:?}"
        );
    });
}

fn push_ref_list(bytes: &mut Vec<u8>, version: u8, refs: &[u32]) {
    bytes.extend_from_slice(&0x3000_0002_u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(refs.len()).expect("len").to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(refs.len()).expect("meta").to_le_bytes());
    bytes.extend_from_slice(&if version >= 28 { 16_u32 } else { 0_u32 }.to_le_bytes());
    for reference in refs {
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
}

fn participant_bytes(version: u8, face: u32, edges: &[u32], group: u32, value: u32) -> Vec<u8> {
    let mut bytes = stamped_content(642, version, -1);
    bytes.extend_from_slice(&face.to_le_bytes());
    push_ref_list(&mut bytes, version, edges);
    bytes.extend_from_slice(&group.to_le_bytes());
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes
}

fn group_bytes(version: u8, state: i32, items: &[u32], owner: u32) -> Vec<u8> {
    let mut bytes = content_at(643, version, &[]);
    bytes.extend_from_slice(&state.to_le_bytes());
    push_ref_list(&mut bytes, version, items);
    bytes.extend_from_slice(&owner.to_le_bytes());
    bytes
}

#[test]
fn face_loop_participant_and_group_parse_in_versions_25_and_28() {
    for version in [25_u8, 28_u8] {
        let participant = participant_bytes(version, 0x8000_000b, &[0x8000_000d], 0x8000_000a, 1);
        parse(&participant, |ctx, source| {
            let parsed =
                parse_face_loop_participant(ctx, source, version).expect("participant parses");
            assert!(matches!(
                parsed.kind,
                PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
                    face_item,
                    edge_items,
                    group,
                    value: 1,
                } if face_item.record_ordinal() == Some(10)
                    && edge_items.references().iter().map(|r| r.record_ordinal()).collect::<Vec<_>>() == [Some(12)]
                    && group.record_ordinal() == Some(9)
            ));
        });
        let group = group_bytes(version, -1, &[0x8000_000b, 0x8000_000d], 0x8000_0009);
        parse(&group, |ctx, source| {
            let parsed = parse_face_loop_group(ctx, source, version).expect("group parses");
            assert!(matches!(
                parsed.kind,
                PmDcFeaturePropertyKind::LoftFaceLoopGroup {
                    state: -1,
                    items,
                    owner,
                } if items.references().iter().map(|r| r.record_ordinal()).collect::<Vec<_>>() == [Some(10), Some(12)]
                    && owner.record_ordinal() == Some(8)
            ));
        });
        parse(
            &participant_bytes(version, 0, &[0x8000_000d], 0x8000_000a, 1),
            |ctx, source| {
                assert!(parse_face_loop_participant(ctx, source, version).is_err());
            },
        );
        parse(
            &participant_bytes(version, 0x8000_000b, &[], 0x8000_000a, 1),
            |ctx, source| {
                assert!(parse_face_loop_participant(ctx, source, version).is_err());
            },
        );
        parse(
            &group_bytes(version, 0, &[0x8000_000b, 0x8000_000d], 0x8000_0009),
            |ctx, source| {
                assert!(parse_face_loop_group(ctx, source, version).is_err());
            },
        );
        parse(
            &group_bytes(version, -1, &[], 0x8000_0009),
            |ctx, source| {
                assert!(parse_face_loop_group(ctx, source, version).is_err());
            },
        );
        let mut trailing = group;
        trailing.push(0);
        parse(&trailing, |ctx, source| {
            assert!(parse_face_loop_group(ctx, source, version).is_err());
        });
    }
}

#[test]
fn face_loop_participant_control_checks_symmetric_group_links() {
    use crate::feature::tests::{reference, reference_list, test_label, test_property};
    use crate::record_identity::RecordTypeId;
    use crate::test_support::property_by_reference;

    let label = test_label(20, 0, slots::LOFT_CLASS, &[50, 9]);
    let make_records = |value: u32, group_state: i32, group_items: &[u32], group_owner: u32| {
        let mut participant = test_property(
            8,
            PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
                face_item: reference(11),
                edge_items: reference_list(&[13]),
                group: reference(10),
                value,
            },
        );
        participant.identity.type_id = RecordTypeId::from_bytes(FACE_LOOP_PARTICIPANT_TYPE);
        let mut group = test_property(
            9,
            PmDcFeaturePropertyKind::LoftFaceLoopGroup {
                state: group_state,
                items: reference_list(group_items),
                owner: reference(group_owner),
            },
        );
        group.identity.type_id = RecordTypeId::from_bytes(FACE_LOOP_GROUP_TYPE);
        vec![participant, group]
    };
    let participant_type = type_id_string(FACE_LOOP_PARTICIPANT_TYPE);
    let group_type = type_id_string(FACE_LOOP_GROUP_TYPE);
    let alt_group_type = type_id_string(FACE_LOOP_ALT_GROUP_TYPE);
    let face_type = type_id_string(crate::pmdc::class_offsets::FACE_ITEM_TYPE);
    let edge_type = type_id_string(crate::pmdc::class_offsets::EDGE_ITEM_TYPE);
    let type_at = |ordinal: u32| match ordinal {
        8 => Some(participant_type.as_str()),
        9 => Some(group_type.as_str()),
        10 => Some(face_type.as_str()),
        12 => Some(edge_type.as_str()),
        14 => Some(alt_group_type.as_str()),
        _ => None,
    };

    let valid = make_records(1, -1, &[11, 13], 9);
    assert!(controls::face_loop_participant(
        &label,
        49,
        type_at,
        property_by_reference(&valid)
    ));
    assert!(valid_references(&valid[0], type_at, |_| None));
    assert!(valid_references(&valid[1], type_at, |_| None));

    let mut alt_participant = test_property(
        8,
        PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
            face_item: reference(11),
            edge_items: reference_list(&[13]),
            group: reference(15),
            value: 0,
        },
    );
    alt_participant.identity.type_id = RecordTypeId::from_bytes(FACE_LOOP_PARTICIPANT_TYPE);
    assert!(valid_references(&alt_participant, type_at, |_| None));
    assert!(!controls::face_loop_participant(
        &label,
        49,
        type_at,
        property_by_reference(std::slice::from_ref(&alt_participant))
    ));
    let mut wrong_value_for_group = test_property(
        8,
        PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
            face_item: reference(11),
            edge_items: reference_list(&[13]),
            group: reference(10),
            value: 0,
        },
    );
    wrong_value_for_group.identity.type_id = RecordTypeId::from_bytes(FACE_LOOP_PARTICIPANT_TYPE);
    assert!(!valid_references(&wrong_value_for_group, type_at, |_| None));
    let mut wrong_group_for_loft = test_property(
        8,
        PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
            face_item: reference(11),
            edge_items: reference_list(&[13]),
            group: reference(15),
            value: 1,
        },
    );
    wrong_group_for_loft.identity.type_id = RecordTypeId::from_bytes(FACE_LOOP_PARTICIPANT_TYPE);
    assert!(!valid_references(&wrong_group_for_loft, type_at, |_| None));

    for bad in [
        make_records(2, -1, &[11, 13], 9),
        make_records(1, 0, &[11, 13], 9),
        make_records(1, -1, &[13, 11], 9),
        make_records(1, -1, &[11, 13], 10),
    ] {
        assert!(!controls::face_loop_participant(
            &label,
            49,
            type_at,
            property_by_reference(&bad)
        ));
    }
}
