// SPDX-License-Identifier: Apache-2.0

use super::{PrimaryEnd, PrimaryRead, PrimaryRecords, StopReason};
use crate::test_support::with_decode_context;

mod membership;

fn header(version: u32, embedded: bool) -> Vec<u8> {
    let description = b": TRANSMIT FILE (partition) primary contract";
    let schema = if embedded {
        format!("SCH_999_999_{version}")
    } else {
        format!("SCH_999_{version}")
    };
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description);
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(schema.as_bytes());
    if embedded {
        bytes.extend_from_slice(&250u16.to_be_bytes());
    }
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes
}

fn edge(first: bool, identity: u16) -> Vec<u8> {
    let mut bytes = vec![0, 16];
    if first {
        bytes.push(255);
    }
    bytes.extend_from_slice(&identity.to_be_bytes());
    bytes.extend_from_slice(&u32::MAX.to_be_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&0f64.to_be_bytes());
    for _ in 0..7 {
        bytes.extend_from_slice(&[0, 1]);
    }
    bytes
}

const END: [u8; 4] = [0, 1, 0, 1];

fn group(first: bool, identity: u16, selector: u8) -> Vec<u8> {
    let mut bytes = 90u16.to_be_bytes().to_vec();
    if first {
        bytes.push(255);
    }
    bytes.extend_from_slice(&identity.to_be_bytes());
    bytes.extend_from_slice(&u32::MAX.to_be_bytes());
    bytes.extend_from_slice(&[0, 1, 0, 2, 255, 255, 0, 1, 0, 1]);
    bytes.push(selector);
    bytes.extend_from_slice(&[0, 1]);
    bytes
}

#[test]
fn primary_group_projection_ends_at_its_last_pointer_without_status_bytes() {
    with_decode_context(|_ctx| {
        for version in [11004, 13006] {
            for embedded in [false, true] {
                let mut bytes = header(version, embedded);
                let mut ends = Vec::new();
                for selector in 1..=10u8 {
                    bytes.extend(group(
                        selector == 1 && embedded,
                        u16::from(selector + 2),
                        selector,
                    ));
                    ends.push(bytes.len());
                }
                bytes.extend(END);
                let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
                let groups = parsed.groups();
                assert_eq!(groups.len(), 10);
                for (index, group) in groups.iter().enumerate() {
                    assert_eq!(group.node_id, u32::MAX);
                    assert_eq!(group.references, [1, 2, 32768, 1, 1]);
                    assert_eq!(usize::from(u8::from(group.selector)), index + 1);
                    assert_eq!(group.end, ends[index]);
                    assert_eq!(group.xmt, u32::try_from(index + 3).unwrap());
                }
                assert!(matches!(parsed.end, PrimaryEnd::Terminated { .. }));
                let truncated = PrimaryRecords::read(&bytes[..ends[9] - 1])
                    .unwrap()
                    .unwrap();
                assert_eq!(truncated.groups().len(), 9);
                assert!(matches!(
                    truncated.end,
                    PrimaryEnd::Stopped {
                        reason: StopReason::IncompleteField,
                        ..
                    }
                ));
            }
        }
    });
}

#[test]
fn primary_group_requires_a_part_owner_in_both_group_views() {
    with_decode_context(|_ctx| {
        for version in [11004, 13006] {
            for embedded in [false, true] {
                let mut source_group = group(embedded, 10, 9);
                let owner_at = 10 + usize::from(embedded);
                source_group[owner_at..owner_at + 2].copy_from_slice(&[0, 1]);
                let mut bytes = header(version, embedded);
                bytes.extend(source_group);
                bytes.extend(END);
                let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
                assert_eq!(parsed.records.len(), 1);
                assert!(parsed.groups().is_empty());
                assert!(matches!(
                    parsed.membership_records()[0].kind,
                    crate::records::group::MembershipKind::Other
                ));
                let mut source_group = group(embedded, 10, 9);
                let next_at = owner_at + 2;
                source_group.splice(next_at..next_at + 4, [0, 1]);
                let mut bytes = header(version, embedded);
                bytes.extend(source_group);
                bytes.extend(END);
                let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
                assert_eq!(parsed.groups()[0].references, [1, 2, 1, 1, 1]);
                assert!(matches!(
                    parsed.membership_records()[0].kind,
                    crate::records::group::MembershipKind::Group { .. }
                ));
            }
        }
    });
}

