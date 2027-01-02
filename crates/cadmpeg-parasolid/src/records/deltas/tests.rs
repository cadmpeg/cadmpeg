// SPDX-License-Identifier: Apache-2.0
use super::node::DeltasNode;
use super::{DeltasEnd, DeltasRecords, EventContent, StopReason};
use crate::records::instance::FieldValue;
use crate::test_support::{encoded_xmt, owned_deltas, test_pmarks, with_decode_context};
use cadmpeg_core::serde_erase::json;

#[test]
fn all_documented_body_plans_share_first_and_ordinary_field_boundaries() {
    for form in [27, 29, 33, 34, 35, 36] {
        let (declaration, ordinary, fields) = owned_deltas::body(form);
        let mut bytes = test_pmarks::prefix(1);
        let first_start = bytes.len();
        bytes.extend(&declaration);
        bytes.extend_from_slice(&ordinary[2..]);
        let ordinary_start = bytes.len();
        bytes.extend(&ordinary);
        bytes.extend(test_pmarks::TERMINATOR);
        let expected_end = bytes.len();
        bytes.extend([0xde, 0xad, 0, 12, 255]);
        with_decode_context(|_ctx| {
            let owner = DeltasRecords::read(&bytes).unwrap();
            assert_eq!(owner.definitions().len(), 3);
            assert_eq!(owner.census().instance_count(), 2);
            assert_eq!(owner.suffix(), expected_end..bytes.len());
            assert_eq!(owner.census().bytes_decoded(), expected_end);
            for (event, start, identity) in [
                (
                    &owner.events()[2],
                    first_start,
                    first_start + declaration.len(),
                ),
                (&owner.events()[3], ordinary_start, ordinary_start + 2),
            ] {
                let EventContent::Instance(instance) = event.content() else {
                    panic!("instance");
                };
                assert_eq!(event.range().start, start);
                assert_eq!(instance.identity_at(), identity);
                assert_eq!(instance.definition().plan().fields.len(), usize::from(form));
                let mut at = identity + 2;
                for ((span, descriptor), (name, width)) in instance
                    .fields()
                    .iter()
                    .zip(&instance.definition().plan().fields)
                    .zip(&fields)
                {
                    assert_eq!(descriptor.name.as_str(), *name);
                    assert_eq!(*span, at..at + width);
                    at += width;
                }
                assert_eq!(at, event.range().end);
            }
            let (EventContent::Instance(first), EventContent::Instance(second)) =
                (owner.events()[2].content(), owner.events()[3].content())
            else {
                panic!("instances");
            };
            assert!(std::ptr::eq(first.definition(), second.definition()));
        });
    }
}

#[test]
fn incomplete_first_use_commits_neither_definition_nor_instance() {
    let prefix = test_pmarks::prefix(1);
    let bytes = owned_deltas::body_stream(36);
    for end in prefix.len() + 1..bytes.len() {
        with_decode_context(|_ctx| {
            let owner = DeltasRecords::read(&bytes[..end]).unwrap();
            assert_eq!(owner.definitions().len(), 2, "end {end}");
            assert_eq!(owner.events().len(), 2, "end {end}");
            assert_eq!(owner.suffix(), prefix.len()..end);
        });
    }
}

#[test]
fn prefix_is_transactional_and_preserves_complete_header() {
    let bytes = test_pmarks::prefix(1);
    for end in test_pmarks::header().len()..bytes.len() {
        with_decode_context(|_ctx| {
            let owner = DeltasRecords::read(&bytes[..end]).unwrap();
            assert_eq!(owner.events().len(), 1);
            assert!(owner.definitions().is_empty());
            assert_eq!(owner.suffix(), test_pmarks::header().len()..end);
        });
    }
}

#[test]
fn no_resynchronization_or_reference_based_ownership_after_a_stop() {
    for gap in [vec![0xde, 0xad], vec![0, 1, 0, 1], test_pmarks::packet()] {
        let mut bytes = test_pmarks::prefix(1);
        let closed = gap.starts_with(&test_pmarks::TERMINATOR);
        let stop = bytes.len() + if closed { 4 } else { 0 };
        bytes.extend(gap);
        let (declaration, ordinary, _) = owned_deltas::body(36);
        bytes.extend(declaration);
        bytes.extend(&ordinary[2..]);
        with_decode_context(|_ctx| {
            let owner = DeltasRecords::read(&bytes).unwrap();
            assert_eq!(
                owner.end(),
                &DeltasEnd::Stopped {
                    offset: stop,
                    reason: if closed {
                        StopReason::InvalidMap
                    } else {
                        StopReason::UnsupportedPacket
                    }
                }
            );
            assert_eq!(owner.events().len(), if closed { 3 } else { 2 });
            assert_eq!(owner.suffix(), stop..bytes.len());
        });
    }
}