#[test]
fn primary_versions_keep_full_node_ids_and_terminator_suffix() {
    with_decode_context(|_ctx| {
        for version in [11004, 13006] {
            for embedded in [false, true] {
                let mut bytes = header(version, embedded);
                let start = bytes.len();
                bytes.extend(edge(embedded, 11));
                let end = bytes.len();
                bytes.extend(END);
                bytes.extend_from_slice(&[0, 16, 0, 11]);
                let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
                assert_eq!(parsed.records.len(), 1);
                let record = &parsed.records[0];
                assert_eq!(record.definition.kind, 16);
                assert_eq!(u32::from(record.xmt), 11);
                assert_eq!(record.range, start..end);
                assert_eq!(record.identity_at, start + 2 + usize::from(embedded));
                assert_eq!(&bytes[record.fields[0].clone()], &u32::MAX.to_be_bytes());
                assert_eq!(
                    parsed.end,
                    PrimaryEnd::Terminated {
                        terminator: end..end + 4,
                        suffix: end + 4..end + 8
                    }
                );
            }
        }
    });
}

#[test]
fn primary_first_use_and_variable_fields_own_payload_tags() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        bytes.extend(edge(true, 11));
        let array_start = bytes.len();
        let mut payload = edge(false, 22);
        while !payload.len().is_multiple_of(4) {
            payload.push(0);
        }
        bytes.extend_from_slice(&[0, 82, 255]);
        bytes.extend_from_slice(&u32::try_from(payload.len() / 4).unwrap().to_be_bytes());
        bytes.extend_from_slice(&[0, 30]);
        bytes.extend_from_slice(&payload);
        let array_end = bytes.len();
        bytes.extend(edge(false, 12));
        let end = bytes.len();
        bytes.extend(END);
        let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert_eq!(
            parsed
                .records
                .iter()
                .map(|record| record.definition.kind)
                .collect::<Vec<_>>(),
            [16, 82, 16]
        );
        assert_eq!(parsed.records[1].range, array_start..array_end);
        assert_eq!(parsed.records[2].identity_at, array_end + 2);
        assert_eq!(parsed.records[2].range.end, end);
        for truncated in array_start + 1..array_end {
            let partial = PrimaryRecords::read(&bytes[..truncated]).unwrap().unwrap();
            assert_eq!(partial.records.len(), 1);
            assert!(
                matches!(partial.end, PrimaryEnd::Stopped { offset, .. } if offset == array_start)
            );
        }
    });
}

#[test]
fn primary_schema_edit_does_not_copy_omitted_tail() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        let start = bytes.len();
        bytes.extend_from_slice(&[0, 16, 1, b'C', b'Z', 0, 11]);
        bytes.extend_from_slice(&u32::MAX.to_be_bytes());
        let first_end = bytes.len();
        bytes.extend_from_slice(&[0, 16, 0, 12]);
        bytes.extend_from_slice(&7u32.to_be_bytes());
        bytes.extend(END);
        let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert_eq!(parsed.records.len(), 2);
        assert_eq!(parsed.records[0].range, start..first_end);
        assert_eq!(parsed.records[0].fields.len(), 1);
        assert_eq!(parsed.records[1].fields.len(), 1);
        assert!(matches!(parsed.end, PrimaryEnd::Terminated { .. }));
    });
}

#[test]
fn primary_new_nontransmitted_variable_field_still_has_a_count() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        bytes.extend_from_slice(&[0, 250, 1, 3]);
        bytes.extend_from_slice(b"NEW");
        bytes.push(4);
        bytes.extend_from_slice(b"Node");
        bytes.push(6);
        bytes.extend_from_slice(b"hidden");
        bytes.extend_from_slice(&[0, 0, 0, 2, 1, b'd', 0]);
        bytes.extend_from_slice(&123u32.to_be_bytes());
        bytes.extend_from_slice(&[0, 11]);
        let end = bytes.len();
        bytes.extend(END);
        let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.records[0].variable_length, Some(123));
        assert_eq!(parsed.records[0].fields.len(), 1);
        assert_eq!(parsed.records[0].fields[0], end..end);
        assert!(matches!(parsed.end, PrimaryEnd::Terminated { .. }));
    });
}

#[test]
fn primary_duplicate_identity_keeps_both_physical_records() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        bytes.extend(edge(true, 11));
        bytes.extend(edge(false, 11));
        bytes.extend(END);
        let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert_eq!(parsed.records.len(), 2);
        assert_eq!(parsed.records[0].xmt, parsed.records[1].xmt);
        assert_eq!(parsed.records[0].range.end, parsed.records[1].range.start);
    });
}

#[test]
fn primary_missing_terminator_keeps_prefix_and_deltas_is_not_primary() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        bytes.extend(edge(true, 11));
        let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(
            parsed.end,
            PrimaryEnd::Stopped {
                offset: bytes.len(),
                reason: StopReason::MissingTerminator
            }
        );
        let mut deltas = header(13006, true);
        let at = deltas
            .windows(11)
            .position(|w| w == b"(partition)")
            .unwrap();
        deltas[at..at + 11].copy_from_slice(b"(deltas)   ");
        assert!(PrimaryRecords::read(&deltas).unwrap().is_none());
    });
}

#[test]
fn primary_extended_identity_is_not_a_first_use_escape() {
    with_decode_context(|_ctx| {
        let compact = edge(false, 11);
        let mut bytes = header(13006, false);
        bytes.extend_from_slice(&compact[..2]);
        bytes.extend_from_slice(&[255, 254, 0, 1]);
        bytes.extend_from_slice(&compact[4..]);
        let end = bytes.len();
        bytes.extend(END);
        let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(u32::from(parsed.records[0].xmt), 32_769);
        assert_eq!(parsed.records[0].range.end, end);
        assert!(matches!(parsed.end, PrimaryEnd::Terminated { .. }));
    });
}

#[test]
fn primary_hvec_uses_three_double_values_per_element() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        bytes.extend_from_slice(&[0, 41, 255]);
        bytes.extend_from_slice(&2u32.to_be_bytes());
        bytes.extend_from_slice(&[0, 11, b'T']);
        for value in 0..6 {
            bytes.extend_from_slice(&f64::from(value).to_be_bytes());
        }
        let end = bytes.len();
        bytes.extend(END);
        let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.records[0].range.end, end);
        assert_eq!(parsed.records[0].fields[1].len(), 48);
        assert!(matches!(parsed.end, PrimaryEnd::Terminated { .. }));
    });
}

#[test]
fn primary_unknown_scalar_stops_without_resynchronizing() {
    with_decode_context(|_ctx| {
        for scalar in *b"qt" {
            let mut bytes = header(13006, true);
            bytes.extend(edge(true, 11));
            let start = bytes.len();
            bytes.extend_from_slice(&[0, 250, 1, 3]);
            bytes.extend_from_slice(b"NEW");
            bytes.push(4);
            bytes.extend_from_slice(b"Node");
            bytes.push(6);
            bytes.extend_from_slice(b"opaque");
            bytes.extend_from_slice(&[0, 0, 0, 1, 1, scalar, 0, 12]);
            bytes.extend(edge(false, 13));
            bytes.extend(END);
            let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
            assert_eq!(parsed.records.len(), 1);
            assert_eq!(
                parsed.end,
                PrimaryEnd::Stopped {
                    offset: start,
                    reason: StopReason::UnsupportedScalar
                }
            );
        }
    });
}

#[test]
fn primary_empty_unknown_scalar_array_needs_no_scalar_width() {
    with_decode_context(|_ctx| {
        for scalar in *b"qt" {
            let mut bytes = header(13006, true);
            let start = bytes.len();
            bytes.extend_from_slice(&[0, 250, 1, 3]);
            bytes.extend_from_slice(b"NEW");
            bytes.push(4);
            bytes.extend_from_slice(b"Node");
            bytes.push(6);
            bytes.extend_from_slice(b"opaque");
            bytes.extend_from_slice(&[0, 0, 0, 2, 1, scalar, 1]);
            bytes.extend_from_slice(&0u32.to_be_bytes());
            bytes.extend_from_slice(&[0, 12]);
            let end = bytes.len();
            bytes.extend(group(true, 13, 4));
            bytes.extend(END);
            let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
            assert_eq!(parsed.records.len(), 2);
            assert_eq!(parsed.records[0].range, start..end);
            assert_eq!(parsed.records[0].fields[0], end..end);
            assert_eq!(parsed.groups().len(), 1);
            assert!(matches!(parsed.end, PrimaryEnd::Terminated { .. }));
        }
    });
}

#[test]
fn primary_partition_description_needs_no_suffix() {
    with_decode_context(|_ctx| {
        let description = b": TRANSMIT FILE (partition)";
        let original = header(13006, true);
        let old_length =
            usize::try_from(cadmpeg_core::decode::View::u32_be_at(&original, 2).unwrap()).unwrap();
        let mut bytes = b"PS".to_vec();
        bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
        bytes.extend(description);
        bytes.extend_from_slice(&original[6 + old_length..]);
        bytes.extend(group(true, 11, 4));
        bytes.extend(END);
        let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.groups().len(), 1);
        assert!(matches!(parsed.end, PrimaryEnd::Terminated { .. }));
    });
}