#[test]
fn headerless_and_unsupported_bases_own_no_bytes() {
    let (declaration, ordinary, _) = owned_deltas::body(36);
    let mut headerless = declaration;
    headerless.extend(&ordinary[2..]);
    let mut unsupported = owned_deltas::body_stream(36);
    let at = unsupported.windows(5).position(|w| w == b"13006").unwrap();
    unsupported[at..at + 5].copy_from_slice(b"11004");
    for bytes in [headerless, unsupported] {
        with_decode_context(|_ctx| {
            let owner = DeltasRecords::read(&bytes).unwrap();
            assert!(owner.events().is_empty());
            assert_eq!(owner.suffix(), 0..bytes.len());
        });
    }
}

#[test]
fn positive_integer_and_status_admission_are_independent() {
    let prefix = test_pmarks::prefix(1);
    let region = owned_deltas::region(7, 3, b'S');
    for (at, width, replacement, admitted) in [
        (3, 2, vec![0, 0], false),
        (3, 2, vec![0, 1], false),
        (3, 2, vec![0xff, 0xff, 0, 0], false),
        (3, 2, vec![0xff, 0xff, 0, 1], true),
        (3, 2, vec![0x80, 0, 0, 1], false),
        (3, 2, vec![0x80, 0x01, 0, 1], true),
        (9, 2, vec![0, 0], false),
        (9, 2, vec![0, 1], true),
        (9, 2, vec![0xff, 0xff, 0, 0], false),
        (9, 2, vec![0xff, 0xff, 0, 1], true),
        (11, 1, vec![0], true),
        (11, 1, vec![1], true),
        (11, 1, vec![2], false),
    ] {
        let mut changed = region.clone();
        changed.splice(at..at + width, replacement);
        let mut bytes = prefix.clone();
        bytes.extend(changed);
        let bytes = test_pmarks::complete(bytes);
        with_decode_context(|_ctx| {
            let owner = DeltasRecords::read(&bytes).unwrap();
            assert_eq!(owner.census().instance_count(), usize::from(admitted));
            assert_eq!(
                owner.suffix().start,
                if admitted { bytes.len() } else { prefix.len() }
            );
        });
    }
}

#[test]
fn counted_opaque_fields_own_embedded_schema_and_record_markers() {
    let mut payload = test_pmarks::complete(owned_deltas::body_stream(36));
    payload.extend([0, 19, 255, 0, 3]);
    let mut bytes = test_pmarks::prefix(1);
    bytes.extend([0, 84, 255]);
    bytes.extend(u32::try_from(payload.len()).unwrap().to_be_bytes());
    bytes.extend([0, 9]);
    bytes.extend(payload);
    let bytes = test_pmarks::complete(bytes);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert_eq!(owner.census().instance_count(), 1);
        assert_eq!(owner.definitions().last().unwrap().plan().kind, 84);
        assert_eq!(owner.end(), &DeltasEnd::Complete);
    });
}

#[test]
fn deltas_tag_values_are_references_with_a_status_byte() {
    let mut bytes = test_pmarks::prefix(1);
    bytes.extend([0, 88, 255]);
    let mut primary = 2_u32.to_be_bytes().to_vec();
    primary.extend([0, 9]);
    bytes.extend(&primary);
    for (target, status) in [(7, 1), (40_000, 0)] {
        bytes.extend(encoded_xmt(target));
        bytes.push(status);
        primary.extend(encoded_xmt(target));
    }
    let bytes = test_pmarks::complete(bytes);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert_eq!(owner.end(), &DeltasEnd::Complete);
        let node = owner
            .events()
            .iter()
            .find_map(|event| DeltasNode::of_event(&bytes, event))
            .unwrap();
        assert_eq!(node.kind(), 88);
        let values: Vec<_> = node
            .values("values")
            .unwrap()
            .into_iter()
            .map(|value| match value {
                FieldValue::Tag { target, status } => (target.get(), status),
                other => panic!("a tag field holds {other:?}"),
            })
            .collect();
        assert_eq!(values, [(7, true), (40_000, false)]);
        assert_eq!(node.primary_encoding().unwrap(), primary);
    });
}

#[test]
fn custom_type_metadata_and_identifier_values_do_not_change_boundaries() {
    let mut prefix = test_pmarks::prefix(1);
    let maximum = test_pmarks::header().len() - 6;
    prefix[maximum..maximum + 2].copy_from_slice(&500u16.to_be_bytes());
    let declaration = b"\0\xf0\x01\x07MY_KIND\x06custom\x05value\0\0\0\x01\x01d";
    for identity in [2u16, 32000] {
        let mut bytes = prefix.clone();
        bytes.extend(declaration);
        bytes.extend(identity.to_be_bytes());
        bytes.extend(u32::MAX.to_be_bytes());
        let first_end = bytes.len();
        bytes.extend([0, 240]);
        bytes.extend((identity + 1).to_be_bytes());
        bytes.extend(7u32.to_be_bytes());
        let instance_end = bytes.len();
        let bytes = test_pmarks::complete(bytes);
        with_decode_context(|_ctx| {
            let owner = DeltasRecords::read(&bytes).unwrap();
            assert_eq!(owner.census().instance_count(), 2);
            let plan = owner.definitions()[2].plan();
            assert_eq!(plan.custom_name.as_deref(), Some("MY_KIND"));
            assert_eq!(plan.custom_description.as_deref(), Some("custom"));
            assert_eq!(owner.events()[2].range(), prefix.len()..first_end);
            assert_eq!(owner.events()[3].range(), first_end..instance_end);
        });
    }
}

#[test]
fn plain_base_header_and_explicit_base_edits_use_the_same_prefix_fields() {
    let original = test_pmarks::prefix(1);
    let header_end = test_pmarks::header().len();
    let pmark_at = header_end + 15;
    let mut plain = b"PS".to_vec();
    for text in [b"Transmit (deltas)".as_slice(), b"SCH_3501171_13006"] {
        plain.extend(u32::try_from(text.len()).unwrap().to_be_bytes());
        plain.extend(text);
    }
    plain.extend(0u32.to_be_bytes());
    plain.extend([0, 3]);
    plain.extend(&original[header_end + 3..pmark_at]);
    plain.extend([0, 4]);
    plain.extend(&original[pmark_at + 3..]);
    let mut edited = original.clone();
    edited.splice(
        pmark_at + 2..pmark_at + 3,
        [
            10, b'C', b'C', b'C', b'C', b'C', b'C', b'C', b'C', b'C', b'C', b'Z',
        ],
    );
    edited.splice(header_end + 2..header_end + 3, [2, b'C', b'C', b'Z']);
    for bytes in [original, plain, edited] {
        let bytes = test_pmarks::complete(bytes);
        with_decode_context(|_ctx| {
            let owner = DeltasRecords::read(&bytes).unwrap();
            assert_eq!(owner.events().len(), 6);
            assert_eq!(owner.definitions().len(), 2);
            assert_eq!(owner.end(), &DeltasEnd::Complete);
            let EventContent::PartitionPrefix(state) = owner.events()[1].content() else {
                panic!("prefix");
            };
            let value = json::to_value(state).unwrap();
            assert_eq!(value["partition"]["xmt"], 49947);
            assert_eq!(value["current_pmark"]["xmt"], 49948);
            assert_eq!(value["current_pmark"]["identifier"], 0x1234_5678u32);
        });
    }
}

fn assert_stop(
    bytes: &[u8],
    offset: usize,
    reason: StopReason,
    instances: usize,
    definitions: usize,
) {
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(bytes).unwrap();
        assert_eq!(owner.end(), &DeltasEnd::Stopped { offset, reason });
        assert_eq!(owner.suffix(), offset..bytes.len());
        assert_eq!(owner.census().instance_count(), instances);
        assert_eq!(owner.definitions().len(), definitions);
        assert_eq!(
            owner
                .events()
                .iter()
                .map(|event| event.range().len())
                .sum::<usize>(),
            offset
        );
    });
}

fn map_start() -> Vec<u8> {
    let mut bytes = test_pmarks::prefix(1);
    bytes.extend(test_pmarks::TERMINATOR);
    bytes
}