#[test]
fn primary_empty_tag_values_preserves_following_group() {
    with_decode_context(|_ctx| {
        for version in [11004, 13006] {
            for embedded in [false, true] {
                let mut bytes = header(version, embedded);
                bytes.extend_from_slice(&[0, 88]);
                if embedded {
                    bytes.push(255);
                }
                bytes.extend_from_slice(&0u32.to_be_bytes());
                bytes.extend_from_slice(&[0, 2]);
                bytes.extend(group(embedded, 3, 4));
                bytes.extend(END);
                let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
                assert_eq!(parsed.records.len(), 2);
                assert!(parsed.records[0].fields[0].is_empty());
                assert_eq!(parsed.groups().len(), 1);
                assert!(matches!(parsed.end, PrimaryEnd::Terminated { .. }));
            }
        }
    });
}

#[test]
fn primary_zero_field_edit_owns_empty_instances() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        let start = bytes.len();
        bytes.extend_from_slice(&[0, 16, 0, b'Z', 0, 11, 0, 16, 0, 12]);
        let end = bytes.len();
        bytes.extend(END);
        let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert_eq!(parsed.records.len(), 2);
        assert_eq!(parsed.records[0].range, start..start + 6);
        assert_eq!(parsed.records[1].range, start + 6..end);
        assert!(parsed.records.iter().all(|record| record.fields.is_empty()));
        assert!(matches!(parsed.end, PrimaryEnd::Terminated { .. }));
        let (definition, declaration_end) = super::super::tests::read(&bytes[start..], 0)
            .unwrap()
            .unwrap();
        assert!(definition.fields.is_empty());
        assert_eq!(declaration_end, 4);
    });
}

fn carrier_stream(token: &str, body: &[u8]) -> Vec<u8> {
    crate::test_support::carrier::stream(token, body)
}

#[test]
fn the_transmit_reading_does_not_accept_the_carrier_header() {
    use crate::test_support::carrier;
    let stream = carrier_stream(carrier::TOKEN_SOLID, &carrier::typed_nodes());
    assert!(PrimaryRecords::read(&stream).unwrap().is_none());
}

#[test]
fn the_transmit_reading_rejects_base_11000() {
    let mut bytes = header(11000, true);
    bytes.extend_from_slice(&END);
    assert!(PrimaryRecords::read(&bytes).unwrap().is_none());
}

#[test]
fn an_unestablished_transmit_base_is_reported_without_framing() {
    for (base, embedded) in [
        (10000_u32, false),
        (26000, false),
        (35102, false),
        (14000, true),
        (99999, true),
    ] {
        let mut bytes = header(base, embedded);
        let body_offset = bytes.len();
        bytes.extend_from_slice(&END);
        assert_eq!(
            PrimaryRecords::read_source(&bytes).unwrap(),
            PrimaryRead::UnestablishedBase {
                base,
                body_offset,
                embedded,
            },
            "{base}"
        );
        assert!(
            PrimaryRecords::read(&bytes).unwrap().is_none(),
            "{base} still returns no records"
        );
    }
}

#[test]
fn a_direct_unestablished_schema_frames_with_the_assumed_field_lists() {
    use crate::records::{AssumedFieldLists, AssumedSchema};
    with_decode_context(|_ctx| {
        for (schema, lists) in [
            (12102_u32, AssumedFieldLists::V11004),
            (31001, AssumedFieldLists::V30100),
        ] {
            let mut bytes = header(schema, false);
            bytes.extend(edge(false, 11));
            bytes.extend_from_slice(&END);
            let PrimaryRead::Framed(parsed) = PrimaryRecords::read_source(&bytes).unwrap() else {
                panic!("{schema} frames with the assumed lists");
            };
            assert!(parsed.is_complete());
            assert_eq!(parsed.records.len(), 1, "{schema}");
            assert_eq!(parsed.records[0].definition.kind, 16);
            assert_eq!(
                parsed.assumed_schema(),
                Some(AssumedSchema { schema, lists }),
                "{schema}"
            );
        }
    });
}