#[test]
fn owner_rejects_non_deltas_description_at_its_own_boundary() {
    let mut bytes = test_pmarks::complete(test_pmarks::prefix(1));
    let at = bytes
        .windows(8)
        .position(|window| window == b"(deltas)")
        .unwrap();
    bytes[at..at + 8].copy_from_slice(b"(deltaz)");
    assert_stop(&bytes, 0, StopReason::InvalidHeader, 0, 0);
}

#[test]
fn enclosure_requires_closed_sections_and_its_exact_end_form() {
    let prefix = test_pmarks::prefix(1);
    assert_stop(&prefix, prefix.len(), StopReason::UnclosedSection, 0, 2);
    let mut bytes = map_start();
    assert_stop(&bytes, bytes.len(), StopReason::MissingSection, 0, 2);
    let map = bytes.len();
    bytes.extend(test_pmarks::EMPTY_MAP);
    assert_stop(&bytes, map, StopReason::UnclosedSection, 0, 2);
    bytes.extend(test_pmarks::TERMINATOR);
    assert_stop(&bytes, bytes.len(), StopReason::MissingSection, 0, 2);
    let final_at = bytes.len();
    bytes.extend(test_pmarks::TERMINATOR);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert_eq!(owner.end(), &DeltasEnd::Complete);
        assert!(matches!(
            owner.events().last().unwrap().content(),
            EventContent::Metadata(super::Metadata::FinalTerminator)
        ));
    });
    bytes.push(0);
    assert_stop(&bytes, final_at, StopReason::UnsupportedPacket, 0, 2);
}

#[test]
fn maps_require_canonical_entries_and_bounded_kinds() {
    let prefix = map_start();
    let start = prefix.len();
    for (map, reason) in [
        (vec![0, 0], StopReason::InvalidMap),
        (vec![255, 255, 0, 0], StopReason::InvalidMap),
        (vec![128, 0, 0, 1], StopReason::InvalidMap),
        (vec![0, 2, 0, 1], StopReason::InvalidMap),
        (vec![0, 2, 0, 240], StopReason::InvalidMap),
    ] {
        let mut bytes = prefix.clone();
        bytes.extend(map);
        bytes.extend(test_pmarks::TERMINATOR);
        bytes.extend(test_pmarks::TERMINATOR);
        assert_stop(&bytes, start, reason, 0, 2);
    }
    let map = [0xff, 0xff, 0, 1, 0, 2, 0, 7, 0, 239, 0, 1, 0, 0, 0x7f, 0xff];
    for end in 0..map.len() {
        let mut bytes = prefix.clone();
        bytes.extend(&map[..end]);
        assert_stop(
            &bytes,
            start,
            if end == 0 {
                StopReason::MissingSection
            } else {
                StopReason::InvalidMap
            },
            0,
            2,
        );
    }
    let mut bytes = prefix;
    bytes.extend(map);
    for tail in [vec![], vec![0], vec![0, 1], vec![0, 1, 0]] {
        let mut truncated = bytes.clone();
        truncated.extend(tail);
        assert_stop(&truncated, start, StopReason::UnclosedSection, 0, 2);
    }
    bytes.extend(test_pmarks::TERMINATOR);
    bytes.extend(test_pmarks::TERMINATOR);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert_eq!(owner.end(), &DeltasEnd::Complete);
        let EventContent::Metadata(super::Metadata::Map {
            entries,
            terminal_bytes,
        }) = owner.events()[3].content()
        else {
            panic!("map");
        };
        assert_eq!(
            json::to_value(entries).unwrap(),
            cadmpeg_core::json!([[32768, 2], [7, 239]])
        );
        assert_eq!(<[u8; 4]>::from(*terminal_bytes), [0, 0, 0x7f, 0xff]);
    });
}

#[test]
fn a_map_ends_with_four_retained_bytes_after_its_null_xmt() {
    for tail in [
        [0, 0, 0xb8, 0x60],
        [0, 3, 0x69, 0xe7],
        [0x80, 0, 0, 0],
        [0xff, 0xff, 0xff, 0xff],
    ] {
        let mut bytes = map_start();
        bytes.extend([0, 2, 0, 7, 0, 1]);
        bytes.extend(tail);
        bytes.extend(test_pmarks::TERMINATOR);
        bytes.extend(test_pmarks::TERMINATOR);
        with_decode_context(|_ctx| {
            let owner = DeltasRecords::read(&bytes).unwrap();
            assert_eq!(owner.end(), &DeltasEnd::Complete);
            let EventContent::Metadata(super::Metadata::Map { terminal_bytes, .. }) =
                owner.events()[3].content()
            else {
                panic!("map");
            };
            assert_eq!(<[u8; 4]>::from(*terminal_bytes), tail);
        });
    }
}

#[test]
fn pmark_sections_accept_repeated_heads_then_nodes_and_eof() {
    let mut bytes = map_start();
    bytes.extend(test_pmarks::EMPTY_MAP);
    bytes.extend(test_pmarks::TERMINATOR);
    let start = bytes.len();
    let mark = test_pmarks::node(40_000, 1, 49_948, 0x0001_0000);
    for end in 2..mark.len() {
        let mut truncated = bytes.clone();
        truncated.extend(&mark[..end]);
        assert_stop(&truncated, start, StopReason::InvalidPmark, 0, 2);
    }
    bytes.extend(&mark);
    bytes.extend(&mark);
    let region = owned_deltas::region(7, 3, b'S');
    bytes.extend(&region);
    let terminator = bytes.len();
    bytes.extend(test_pmarks::TERMINATOR);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert_eq!(owner.end(), &DeltasEnd::Complete);
        assert_eq!(owner.census().instance_count(), 1);
        assert_eq!(
            owner
                .events()
                .iter()
                .filter(|event| matches!(
                    event.content(),
                    EventContent::Metadata(super::Metadata::Pmark(_))
                ))
                .count(),
            2
        );
    });
    let mut late = bytes[..terminator].to_vec();
    late.extend(mark);
    late.extend(test_pmarks::TERMINATOR);
    assert_stop(&late, start, StopReason::UnsupportedPacket, 0, 2);
    for tail in [vec![0, 4], test_pmarks::EMPTY_MAP.to_vec()] {
        let mut unsupported = map_start();
        let map = unsupported.len();
        unsupported.extend(test_pmarks::EMPTY_MAP);
        unsupported.extend(tail);
        unsupported.extend(test_pmarks::TERMINATOR);
        assert_stop(&unsupported, map, StopReason::UnsupportedPacket, 0, 2);
    }
}

#[test]
fn enclosing_transition_selects_pmark_when_its_fields_also_form_a_map_prefix() {
    let mut mark = test_pmarks::node(12, 6, 81, 0x0001_0000);
    mark[8..12].copy_from_slice(&[0, 5, 0, 82]);
    mark[12..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0, 0, 4, 0, 5]);
    with_decode_context(|_ctx| {
        let mut local = cadmpeg_core::decode::View::over_retained(&mark);
        assert!(super::read_map(&mut local, 239).is_ok());
        assert_eq!(local.position(), 18);
        let mut bytes = map_start();
        bytes.extend(test_pmarks::EMPTY_MAP);
        bytes.extend(test_pmarks::TERMINATOR);
        let start = bytes.len();
        bytes.extend(&mark);
        bytes.extend(test_pmarks::TERMINATOR);
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert_eq!(owner.end(), &DeltasEnd::Complete);
        let event = owner
            .events()
            .iter()
            .find(|event| event.range().start == start)
            .unwrap();
        assert_eq!(event.range(), start..start + mark.len());
        assert!(matches!(
            event.content(),
            EventContent::Metadata(super::Metadata::Pmark(_))
        ));
    });
}