#[test]
fn a_schema_16100_list_frames_with_the_schema_30100_list_layout() {
    use crate::records::{AssumedFieldLists, AssumedSchema};
    with_decode_context(|_ctx| {
        let mut bytes = header(16100, false);
        bytes.extend_from_slice(&70u16.to_be_bytes());
        bytes.extend_from_slice(&3u16.to_be_bytes());
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes.extend_from_slice(&[4, 1]);
        for pointer in [2u16, 1, 1] {
            bytes.extend_from_slice(&pointer.to_be_bytes());
        }
        for value in [1u32, 20, 1] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        for pointer in [9u16, 9] {
            bytes.extend_from_slice(&pointer.to_be_bytes());
        }
        bytes.extend_from_slice(&END);
        let PrimaryRead::Framed(parsed) = PrimaryRecords::read_source(&bytes).unwrap() else {
            panic!("schema 16100 frames with the assumed lists");
        };
        assert!(parsed.is_complete());
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.records[0].definition.kind, 70);
        assert_eq!(
            parsed.assumed_schema(),
            Some(AssumedSchema {
                schema: 16100,
                lists: AssumedFieldLists::V16100,
            })
        );
    });
}

fn be_words(bytes: &mut Vec<u8>, words: &[u16]) {
    for word in words {
        bytes.extend_from_slice(&word.to_be_bytes());
    }
}

/// A schema-26105 REGION node at `identity` whose `owner` names `owner`.
fn region_26105(identity: u16, owner: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    be_words(&mut bytes, &[19, identity]);
    bytes.extend_from_slice(&7u32.to_be_bytes());
    be_words(&mut bytes, &[1; 5]);
    bytes.push(b'S');
    be_words(&mut bytes, &[owner]);
    bytes
}

#[test]
fn a_schema_26105_stream_frames_its_part_list_with_the_assumed_list() {
    use crate::records::{AssumedFieldLists, AssumedSchema};
    with_decode_context(|_ctx| {
        let mut bytes = header(26105, false);
        be_words(&mut bytes, &[176]);
        bytes.extend_from_slice(&1u32.to_be_bytes());
        be_words(&mut bytes, &[2]);
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(&0u32.to_be_bytes());
        be_words(&mut bytes, &[1, 1, 3]);
        bytes.extend(region_26105(3, 2));
        bytes.extend_from_slice(&END);
        let PrimaryRead::Framed(parsed) = PrimaryRecords::read_source(&bytes).unwrap() else {
            panic!("schema 26105 frames with its field lists");
        };
        assert!(parsed.is_complete());
        let nodes: Vec<_> = parsed.nodes().collect();
        assert_eq!(
            nodes
                .iter()
                .map(super::node::Node::kind)
                .collect::<Vec<_>>(),
            [176, 19]
        );
        assert_eq!(nodes[0].integer("n_entries"), Some(1));
        assert_eq!(nodes[0].pointer_list("entries"), Some(vec![3]));
        assert_eq!(nodes[1].integer("node_id"), Some(7));
        assert_eq!(nodes[1].char("type"), Some(b'S'));
        assert_eq!(nodes[1].pointer("owner"), Some(nodes[0].index()));
        assert_eq!(
            parsed.assumed_schema(),
            Some(AssumedSchema {
                schema: 26105,
                lists: AssumedFieldLists::V26105,
            })
        );
    });
}

#[test]
fn a_schema_26105_stream_of_declared_lists_assumes_no_list() {
    with_decode_context(|_ctx| {
        let mut bytes = header(26105, false);
        bytes.extend(region_26105(2, 1));
        bytes.extend_from_slice(&END);
        let PrimaryRead::Framed(parsed) = PrimaryRecords::read_source(&bytes).unwrap() else {
            panic!("schema 26105 frames with its field lists");
        };
        assert!(parsed.is_complete());
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.assumed_schema(), None);
    });
}