#[test]
fn first_uses_are_staged_until_closure_and_shared_across_sections() {
    let mut bytes = map_start();
    let start = bytes.len();
    bytes.extend(test_pmarks::EMPTY_MAP);
    bytes.extend(owned_deltas::region(7, 3, b'S'));
    assert_stop(&bytes, start, StopReason::UnclosedSection, 0, 2);
    let (_, ordinary, _) = owned_deltas::body(36);
    let mut failed = bytes.clone();
    failed.extend(ordinary);
    failed.extend(test_pmarks::TERMINATOR);
    assert_stop(&failed, start, StopReason::InvalidDeclaration, 0, 2);
    bytes.extend(test_pmarks::TERMINATOR);
    let pmark_start = bytes.len();
    bytes.extend(test_pmarks::node(9, 1, 1, 0));
    let mut region = owned_deltas::region(7, 4, b'V');
    region.remove(2);
    bytes.extend(region);
    assert_stop(&bytes, pmark_start, StopReason::UnclosedSection, 1, 3);
    bytes.extend(test_pmarks::TERMINATOR);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert_eq!(owner.end(), &DeltasEnd::Complete);
        assert_eq!(owner.census().instance_count(), 2);
        let instances = owner
            .events()
            .iter()
            .filter_map(|event| match event.content() {
                EventContent::Instance(instance) => Some(instance),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(std::ptr::eq(
            instances[0].definition(),
            instances[1].definition()
        ));
    });
    let mut cycled = bytes.clone();
    cycled.extend(test_pmarks::EMPTY_MAP);
    cycled.extend(test_pmarks::TERMINATOR);
    cycled.extend(test_pmarks::TERMINATOR);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&cycled).unwrap();
        assert_eq!(owner.end(), &DeltasEnd::Complete);
        assert_eq!(owner.census().instance_count(), 2);
        assert_eq!(
            owner
                .events()
                .iter()
                .filter(|event| matches!(
                    event.content(),
                    EventContent::Metadata(super::Metadata::Map { .. })
                ))
                .count(),
            2
        );
    });
    bytes.extend([0xde, 0xad]);
    let stop = bytes.len() - 2;
    bytes.extend(test_pmarks::EMPTY_MAP);
    bytes.extend(test_pmarks::TERMINATOR);
    assert_stop(&bytes, stop, StopReason::InvalidMap, 2, 3);
}

#[test]
fn unsupported_heads_and_invalid_prefix_or_pmark_fields_do_not_commit_sections() {
    for head in [
        vec![0, 0],
        vec![0, 1, 0, 2],
        vec![0, 3],
        vec![0, 4],
        vec![0, 240],
    ] {
        let mut bytes = test_pmarks::prefix(1);
        let start = bytes.len();
        bytes.extend(head);
        bytes.extend(test_pmarks::TERMINATOR);
        assert_stop(&bytes, start, StopReason::UnsupportedPacket, 0, 2);
    }
    let mut header = test_pmarks::prefix(1);
    let user_fields = test_pmarks::header().len() - 4;
    header[user_fields..user_fields + 4].copy_from_slice(&1u32.to_be_bytes());
    assert_stop(&header, 0, StopReason::InvalidHeader, 0, 0);
    let mut prefix = test_pmarks::prefix(1);
    let logical = prefix.len() - 5;
    prefix[logical] = 2;
    assert_stop(
        &prefix,
        test_pmarks::header().len(),
        StopReason::UnsupportedPacket,
        0,
        0,
    );
    let mut bytes = map_start();
    bytes.extend(test_pmarks::EMPTY_MAP);
    bytes.extend(test_pmarks::TERMINATOR);
    let start = bytes.len();
    let mark = test_pmarks::node(8, 1, 1, 0);
    for replacement in [vec![255, 255, 0, 0], vec![0, 1]] {
        let mut changed = mark.clone();
        changed.splice(2..4, replacement);
        let mut invalid = bytes.clone();
        invalid.extend(changed);
        invalid.extend(test_pmarks::TERMINATOR);
        assert_stop(&invalid, start, StopReason::InvalidPmark, 0, 2);
    }
    bytes.extend(mark);
    let (declaration, ordinary, _) = owned_deltas::body(36);
    bytes.extend(declaration);
    bytes.extend(&ordinary[2..]);
    assert_stop(&bytes, start, StopReason::UnclosedSection, 0, 2);
    bytes.extend(test_pmarks::TERMINATOR);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert_eq!(owner.census().instance_count(), 1);
        assert_eq!(owner.definitions().len(), 3);
        assert_eq!(owner.end(), &DeltasEnd::Complete);
    });
    let end = bytes.len();
    bytes.extend(test_pmarks::node(9, 1, 1, 0));
    assert_stop(&bytes, end, StopReason::UnsupportedPacket, 1, 3);
}

#[test]
fn schema_edit_counts_and_variable_count_overflow_rollback_first_use_state() {
    for count in [35, 37] {
        let (mut declaration, ordinary, _) = owned_deltas::body(36);
        declaration[2] = count;
        let mut bytes = test_pmarks::prefix(1);
        let start = bytes.len();
        bytes.extend(declaration);
        bytes.extend(&ordinary[2..]);
        let bytes = test_pmarks::complete(bytes);
        assert_stop(&bytes, start, StopReason::InvalidDeclaration, 0, 2);
    }
    let mut bytes = test_pmarks::prefix(1);
    let start = bytes.len();
    bytes.extend([0, 2, 255]);
    bytes.extend(u32::MAX.to_be_bytes());
    bytes.extend([0, 8, b'W']);
    let bytes = test_pmarks::complete(bytes);
    assert_stop(&bytes, start, StopReason::InvalidInstance, 0, 2);
}

#[test]
fn a_numeric_base_other_than_13006_retains_the_stream_and_reports_the_base() {
    let mut bytes = owned_deltas::body_stream(36);
    let at = bytes
        .windows(5)
        .position(|window| window == b"13006")
        .expect("the fixture names base 13006");
    bytes[at..at + 5].copy_from_slice(b"12006");
    let body_offset = test_pmarks::header().len();
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert!(owner.events().is_empty());
        assert_eq!(owner.suffix(), 0..bytes.len());
        assert_eq!(
            owner.unestablished_base(),
            Some(super::UnestablishedBase {
                base: 12006,
                offset: body_offset,
                embedded: true,
            })
        );
        assert_eq!(
            owner.end(),
            &DeltasEnd::Stopped {
                offset: 0,
                reason: StopReason::UnsupportedBase,
            }
        );
    });

    let unchanged = owned_deltas::body_stream(36);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&unchanged).unwrap();
        assert_eq!(owner.unestablished_base(), None);
    });
}

#[test]
fn a_direct_schema_token_records_its_unestablished_base() {
    let description = b"Transmit (deltas)";
    let schema = b"SCH_3501171_12006";
    let mut bytes = b"PS".to_vec();
    for text in [description.as_slice(), schema.as_slice()] {
        bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(text);
    }
    bytes.extend_from_slice(&0u32.to_be_bytes());
    let body_offset = bytes.len();
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert!(owner.events().is_empty());
        assert_eq!(
            owner.unestablished_base(),
            Some(super::UnestablishedBase {
                base: 12006,
                offset: body_offset,
                embedded: false,
            })
        );
        assert_eq!(
            owner.end(),
            &DeltasEnd::Stopped {
                offset: 0,
                reason: StopReason::UnsupportedBase,
            }
        );
    });
}

#[test]
fn header_unestablished_base_matches_full_deltas_read() {
    let valid = owned_deltas::body_stream(36);
    assert_eq!(
        DeltasRecords::header_unestablished_base(&valid),
        DeltasRecords::read(&valid).unwrap().unestablished_base()
    );
    assert_eq!(DeltasRecords::header_unestablished_base(&valid), None);

    let mut wrong_base = valid;
    let at = wrong_base
        .windows(5)
        .position(|window| window == b"13006")
        .expect("fixture names base 13006");
    wrong_base[at..at + 5].copy_from_slice(b"12006");
    assert_eq!(
        DeltasRecords::header_unestablished_base(&wrong_base),
        DeltasRecords::read(&wrong_base)
            .unwrap()
            .unestablished_base()
    );
    assert!(DeltasRecords::header_unestablished_base(&wrong_base).is_some());
    let parsed = crate::stream::read(&wrong_base, crate::stream::TransmitForm::Transmit)
        .expect("complete wrong-base header frames");
    let truncated = &wrong_base[..parsed.schema_end];
    assert_eq!(
        DeltasRecords::header_unestablished_base(truncated).map(|base| base.base),
        Some(12006)
    );
    assert_eq!(DeltasRecords::header_unestablished_base(b"bad"), None);
}