#[test]
fn a_schema_30000_assembly_frames_without_mesh_offset_data() {
    use crate::records::{AssumedFieldLists, AssumedSchema};
    with_decode_context(|_ctx| {
        let assembly = |identity: u16| {
            let mut bytes = Vec::new();
            be_words(&mut bytes, &[10, identity]);
            bytes.extend_from_slice(&9u32.to_be_bytes());
            be_words(&mut bytes, &[1; 9]);
            bytes.extend_from_slice(&1000f64.to_be_bytes());
            bytes.extend_from_slice(&1e-8f64.to_be_bytes());
            be_words(&mut bytes, &[1, 1, 1]);
            bytes.push(1);
            be_words(&mut bytes, &[1]);
            bytes.push(1);
            be_words(&mut bytes, &[1]);
            bytes
        };
        let mut bytes = header(30000, false);
        bytes.extend(assembly(2));
        bytes.extend_from_slice(&END);
        let PrimaryRead::Framed(parsed) = PrimaryRecords::read_source(&bytes).unwrap() else {
            panic!("schema 30000 frames with its field lists");
        };
        assert!(parsed.is_complete());
        let node = parsed.nodes().next().unwrap();
        assert_eq!(node.kind(), 10);
        assert_eq!(node.integer("highest_node_id"), Some(9));
        assert_eq!(node.real("res_size"), Some(1000.0));
        assert_eq!(node.byte("type"), Some(1));
        assert_eq!(parsed.assumed_schema(), None);

        let mut bytes = header(30000, false);
        bytes.extend(assembly(2));
        be_words(&mut bytes, &[185, 3]);
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&0f64.to_be_bytes());
        be_words(&mut bytes, &[1]);
        bytes.extend_from_slice(&END);
        let PrimaryRead::Framed(parsed) = PrimaryRecords::read_source(&bytes).unwrap() else {
            panic!("schema 30000 frames a polyline with the schema-30100 list");
        };
        assert_eq!(parsed.records.len(), 2);
        assert_eq!(
            parsed.assumed_schema(),
            Some(AssumedSchema {
                schema: 30000,
                lists: AssumedFieldLists::V30000,
            })
        );
    });
}

#[test]
fn a_direct_schema_that_misses_its_terminator_under_the_assumed_lists_is_unestablished() {
    with_decode_context(|_ctx| {
        let mut bytes = header(12102, false);
        let body_offset = bytes.len();
        bytes.extend(edge(false, 11));
        assert_eq!(
            PrimaryRecords::read_source(&bytes).unwrap(),
            PrimaryRead::UnestablishedBase {
                base: 12102,
                body_offset,
                embedded: false,
            }
        );
    });
}

/// One planar sheet face bounded by a closed circular edge.
fn closed_sheet() -> crate::test_support::xt_nodes::XtNodes {
    let mut nodes = crate::test_support::xt_nodes::XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 30, 30, 50, 1, 40, true)
        .edge(40, 30, 70)
        .vertex(50, 30, 60)
        .point(60, [1.0, 0.0, 0.0])
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .circle(70, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0);
    nodes
}

/// A transmit stream of `nodes` described by `description`.
fn described(description: &str, nodes: &crate::test_support::xt_nodes::XtNodes) -> Vec<u8> {
    let schema = b"SCH_999_999_13006";
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description.as_bytes());
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(schema);
    bytes.extend_from_slice(&nodes.stream_body());
    bytes
}

#[test]
fn a_sheet_of_complete_base_records_frames_to_its_terminator() {
    let bytes = described(
        ": TRANSMIT FILE (partition) primary contract",
        &closed_sheet(),
    );
    let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
    assert!(parsed.is_terminated());
    assert_eq!(parsed.nodes().count(), 11);
    let body = parsed.nodes().find(|node| node.kind() == 12).unwrap();
    assert_eq!(body.byte("body_type"), Some(3));
    assert_eq!(body.pointer("shell"), Some(901));
    assert_eq!(body.pointer("region"), Some(902));
}

#[test]
fn a_description_without_a_body_role_frames_and_a_deltas_description_does_not() {
    let nodes = closed_sheet();
    let unnamed = described("feature input sketch", &nodes);
    let parsed = PrimaryRecords::read(&unnamed).unwrap().unwrap();
    assert!(parsed.is_terminated());
    assert_eq!(parsed.nodes().count(), 11);
    assert!(PrimaryRecords::read(&described(
        ": TRANSMIT FILE (deltas) primary contract",
        &nodes
    ))
    .unwrap()
    .is_none());
}

#[test]
fn geometric_owner_base_fields_keep_both_geometry_links() {
    use crate::test_support::parasolid::sequence::{sequence_of, F};

    let (bytes, _) = sequence_of(&[(141, 2, vec![F::P(3), F::P(4), F::P(5), F::P(6)])]);
    let parsed = PrimaryRecords::read(&bytes).unwrap().unwrap();
    assert!(parsed.is_terminated());
    let node = parsed.nodes().next().unwrap();
    assert_eq!(node.kind(), 141);
    assert_eq!(node.pointer("owner"), Some(3));
    assert_eq!(node.pointer("next"), Some(4));
    assert_eq!(node.pointer("previous"), Some(5));
    assert_eq!(node.pointer("shared_geometry"), Some(6));
}