#[test]
fn full_counts_uses_node_type_census_names() {
    let mut bytes = test_pmarks::prefix(1);
    // SPUN_SURF (68): base-13006 list has 16 fixed fields.
    bytes.extend([0, 68, 255]);
    bytes.extend([0, 10]); // xmt = 10
    bytes.extend(1u32.to_be_bytes()); // node_id
    bytes.extend([0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0]); // attributes_features, owner, next, previous, geometric_owner (null + status)
    bytes.push(b'+'); // sense
    bytes.extend([0, 1, 0]); // profile (null + status)
    bytes.extend([0.0_f64; 3].iter().flat_map(|v| v.to_be_bytes())); // base
    bytes.extend([0.0_f64, 0.0, 1.0].iter().flat_map(|v| v.to_be_bytes())); // axis
    bytes.extend([0.0_f64; 3].iter().flat_map(|v| v.to_be_bytes())); // start
    bytes.extend([0.0_f64; 3].iter().flat_map(|v| v.to_be_bytes())); // end
    bytes.extend(0.0_f64.to_be_bytes()); // start_param
    bytes.extend(0.0_f64.to_be_bytes()); // end_param
    bytes.extend([1.0_f64, 0.0, 0.0].iter().flat_map(|v| v.to_be_bytes())); // x_axis
    bytes.extend(0.0_f64.to_be_bytes()); // scale

    // KNOT_MULT (127): base-13006 list has 1 variable short field.
    bytes.extend([0, 127, 255]);
    bytes.extend(1u32.to_be_bytes()); // length = 1
    bytes.extend([0, 11]); // xmt = 11
    bytes.extend(2u16.to_be_bytes()); // mult[0]
    let bytes = test_pmarks::complete(bytes);
    with_decode_context(|_ctx| {
        let owner = DeltasRecords::read(&bytes).unwrap();
        assert_eq!(owner.end(), &DeltasEnd::Complete);
        let counts = owner.census().full_counts();
        assert_eq!(counts.get("SPUN_SURF"), Some(&1), "counts: {counts:?}");
        assert_eq!(counts.get("KNOT_MULT"), Some(&1), "counts: {counts:?}");
    });
}

#[test]
fn transmit_state_enforces_deltas_maximum_and_zero_user_fields() {
    use super::transmit_state::TransmitState;
    assert!(TransmitState::new(
        "Transmit (deltas)".to_owned(),
        "SCH_999_13006".to_owned(),
        4,
        0,
    )
    .is_ok());
    assert!(TransmitState::new(
        "Transmit (deltas)".to_owned(),
        "SCH_999_13006".to_owned(),
        3,
        0,
    )
    .is_err());
    assert!(TransmitState::new(
        "Transmit (deltas)".to_owned(),
        "SCH_999_13006".to_owned(),
        4,
        1,
    )
    .is_err());
}

#[test]
fn a_complete_stream_without_a_body_states_no_body() {
    let empty = test_pmarks::complete(test_pmarks::prefix(1));
    assert!(DeltasRecords::states_no_body(&empty).unwrap());

    let mut other_node = test_pmarks::prefix(1);
    other_node.extend(owned_deltas::region(7, 3, b'S'));
    let other_node = test_pmarks::complete(other_node);
    assert!(DeltasRecords::states_no_body(&other_node).unwrap());
}

#[test]
fn a_stream_that_ends_early_or_names_a_body_does_not_state_no_body() {
    let empty = test_pmarks::complete(test_pmarks::prefix(1));
    for end in 0..empty.len() {
        assert!(
            !DeltasRecords::states_no_body(&empty[..end]).unwrap(),
            "end {end}"
        );
    }

    let with_node = test_pmarks::complete(owned_deltas::body_stream(36));
    assert_eq!(
        DeltasRecords::read(&with_node).unwrap().end(),
        &DeltasEnd::Complete
    );
    assert!(!DeltasRecords::states_no_body(&with_node).unwrap());

    let mut with_entry = map_start();
    with_entry.extend([0, 7, 0, 12]);
    with_entry.extend(test_pmarks::EMPTY_MAP);
    with_entry.extend(test_pmarks::TERMINATOR);
    with_entry.extend(test_pmarks::TERMINATOR);
    assert_eq!(
        DeltasRecords::read(&with_entry).unwrap().end(),
        &DeltasEnd::Complete
    );
    assert!(!DeltasRecords::states_no_body(&with_entry).unwrap());
}

#[test]
fn truncated_and_huge_count_deltas_and_primary_headers_never_panic() {
    let mut header = b"PS".to_vec();
    header.extend_from_slice(&u32::MAX.to_be_bytes());
    header.extend_from_slice(b"Transmit (deltas)");
    assert!(DeltasRecords::read(&header).is_ok());

    let mut huge_len_primary = b"PS".to_vec();
    huge_len_primary.extend_from_slice(&0x7fff_ffff_u32.to_be_bytes());
    assert!(crate::records::PrimaryRecords::read(&huge_len_primary).is_ok());
    assert!(crate::records::PrimaryRecords::read(&[]).is_ok());

    let full = test_pmarks::complete(test_pmarks::prefix(1));
    for end in 0..full.len() {
        assert!(DeltasRecords::read(&full[..end]).is_ok(), "end {end}");
    }
}
