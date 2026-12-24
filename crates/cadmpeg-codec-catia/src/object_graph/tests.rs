// SPDX-License-Identifier: Apache-2.0
//! Object-graph parser tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use super::ObjectRecord;
use cadmpeg_core::serde_erase::json;

#[test]
fn payload_field_borrowed_wire_preserves_json_bytes() {
    let fields = [
        super::PayloadField::Blob {
            bytes: vec![1, 2, 3].into(),
            offset: 4,
        },
        super::PayloadField::List {
            declared_count: 0,
            items: Vec::new(),
            unclosed: false,
            offset: 5,
        },
    ];
    for field in fields {
        let owned: super::PayloadFieldWire = field.clone().into();
        assert_eq!(
            json::to_vec(&field).expect("borrowed field JSON"),
            json::to_vec(&owned).expect("owned field JSON")
        );
    }
}

#[test]
fn payload_field_retained_limit_refuses_json_record() {
    #[derive(serde::Serialize)]
    struct Record<'a> {
        id: &'static str,
        field: &'a super::PayloadField,
    }
    let field = super::PayloadField::Blob {
        bytes: vec![1, 2, 3].into(),
        offset: 4,
    };

    let record = Record {
        id: "catia:test:payload-field#0",
        field: &field,
    };
    let arena_name = "payload_fields";
    let json_len = json::to_vec(&record).expect("field JSON").len();
    let limit = u64::try_from(json_len - 1).expect("small JSON");
    let refused = crate::test_support::with_retained_limit(limit, |ctx| {
        let mut namespace = cadmpeg_ir::NativeNamespace::default();
        namespace.set_arena(ctx, arena_name, std::slice::from_ref(&record))
    });
    let error = refused.expect_err("record exceeds retained-byte limit");
    assert!(error.to_string().contains("RetainedBytes"), "{error}");
    crate::test_support::with_service_context(|ctx| {
        let mut namespace = cadmpeg_ir::NativeNamespace::default();
        namespace
            .set_arena(ctx, arena_name, std::slice::from_ref(&record))
            .expect("store the native arena");
    });
}
use crate::test_support::test_container::surface_alias_stream;
use crate::test_support::test_object_graph::{
    catalog_stream, entity_table_record_with_definition_and_value, inline_object_graph_record,
    object_graph_from_records, object_graph_record, object_graph_stream, object_graph_vm_stream,
    sequential_entity_backed_object_graph, value_block_stream,
};

use super::parse;

use super::parse_all;

use super::scan;

use super::surface_aliases;

use super::decode_payload;

fn owner_ref(record: &ObjectRecord) -> Option<u32> {
    record.roles().owner
}

#[test]
fn outer_object_graph_parser_reads_nested_heads_and_payload_fields() {
    use crate::object_graph::{PayloadField, PayloadSubtype};

    let graph = parse(&object_graph_stream()).unwrap();
    assert_eq!(graph.records.len(), 2);
    assert_eq!(owner_ref(&graph.records[0]), Some(2));
    assert_eq!(graph.records[0].roles().class_ref, Some(3));
    assert_eq!(graph.records[0].roles().storage_ref, Some(4));
    assert_eq!(graph.records[0].subtype(), PayloadSubtype::Mixed);
    assert!(matches!(
        graph.records[0].payload().fields.as_slice(),
        [
            PayloadField::Reference { value: 5, .. },
            PayloadField::Scalar {
                tag: 0x3a,
                value: 7,
                ..
            },
            PayloadField::Terminator
        ]
    ));
    assert_eq!(graph.records[1].subtype(), PayloadSubtype::Blob);
}

#[test]
fn outer_object_graph_uses_the_unique_length_closing_child_frame() {
    let records = [
        object_graph_record(
            &[0x04, 0x01, 0x7c, 0x0a, 0xff, 0xff, 0xff, 0xff, 0x82, 0x83],
            &[0xfe],
        ),
        object_graph_record(&[0x14, 0x01, 0x85, 0x83], &[0xfe]),
    ];
    let graph = parse(&object_graph_from_records(&records)).expect("length-closing object payload");
    assert_eq!(graph.records.len(), 2);
    assert_eq!(owner_ref(&graph.records[0]), None);
    assert_eq!(graph.records[0].roles().class_ref, None);
    assert_eq!(graph.records[0].head().len(), 10);
    assert_eq!(owner_ref(&graph.records[1]), Some(2));
}

#[test]
fn outer_object_graph_rejects_ambiguous_length_closing_child_frames() {
    let mut first = object_graph_record(&[0x14, 0x01, 0x82, 0x83], &[0xfe]);
    let fake = 8;
    first.splice(fake..fake, [0x7c, 0x0a, 0, 0, 0, 0]);
    let closing_len = u32::try_from(first.len() - fake).expect("fixture child length");
    first[fake + 2..fake + 6].copy_from_slice(&closing_len.to_le_bytes());
    let record_len = u32::try_from(first.len()).expect("fixture record length");
    first[2..6].copy_from_slice(&record_len.to_le_bytes());

    let second = object_graph_record(&[0x14, 0x01, 0x82, 0x84], &[0xfe]);
    assert!(parse(&object_graph_from_records(&[first, second])).is_none());
}

#[test]
fn outer_object_graph_requires_records_to_cover_the_root_extent() {
    let mut bytes = object_graph_stream();
    bytes.extend_from_slice(&[0xaa, 0xbb]);
    let declared_len = u32::try_from(bytes.len()).expect("fixture graph length");
    bytes[2..6].copy_from_slice(&declared_len.to_le_bytes());

    assert!(parse(&bytes).is_none());
}

#[test]
fn outer_object_graph_requires_a_final_payload_terminator() {
    for payload in [&[0xfe, 0xaa][..], &[0xe5, 1, 0, 0, 0, 0xfe][..]] {
        let bytes =
            object_graph_from_records(&[object_graph_record(&[0x14, 0x01, 0x81, 0x81], payload)]);
        assert!(parse(&bytes).is_none());
    }
}

#[test]
fn object_graph_payload_assigns_blobs_only_inside_the_terminator_boundary() {
    use crate::object_graph::PayloadField;

    let valid = object_graph_from_records(&[object_graph_record(
        &[0x04],
        &[0xe5, 1, 0, 0, 0, 0xaa, 0xfe],
    )]);
    let graph = parse(&valid).expect("bounded blob");
    assert!(matches!(
        graph.records[0].payload().fields.as_slice(),
        [
            PayloadField::Blob {
                bytes,
                ..
            },
            PayloadField::Terminator
        ] if bytes.as_slice() == [0xaa]
    ));

    let unbounded = object_graph_from_records(&[object_graph_record(
        &[0x04],
        &[0xe5, 0xfd, 0xd8, 0xc1, 0x74, 0xfe],
    )]);
    let graph = parse(&unbounded).expect("literal E5 atom");
    assert!(matches!(
        graph.records[0].payload().fields.as_slice(),
        [
            PayloadField::Atom {
                value: 0xe5,
                offset: 0
            },
            ..,
            PayloadField::Terminator
        ]
    ));
}

#[test]
fn object_graph_payload_preserves_the_complete_terminator_run() {
    let bytes =
        object_graph_from_records(&[object_graph_record(&[0x04], &[0x83, 0xfe, 0xfe, 0xfe])]);
    let graph = parse(&bytes).expect("multi-terminator payload");

    assert!(matches!(
        graph.records[0].payload().fields.as_slice(),
        [
            crate::object_graph::PayloadField::Atom { value: 3, .. },
            crate::object_graph::PayloadField::Terminator,
            crate::object_graph::PayloadField::Terminator,
            crate::object_graph::PayloadField::Terminator,
        ]
    ));
}

#[test]
fn object_graph_payload_separates_fixed_width_references_and_field_selectors() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x04],
        &[
            0x32, 0xeb, 0, 0, 0, 0x82, 0x81, 0x80, 0xfe, 0x1e, 0, 0, 0x81, 0xfe,
        ],
    )]);
    let graph = parse(&bytes).expect("one selected list");

    assert_eq!(
        graph.records[0].payload().fields,
        [
            crate::object_graph::PayloadField::Field {
                ordinal: 235,
                offset: 0,
            },
            crate::object_graph::PayloadField::Atom {
                value: 2,
                offset: 5,
            },
            crate::object_graph::PayloadField::Reference {
                value: 7934,
                offset: 6,
            },
            crate::object_graph::PayloadField::Reference {
                value: 0,
                offset: 12,
            },
            crate::object_graph::PayloadField::Terminator,
        ]
    );
}

#[test]
fn object_graph_lists_read_fixed_width_entity_identities() {
    let bytes = object_graph_from_records(&[
        object_graph_record(
            &[0x14, 0x01, 0x82, 0x82],
            &[0x3b, 0x82, 0x81, 0x80, 2, 0, 0, 0, 0x81, 0xfe],
        ),
        object_graph_record(&[0x14, 0x01, 0x82, 0x83], &[0xfe]),
    ]);
    let native = crate::native::CatiaNative::decode(&bytes);

    assert!(matches!(
        native.object_graphs[0].records[0].payload.fields.as_slice(),
        [
            crate::object_graph::PayloadField::List {
                declared_count: 2,
                items,
                ..
            },
            crate::object_graph::PayloadField::Terminator,
        ] if items == &[crate::object_graph::ListItem::Reference {
            value: 2,
            offset: 2,
        }]
    ));
    assert_eq!(
        native.object_graphs[0].records[0].references[0].entity_id(),
        2
    );
}

#[test]
fn outer_object_graph_requires_a_stored_head_lead() {
    let bytes = object_graph_from_records(&[object_graph_record(&[], &[0xfe])]);
    assert!(parse(&bytes).is_none());
}

#[test]
fn outer_object_graph_accepts_one_length_closed_record() {
    let bytes =
        object_graph_from_records(&[object_graph_record(&[0x14, 0x01, 0x82, 0x82], &[0xfe])]);
    let graph = parse(&bytes).expect("one-record object graph");

    assert_eq!(graph.records.len(), 1);
    assert_eq!(owner_ref(&graph.records[0]), Some(1));
    assert_eq!(graph.records[0].roles().class_ref, Some(1));
    assert_eq!(
        graph.records[0].subtype(),
        crate::object_graph::PayloadSubtype::Empty
    );
}

#[test]
fn outer_object_graph_preserves_inline_records() {
    let nested = object_graph_record(&[0x14, 0x01, 0x81, 0x81], &[0xfe]);
    let inline = inline_object_graph_record(&[
        0x10, 0xfe, 0xd3, 0x77, 0x82, 0xf2, 0xf0, 0x82, 0xd3, 0x5f, 0x81, 0x06,
    ]);
    let graph =
        parse(&object_graph_from_records(&[nested, inline])).expect("inline control record");

    assert_eq!(graph.records.len(), 2);
    assert_eq!(graph.records[1].lead, 0x10);
    assert!(graph.records[1].head().is_empty());
    assert_eq!(
        graph.records[1].inline_body(),
        Some(&[0x10, 0xfe, 0xd3, 0x77, 0x82, 0xf2, 0xf0, 0x82, 0xd3, 0x5f, 0x81, 0x06,][..])
    );
    assert!(graph.records[1].payload().fields.is_empty());
}

#[test]
fn outer_object_graph_accepts_each_inline_layout() {
    let bodies = [
        vec![
            0x10, 0xfe, 0xd3, 0x77, 0x82, 0xf2, 0xf0, 0x82, 0xd3, 0x5f, 0x81, 0x06,
        ],
        vec![
            0x10, 0xfe, 0xd3, 0x77, 0x82, 0xf2, 0xf0, 0x82, 0xd3, 0x5f, 0x82, 0xd3, 0x79, 0x06,
        ],
        vec![
            0x10, 0xfe, 0xd4, 0x33, 0x82, 0x32, 0xe6, 0x00, 0x00, 0x00, 0x32, 0xe4, 0x00, 0x00,
            0x00, 0x82, 0xb1, 0x81, 0x06,
        ],
        vec![
            0x10, 0xfe, 0xd4, 0x32, 0x82, 0x32, 0xe6, 0x00, 0x00, 0x00, 0x32, 0xe4, 0x00, 0x00,
            0x00, 0x82, 0xd1, 0xfd, 0x82, 0xd4, 0x34, 0x06,
        ],
    ];

    for body in bodies {
        let graph = parse(&object_graph_from_records(&[inline_object_graph_record(
            &body,
        )]))
        .expect("assigned inline control layout");
        assert_eq!(graph.records[0].inline_body(), Some(body.as_slice()));
    }
}

#[test]
fn outer_object_graph_rejects_unassigned_childless_records() {
    let valid = [
        0x10, 0xfe, 0xd3, 0x77, 0x82, 0xf2, 0xf0, 0x82, 0xd3, 0x5f, 0x81, 0x06,
    ];
    for index in [0, 1, 4, 10, 11] {
        let mut body = valid;
        body[index] ^= 1;
        assert!(
            parse(&object_graph_from_records(&[inline_object_graph_record(
                &body
            )]))
            .is_none()
        );
    }
    assert!(
        parse(&object_graph_from_records(&[inline_object_graph_record(
            &[0x10, 0xfe, 0x81, 0x06]
        )]))
        .is_none()
    );
}

#[test]
fn paired_entity_table_admits_an_opaque_childless_object_record() {
    let body = [0x00, 0x90, 0x32, 0x01, 0x00, 0x00, 0x00, 0x81, 0x81, 0x00];
    let bytes = object_graph_from_records(&[inline_object_graph_record(&body)]);
    let paired_roots = std::collections::HashMap::from([(0, 1)]);

    let [graph] = scan(&bytes, &paired_roots)
        .graphs
        .try_into()
        .expect("one entity-paired object graph");
    assert_eq!(graph.records[0].lead, 0x00);
    assert_eq!(graph.records[0].inline_body(), Some(body.as_slice()));
    assert!(graph.records[0].head().is_empty());

    assert!(scan(&bytes, &std::collections::HashMap::from([(0, 2)]))
        .graphs
        .is_empty());
}

#[test]
fn object_graph_payload_lists_keep_direct_fixed_width_atoms() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x82, 0x82],
        &[0x3b, 0x83, 0x81, 0x86, 0x80, 0x78, 0x56, 0x34, 0x12, 0xfe],
    )]);
    let graph = parse(&bytes).expect("fixed-width list atom");

    assert!(matches!(
        graph.records[0].payload().fields.as_slice(),
        [
            crate::object_graph::PayloadField::List {
                declared_count: 3,
                items,
                ..
            },
            crate::object_graph::PayloadField::Terminator,
        ] if items == &[
            crate::object_graph::ListItem::Reference {
                value: 5,
                offset: 2,
            },
            crate::object_graph::ListItem::Atom {
                value: 0x1234_5678,
                offset: 4,
            },
        ]
    ));
}

#[test]
fn object_graph_payload_preserves_nonterminal_fe_atoms() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x82, 0x82],
        &[0x85, 0x81, 0xfe, 0x81, 0xfe],
    )]);
    let graph = parse(&bytes).expect("interior FE atom");

    assert_eq!(
        graph.records[0].payload().fields,
        [
            crate::object_graph::PayloadField::Atom {
                value: 5,
                offset: 0,
            },
            crate::object_graph::PayloadField::Reference {
                value: 0,
                offset: 1,
            },
            crate::object_graph::PayloadField::Atom {
                value: 0xfe,
                offset: 2,
            },
            crate::object_graph::PayloadField::Reference {
                value: 0,
                offset: 3,
            },
            crate::object_graph::PayloadField::Terminator,
        ]
    );
}

#[test]
fn a_list_tag_without_a_count_and_opener_is_an_atom() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x82, 0x82],
        &[0x3b, 0x82, 0xfe, 0x85, 0xfe],
    )]);
    let graph = parse(&bytes).expect("list tag without an opener");

    assert_eq!(
        graph.records[0].payload().fields,
        [(0x3b, 0), (2, 1), (0xfe, 2), (5, 3)]
            .map(|(value, offset)| crate::object_graph::PayloadField::Atom { value, offset })
            .into_iter()
            .chain([crate::object_graph::PayloadField::Terminator])
            .collect::<Vec<_>>()
    );
}

fn roles(head: &[u8]) -> (Option<u32>, Option<u32>, Option<u32>) {
    let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
    let graph = parse(&bytes).expect("object head");
    let roles = graph.records[0].roles();
    (roles.class_ref, roles.owner, roles.storage_ref)
}

#[test]
fn object_heads_state_class_owner_and_root_for_each_lead_form() {
    const NULL: [u8; 5] = [0x80, 0xff, 0xff, 0xff, 0xff];
    let with_null = |lead: &[u8], tail: &[u8]| [lead, &NULL, tail].concat();
    for (head, expected) in [
        (vec![0x12, 0x85, 0x83], (Some(4), Some(2), None)),
        (vec![0x52, 0x85, 0x83, 0x82], (Some(4), Some(2), Some(1))),
        (vec![0x14, 0x01, 0x85, 0x83], (Some(4), Some(2), None)),
        (
            vec![0x54, 0x01, 0x85, 0x83, 0x82],
            (Some(4), Some(2), Some(1)),
        ),
        (vec![0x04, 0x01, 0x85], (Some(4), None, None)),
        (vec![0x04, 0x00, 0x85], (None, None, None)),
        (vec![0x13, 0x37, 0x85, 0x83], (Some(4), Some(2), None)),
        (
            vec![0x13, 0x32, 4, 0, 0, 0, 0x85, 0x83],
            (Some(4), Some(2), None),
        ),
        (vec![0x16, 0x85, 0x8a, 0x83], (Some(4), Some(2), None)),
        (
            vec![0x56, 0x85, 0x8a, 0x83, 0x82],
            (Some(4), Some(2), Some(1)),
        ),
        (with_null(&[0x1a, 0x85], &[0x83]), (Some(4), Some(2), None)),
        (
            with_null(&[0x5a, 0x85], &[0x83, 0x82]),
            (Some(4), Some(2), Some(1)),
        ),
        (
            with_null(&[0x1c, 0x01, 0x85], &[0x83]),
            (Some(4), Some(2), None),
        ),
        (
            with_null(&[0x5c, 0x01, 0x85], &[0x83, 0x82]),
            (Some(4), Some(2), Some(1)),
        ),
    ] {
        assert_eq!(roles(&head), expected, "{head:02x?}");
    }
}

/// The bytes in front of a slot token are `E5 <length:u32le> <bytes>` or
/// `F6 <bytes[16]>`.
#[test]
fn an_object_head_reads_the_slots_after_a_prefixed_one() {
    const NULL: [u8; 5] = [0x80, 0xff, 0xff, 0xff, 0xff];
    let counted = [&[0xe5, 0x02, 0, 0, 0, 0x85, 0x83][..], &[0x8a]].concat();
    let fixed = [&[0xf6][..], &[0x85; 16], &[0x8a]].concat();
    for identity in [&counted, &fixed] {
        for (head, class) in [
            ([&[0x14, 0x00], identity.as_slice(), &[0x83]].concat(), None),
            (
                [&[0x1c, 0x00], identity.as_slice(), &NULL, &[0x83]].concat(),
                None,
            ),
            (
                [&[0x1e, 0x85], identity.as_slice(), &NULL, &[0x83]].concat(),
                Some(4),
            ),
        ] {
            assert_eq!(roles(&head), (class, Some(2), None), "{head:02x?}");
        }
        let owner = [&[0x52, 0x85], identity.as_slice(), &[0x83]].concat();
        assert_eq!(roles(&owner), (Some(4), None, None), "{owner:02x?}");
        let root = [&[0x52, 0x85, 0x83], identity.as_slice()].concat();
        assert_eq!(roles(&root), (Some(4), Some(2), None), "{root:02x?}");
    }
}

#[test]
fn object_head_slots_store_the_identity_in_each_token_form() {
    for (slot, identity) in [
        (vec![0x82], 1),
        (vec![0xd0], 79),
        (vec![0xd1, 0x50], 80),
        (vec![0xe4, 0xff], 5119),
        (vec![0x80, 0x00, 0x14, 0x00, 0x00], 5120),
    ] {
        let head = [&[0x12, 0x85], slot.as_slice()].concat();
        assert_eq!(roles(&head), (Some(4), Some(identity), None), "{slot:02x?}");
    }
}

/// The high four bits of the lead state a class from 1 to 15. `FD` and a class
/// token state a larger one.
#[test]
fn a_class_lead_head_states_its_class_owner_and_root() {
    const NULL: [u8; 5] = [0x80, 0xff, 0xff, 0xff, 0xff];
    for (head, expected) in [
        (vec![0x20, 0x82], (Some(2), None, None)),
        (vec![0x24, 0x83, 0x82], (Some(2), Some(2), Some(1))),
        (vec![0xf4, 0x83, 0xfe], (Some(15), Some(2), None)),
        (
            vec![0x04, 0xfd, 0x91, 0x83, 0xfe],
            (Some(16), Some(2), None),
        ),
        (
            vec![0x05, 0xfd, 0x91, 0x8a, 0x83, 0x82],
            (Some(16), Some(2), Some(1)),
        ),
        (
            [&[0xa6][..], &NULL, &[0x83, 0x82]].concat(),
            (Some(10), Some(2), Some(1)),
        ),
    ] {
        assert_eq!(roles(&head), expected, "{head:02x?}");
    }
}

#[test]
fn both_head_forms_state_a_persistent_identity_with_the_bytes_in_front_of_it() {
    use crate::object_graph::{has_owner_slot, persistent_identity};

    let counted: &[u8] = &[0xe5, 0x02, 0, 0, 0, 0x34, 0x35];
    for (head, prefix, owned) in [
        (vec![0x14, 0x00, 0x8a, 0x83], None, true),
        (vec![0x17, 0x37, 0x85, 0x8a, 0x83], None, true),
        (vec![0x15, 0x8a, 0x83, 0xfe], None, true),
        (vec![0x07, 0xfd, 0x91, 0x8a, 0x82, 0x83, 0x82], None, true),
        (vec![0x11, 0x8a, 0xfe], None, false),
        (
            [&[0x14, 0x00], counted, &[0x8a, 0x83]].concat(),
            Some(&[0x34, 0x35][..]),
            true,
        ),
        (
            [&[0x15], counted, &[0x8a, 0x83, 0x82]].concat(),
            Some(&[0x34, 0x35][..]),
            true,
        ),
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(&head, &[0xfe])]);
        let graph = parse(&bytes).expect("object head");
        let head_tokens = graph.records[0].head();
        assert_eq!(
            persistent_identity(head_tokens),
            Some((prefix, 9)),
            "{head:02x?}"
        );
        assert_eq!(has_owner_slot(head_tokens), owned, "{head:02x?}");
    }
    for head in [&[0x12, 0x85, 0x83][..], &[0x14, 0x01, 0x85, 0x83]] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("object head");
        assert_eq!(persistent_identity(graph.records[0].head()), None);
    }
}

#[test]
fn object_heads_outside_the_grammar_assign_no_role() {
    for head in [
        &[0x04, 0x85, 0x83][..],
        &[0x04, 0x00, 0x85, 0x83],
        &[0x04, 0x01, 0x85, 0x83],
        &[0x9a, 0x85, 0x83],
        &[0x92, 0x85, 0x83, 0x82],
        &[0x12, 0x32, 0x83],
        &[0x12, 0x85, 0xe5, 0x02, 0x00, 0x00, 0x00, 0x83],
        &[0x12, 0x85, 0x83, 0x80, 0x01],
    ] {
        assert_eq!(roles(head), (None, None, None), "{head:02x?}");
    }
    let bytes = object_graph_from_records(&[object_graph_record(&[0x12, 0x85, 0xe5], &[0xfe])]);
    let graph = parse(&bytes).expect("retained head bytes");
    assert_eq!(
        graph.records[0].head(),
        [
            crate::object_graph::HeadToken::Lead(0x12),
            crate::object_graph::HeadToken::Literal(0x85),
            crate::object_graph::HeadToken::Literal(0xe5),
        ]
    );
}

#[test]
fn a_zero_owner_slot_names_no_owner_and_no_root() {
    assert_eq!(roles(&[0x52, 0x85, 0x81, 0x82]), (Some(4), None, None));
}

#[test]
fn a_reference_that_opens_no_entity_is_null() {
    use crate::object_graph::PayloadField;

    // Two counted fields. Each entity pairs with the persistent identity 0,
    // so each `81` is the opener of a list or a persistent identity.
    let payload = decode_payload(&[
        0x40, 0x82, 0x81, 0x86, 0x81, 0x41, 0x82, 0x81, 0x87, 0x81, 0xfe,
    ])
    .expect("two counted fields");
    let references = payload
        .fields
        .iter()
        .filter_map(|field| match field {
            PayloadField::Reference { value, offset } => Some((*offset, *value)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(references, [(2, 5), (4, 0), (7, 6), (9, 0)]);
}

/// A `05 E5` entity, a `09` field of an entity, and an `FD` field of a record
/// store zero tokens before a field selector or a persistent identity.
#[test]
fn a_zero_identity_of_a_prefixed_entity_is_null() {
    use crate::object_graph::PayloadField;

    let payload = decode_payload(&[
        0x40, 0x83, 0x81, 0x05, 0xe5, 1, 0, 0, 0, 7, 0x81, 0x81, 0x09, 0xe5, 1, 0, 0, 0, 7, 0x81,
        0x90, 0x81, 0x41, 0xfd, 0x81, 0x92, 0xfe,
    ])
    .expect("a counted field and a field of a record");
    let references = payload
        .fields
        .iter()
        .filter_map(|field| match field {
            PayloadField::Reference { value, offset } => Some((*offset, *value)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        references,
        [(2, 0), (10, 0), (11, 0), (19, 0), (21, 0), (24, 0)]
    );
}

/// Each `FE` before the last other byte is an atom. The start of the final
/// run is one property of the payload.
#[test]
fn a_long_interior_fe_run_is_read_once() {
    let mut bytes = vec![0xfe; 1 << 20];
    bytes.extend([0x00, 0xfe]);
    let payload = decode_payload(&bytes).expect("a terminated payload");
    assert_eq!(payload.fields.len(), bytes.len());
}

#[test]
fn complete_list_members_require_one_more_than_the_member_count() {
    use crate::native::feature_tree::CatiaFieldToken;
    use crate::object_graph::{complete_list_members, ListItem};

    let items = [
        ListItem::Reference {
            value: 5,
            offset: 2,
        },
        ListItem::Atom {
            value: 99,
            offset: 4,
        },
        ListItem::FieldOf {
            value: 7,
            field: CatiaFieldToken::Tag(0x35),
            offset: 5,
        },
        ListItem::Reference {
            value: 6,
            offset: 9,
        },
    ];
    let members: Vec<_> = complete_list_members(4, &items)
        .expect("complete member list")
        .collect();
    assert_eq!(members, [(Some(5), 2), (None, 5), (Some(6), 9)]);
    assert!(complete_list_members(3, &items).is_none());
    assert!(complete_list_members(5, &items).is_none());
    assert_eq!(
        complete_list_members(1, &[])
            .expect("empty member list")
            .count(),
        0
    );
    assert!(complete_list_members(0, &[]).is_none());
}

#[test]
fn empty_object_list_leaves_the_next_field_to_the_payload() {
    use crate::object_graph::PayloadField;

    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x82, 0x82],
        &[0x3b, 0x81, 0x32, 2, 0, 0, 0, 0xfe],
    )]);
    let graph = parse(&bytes).expect("empty object list");
    assert_eq!(
        graph.records[0].payload().fields,
        [
            PayloadField::List {
                declared_count: 1,
                items: Vec::new(),
                unclosed: false,
                offset: 0,
            },
            PayloadField::Field {
                ordinal: 2,
                offset: 2,
            },
            PayloadField::Terminator,
        ]
    );
}

#[test]
fn object_list_reads_nonzero_persistent_ids_for_all_members() {
    use crate::object_graph::{ListItem, PayloadField};

    let bytes = object_graph_from_records(&[
        object_graph_record(
            &[0x14, 0x01, 0x82, 0x82],
            &[
                0x3b, 0x84, 0x81, 0x83, 0x80, 0x78, 0x56, 0x34, 0x12, 0x84, 0x81, 0x85, 0x82, 0xfe,
            ],
        ),
        object_graph_record(&[0x14, 0x01, 0x82, 0x83], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x82, 0x84], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x82, 0x85], &[0xfe]),
    ]);
    let native = crate::native::CatiaNative::decode(&bytes);
    let record = &native.object_graphs[0].records[0];
    assert!(matches!(
        record.payload.fields.as_slice(),
        [
            PayloadField::List {
                declared_count: 4,
                unclosed: false,
                items,
                offset: 0,
            },
            PayloadField::Terminator,
        ] if items == &[
            ListItem::Reference { value: 2, offset: 2 },
            ListItem::Atom { value: 0x1234_5678, offset: 4 },
            ListItem::Reference { value: 3, offset: 9 },
            ListItem::Reference { value: 4, offset: 10 },
            ListItem::Atom { value: 1, offset: 12 },
        ]
    ));
    let refs: Vec<_> = record
        .references
        .iter()
        .map(crate::native::CatiaObjectRecordReference::entity_id)
        .collect();
    assert_eq!(refs, [2, 3, 4]);
}

#[test]
fn unclosed_object_list_charges_assumed_end_loss() {
    use crate::object_graph::{ListItem, PayloadField};
    use crate::test_support::test_container::outer_container_catpart;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use std::io::Cursor;

    let stream = object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x82, 0x82],
        &[0x3b, 0x82, 0x81, 0x83, 0xfe],
    )]);
    let bytes = outer_container_catpart(&stream).0;
    let decoded = crate::CatiaCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode unclosed list fixture");
    let native = crate::native::CatiaNative::decode(&stream);
    assert!(matches!(
        native.object_graphs[0].records[0].payload.fields.as_slice(),
        [
            PayloadField::List {
                declared_count: 2,
                unclosed: true,
                items,
                offset: 0,
            },
            PayloadField::Terminator,
        ] if items == &[ListItem::Reference { value: 2, offset: 2 }]
    ));
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CatiaLossCode::HistoryObjectListEndAssumed.kind()
            && loss.count == Some(1)
    }));
}

#[test]
fn nonzero_opener_object_list_reads_members_and_charges_loss() {
    use crate::object_graph::{ListItem, PayloadField};
    use crate::test_support::test_container::outer_container_catpart;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use std::io::Cursor;

    let mut stream = object_graph_from_records(&[
        object_graph_record(
            &[0x14, 0x01, 0x82, 0x82],
            &[
                0x3b, 0x86, 0x83, 0x83, 0x81, 0x84, 0x81, 0x85, 0x81, 0x86, 0x81, 0x87, 0x81, 0xfe,
            ],
        ),
        object_graph_record(&[0x14, 0x01, 0x82, 0x83], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x82, 0x84], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x82, 0x85], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x82, 0x86], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x82, 0x87], &[0xfe]),
    ]);
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "a",
        "b",
        "c",
        "_FtrList",
    ]));
    let native = crate::native::CatiaNative::decode(&stream);
    let record = &native.object_graphs[0].records[0];
    assert_eq!(record.payload.nonzero_list_openers, 1);
    assert!(matches!(
        record.payload.fields.as_slice(),
        [
            PayloadField::List {
                declared_count: 6,
                unclosed: false,
                items,
                offset: 0,
            },
            PayloadField::Terminator,
        ] if items == &[
            ListItem::Reference { value: 2, offset: 2 },
            ListItem::Reference { value: 3, offset: 4 },
            ListItem::Reference { value: 4, offset: 6 },
            ListItem::Reference { value: 5, offset: 8 },
            ListItem::Reference { value: 6, offset: 10 },
        ]
    ));
    let refs: Vec<_> = record
        .references
        .iter()
        .map(crate::native::CatiaObjectRecordReference::entity_id)
        .collect();
    assert_eq!(refs, [2, 3, 4, 5, 6]);

    let bytes = outer_container_catpart(&stream).0;
    let decoded = crate::CatiaCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode nonzero opener list fixture");
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CatiaLossCode::HistoryObjectListOpenerAssumed.kind()
            && loss.count == Some(1)
    }));
}

#[test]
fn nonzero_opener_object_list_reads_prefixed_descriptor_and_field_members() {
    use crate::object_graph::{ListItem, PayloadField};
    use crate::test_support::test_container::outer_container_catpart;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use std::io::Cursor;

    let cases = [
        (
            "05-prefixed",
            vec![0x3b, 0x83, 0x82, 0x05, 0x84, 0x81, 0x85, 0x81, 0xfe],
            vec![
                ListItem::Reference {
                    value: 3,
                    offset: 2,
                },
                ListItem::Reference {
                    value: 4,
                    offset: 5,
                },
            ],
            vec![3, 4],
        ),
        (
            "e5-descriptor",
            vec![
                0x3b, 0x83, 0x82, 0xe5, 3, 0, 0, 0, 7, 8, 9, 0x84, 0x81, 0x85, 0x81, 0xfe,
            ],
            vec![
                ListItem::Reference {
                    value: 0,
                    offset: 2,
                },
                ListItem::Reference {
                    value: 4,
                    offset: 12,
                },
            ],
            vec![0, 4],
        ),
        (
            "09-field",
            vec![0x3b, 0x83, 0x82, 0x09, 0x84, 0x35, 0x81, 0x85, 0x81, 0xfe],
            vec![
                ListItem::FieldOf {
                    value: 3,
                    field: crate::native::feature_tree::CatiaFieldToken::Tag(0x35),
                    offset: 2,
                },
                ListItem::Reference {
                    value: 4,
                    offset: 6,
                },
            ],
            vec![4],
        ),
        (
            "09-descriptor-field",
            vec![
                0x3b, 0x83, 0x82, 0x09, 0xe5, 3, 0, 0, 0, 7, 8, 9, 0x84, 0x35, 0x81, 0x85, 0x81,
                0xfe,
            ],
            vec![
                ListItem::FieldOf {
                    value: 0,
                    field: crate::native::feature_tree::CatiaFieldToken::Tag(0x35),
                    offset: 2,
                },
                ListItem::Reference {
                    value: 4,
                    offset: 14,
                },
            ],
            vec![4],
        ),
    ];
    for (label, payload, expected_items, expected_refs) in cases {
        let mut stream = object_graph_from_records(&[
            object_graph_record(&[0x14, 0x01, 0x82, 0x82], &payload),
            object_graph_record(&[0x14, 0x01, 0x82, 0x84], &[0xfe]),
            object_graph_record(&[0x14, 0x01, 0x82, 0x85], &[0xfe]),
        ]);
        stream.extend(catalog_stream(&[
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "a",
            "b",
            "c",
            "_FtrList",
        ]));
        let native = crate::native::CatiaNative::decode(&stream);
        let record = &native.object_graphs[0].records[0];
        assert_eq!(record.payload.nonzero_list_openers, 1, "{label}");
        assert!(
            matches!(
                record.payload.fields.as_slice(),
                [
                    PayloadField::List {
                        declared_count: 3,
                        unclosed: false,
                        items,
                        offset: 0,
                    },
                    PayloadField::Terminator,
                ] if items == &expected_items
            ),
            "{label}: {:?}",
            record.payload.fields
        );
        let refs: Vec<_> = record
            .references
            .iter()
            .map(crate::native::CatiaObjectRecordReference::entity_id)
            .collect();
        assert_eq!(refs, expected_refs, "{label}");
        let bytes = outer_container_catpart(&stream).0;
        let decoded = crate::CatiaCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("decode nonzero opener list fixture");
        assert!(decoded.report().losses.iter().any(|loss| {
            loss.code == crate::loss::CatiaLossCode::HistoryObjectListOpenerAssumed.kind()
                && loss.count == Some(1)
        }));
    }
}

#[test]
fn repeated_lists_before_a_long_terminator_run_decode_without_rescanning() {
    use crate::object_graph::PayloadField;
    let mut payload = Vec::new();
    let lists = 500;
    let terminators = 2_000;
    for _ in 0..lists {
        payload.extend_from_slice(&[0x3b, 0x82, 0x81]);
    }
    payload.resize(payload.len() + terminators, 0xfe);
    let decoded = decode_payload(&payload).expect("payload decodes");
    let list_count = decoded
        .fields
        .iter()
        .filter(|field| {
            matches!(
                field,
                PayloadField::List {
                    declared_count: 2,
                    ..
                }
            )
        })
        .count();
    assert_eq!(list_count, lists);
    assert_eq!(decoded.fields.len(), lists + terminators);
}

#[test]
fn scan_with_inventory_binds_direct_and_value_block_catalogs() {
    let mut stream = Vec::new();
    for _ in 0..64 {
        stream.extend_from_slice(&[0x7c, 0x08, 0x01, 0x00, 0x00, 0x00]);
    }
    let direct_pos = stream.len();
    let direct_graph =
        object_graph_from_records(&[object_graph_record(&[0x14, 0x01, 0x82, 0x82], &[0xfe])]);
    stream.extend_from_slice(&direct_graph);
    let direct_catalog_pos = stream.len();
    stream.extend_from_slice(&catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "a",
    ]));

    let via_block_pos = stream.len();
    stream.extend_from_slice(&direct_graph);
    let value_block = [0x7c, 0x0b, 0x06, 0x00, 0x00, 0x00, 0xfe];
    stream.extend_from_slice(&value_block);
    let block_catalog_pos = stream.len();
    stream.extend_from_slice(&catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "b",
    ]));

    let mut catalogs = crate::catalog::parse(&stream).catalogs;
    let mut dup = catalogs[0].clone();
    dup.entries.push(crate::catalog::CatalogEntry {
        ordinal: 5,
        pos: 0,
        value: "extra".to_owned(),
    });
    catalogs.push(dup);
    let value_blocks = crate::value_block::parse(&stream);
    let scanned = super::scan_with_inventory(
        &stream,
        &std::collections::HashMap::new(),
        &catalogs,
        &value_blocks,
    );
    assert_eq!(scanned.graphs.len(), 2);
    assert_eq!(scanned.graphs[0].pos, direct_pos);
    assert_eq!(scanned.graphs[0].catalog_pos, Some(direct_catalog_pos));
    assert_eq!(scanned.graphs[1].pos, via_block_pos);
    assert_eq!(scanned.graphs[1].catalog_pos, Some(block_catalog_pos));
    let mut catalog_by_pos = std::collections::HashMap::new();
    for schema in &catalogs {
        catalog_by_pos.entry(schema.pos).or_insert(schema);
    }
    assert_eq!(catalog_by_pos[&direct_catalog_pos].entries.len(), 5);
}

#[test]
fn object_graph_payload_reads_fixed_width_escaped_values() {
    use crate::object_graph::PayloadField;

    let records = [
        object_graph_record(
            &[0x14, 0x01, 0x84, 0x82],
            &[
                0x80, 0x78, 0x56, 0x34, 0x12, 0x81, 0x83, 0x81, 0x80, 0xef, 0xcd, 0xab, 0x89, 0xfe,
            ],
        ),
        object_graph_record(&[0x14, 0x01, 0x85, 0x82], &[0xfe]),
    ];
    let bytes = object_graph_from_records(&records);
    let graph = parse(&bytes).expect("fixed-width object payload");
    assert_eq!(
        graph.records[0].payload().fields,
        [
            PayloadField::Atom {
                value: 0x1234_5678,
                offset: 0,
            },
            PayloadField::Reference {
                value: 2,
                offset: 5,
            },
            PayloadField::Reference {
                value: 0x89ab_cdef,
                offset: 7,
            },
            PayloadField::Terminator,
        ]
    );
    let native =
        crate::native::CatiaNative::decode(&sequential_entity_backed_object_graph(&records));
    assert_eq!(
        native.object_graphs[0].records[0].references,
        [
            crate::native::CatiaObjectRecordReference::from_parts(
                2,
                5,
                crate::native::CatiaObjectRecordReferenceSource::Field,
                false,
                Some(native.object_graphs[0].records[1].id.clone()),
                native.object_graphs[0].records[1].design_object.clone(),
            ),
            crate::native::CatiaObjectRecordReference::from_parts(
                0x89ab_cdef,
                7,
                crate::native::CatiaObjectRecordReferenceSource::Field,
                false,
                None,
                None,
            ),
        ]
    );
}

#[test]
fn incomplete_object_payload_tags_do_not_consume_the_terminator() {
    for tag in [0x81, 0x3a, 0x39, 0x7a] {
        let bytes = object_graph_from_records(&[object_graph_record(
            &[0x14, 0x01, 0x81, 0x81],
            &[tag, 0xfe],
        )]);
        let graph = parse(&bytes).expect("terminated tagged payload");
        let record = &graph.records[0];
        let field = if tag == 0x81 {
            crate::object_graph::PayloadField::Reference {
                value: 0,
                offset: 0,
            }
        } else {
            crate::object_graph::PayloadField::Atom {
                value: u32::from(tag),
                offset: 0,
            }
        };

        assert_eq!(
            record.payload().fields,
            [field, crate::object_graph::PayloadField::Terminator]
        );
        assert!(
            crate::native::CatiaNative::decode(&bytes).object_graphs[0].records[0]
                .references
                .is_empty()
        );
    }
}

#[test]
fn incomplete_object_lists_do_not_assert_reference_links() {
    let bytes = object_graph_from_records(&[
        object_graph_record(
            &[0x14, 0x01, 0x82, 0x82],
            &[0x3b, 0x83, 0x81, 0x83, 0x81, 0xfe],
        ),
        object_graph_record(&[0x14, 0x01, 0x82, 0x83], &[0xfe]),
    ]);
    let native = crate::native::CatiaNative::decode(&bytes);

    assert!(native.object_graphs[0].records[0].references.is_empty());
    assert!(native.design_objects[0].relations.is_empty());
    assert!(matches!(
        &native.object_graphs[0].records[0].payload.fields[0],
        crate::object_graph::PayloadField::List {
            declared_count: 3,
            items,
            ..
        } if items == &[crate::object_graph::ListItem::Reference {
            value: 2,
            offset: 2,
        }]
    ));
}

#[test]
fn a_list_count_that_exceeds_its_closed_items_asserts_no_reference() {
    let bytes = object_graph_from_records(&[
        object_graph_record(
            &[0x14, 0x01, 0x82, 0x82],
            &[0x3b, 0x84, 0x81, 0x83, 0x81, 0x83, 0x81, 0xfe],
        ),
        object_graph_record(&[0x14, 0x01, 0x82, 0x83], &[0xfe]),
    ]);
    let native = crate::native::CatiaNative::decode(&bytes);
    let record = &native.object_graphs[0].records[0];

    assert!(record.references.is_empty());
    assert!(native.design_objects[0].relations.is_empty());
    assert!(matches!(
        record.payload.fields.as_slice(),
        [
            crate::object_graph::PayloadField::List {
                declared_count: 4,
                items,
                ..
            },
            crate::object_graph::PayloadField::Terminator,
        ] if items.len() == 2
    ));
}

#[test]
fn incomplete_object_list_headers_do_not_consume_the_payload_terminator() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x82, 0x82],
        &[0x3b, 0xfe],
    )]);
    let native = crate::native::CatiaNative::decode(&bytes);
    let record = &native.object_graphs[0].records[0];

    assert_eq!(
        record.payload.fields,
        [
            crate::object_graph::PayloadField::Atom {
                value: 0x3b,
                offset: 0,
            },
            crate::object_graph::PayloadField::Terminator,
        ]
    );
    assert!(record.references.is_empty());
    assert!(native.design_objects[0].relations.is_empty());
}

#[test]
fn outer_object_graph_resolves_class_names_from_following_schema() {
    let mut bytes = object_graph_stream();
    let graph_len = bytes.len();
    bytes.extend(value_block_stream(&[0x81]));
    let catalog_pos = bytes.len();
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Sketch",
    ]));

    let graph = parse(&bytes).expect("object graph with schema");
    assert_eq!(graph.total_len, graph_len);
    assert_eq!(graph.catalog_pos, Some(catalog_pos));
    assert_eq!(graph.records[0].roles().class_ref, Some(3));
    assert_eq!(graph.records[1].roles().class_ref, Some(4));
    let class_entity = |identity, tag| {
        entity_table_record_with_definition_and_value(identity, &[0x00, 0x00, tag, tag], &[])
    };
    let mut native_bytes = class_entity(1, 0x37);
    native_bytes.extend(class_entity(2, 0x38));
    native_bytes.push(0xde);
    native_bytes.extend_from_slice(&bytes);
    let native = crate::native::CatiaNative::decode(&native_bytes);
    assert_eq!(
        native.object_graphs[0].catalog,
        Some(native.catalogs[0].id.clone())
    );
    assert_eq!(
        native.object_graphs[0].records[0].class_entry(),
        Some(native.catalogs[0].entries[3].id.as_str())
    );
    assert_eq!(
        native.object_graphs[0].records[1].class_entry(),
        Some(native.catalogs[0].entries[4].id.as_str())
    );
    assert_eq!(
        native.design_objects[0].field_classes,
        [
            crate::native::CatiaDesignClass {
                entry: native.catalogs[0].entries[3].id.clone(),
                name: String::new(),
            },
            crate::native::CatiaDesignClass {
                entry: native.catalogs[0].entries[4].id.clone(),
                name: "Sketch".to_string(),
            },
        ]
    );
    assert_eq!(
        native.design_objects[0].owner_class,
        Some(crate::native::CatiaDesignClass {
            entry: native.catalogs[0].entries[4].id.clone(),
            name: "Sketch".to_string(),
        })
    );
    assert_eq!(native.design_objects[0].owner_storage_ref, None);
}

#[test]
fn outer_object_graph_parser_preserves_every_root() {
    let first = object_graph_stream();
    let mut bytes = first.clone();
    bytes.extend(object_graph_vm_stream());
    let graphs = parse_all(&bytes);
    assert_eq!(graphs.len(), 2);
    assert_eq!(graphs[0].pos, 0);
    assert_eq!(graphs[1].pos, first.len());
}

#[test]
fn outer_object_graph_suppresses_roots_inside_framed_payloads() {
    let nested =
        object_graph_from_records(&[object_graph_record(&[0x14, 0x01, 0x81, 0x81], &[0xfe])]);
    let mut payload = vec![0xe5];
    payload.extend_from_slice(
        &u32::try_from(nested.len())
            .expect("fixture nested graph length")
            .to_le_bytes(),
    );
    payload.extend_from_slice(&nested);
    payload.push(0xfe);
    let outer =
        object_graph_from_records(&[object_graph_record(&[0x14, 0x01, 0x81, 0x81], &payload)]);

    let graphs = parse_all(&outer);
    assert_eq!(graphs.len(), 1);
    assert_eq!(graphs[0].pos, 0);
}

#[test]
fn outer_object_graph_resolves_paged_class_ordinals() {
    let records = [
        object_graph_record(&[0x14, 0x01, 0xd1, 0x89, 0x83], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x82, 0x83], &[0xfe]),
    ];
    let mut bytes = object_graph_from_records(&records);
    let mut names = vec!["field"; 138];
    names[0] = "CATCatalogManager";
    names[1] = "catalogManager";
    names[2] = "catalogLinks";
    names[3] = "";
    names[137] = "Pad";
    let mut schema = vec![0x7c, 0x02, 0, 0, 0, 0, 0xd1, 0x8a];
    for name in names {
        schema.push(u8::try_from(name.len() + 1).expect("fixture schema name length"));
        schema.extend_from_slice(name.as_bytes());
    }
    let schema_len = u32::try_from(schema.len()).expect("fixture schema length");
    schema[2..6].copy_from_slice(&schema_len.to_le_bytes());
    bytes.extend(schema);
    let graph = parse(&bytes).expect("paged class graph");
    assert_eq!(graph.records[0].roles().class_ref, Some(137));
}

#[test]
fn object_graph_payload_does_not_consume_terminator_as_fixed_width_atom_data() {
    use crate::object_graph::PayloadField;

    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x81, 0x83],
        &[0x8d, 0x80, 0x8f, 0x81, 0x8b, 0xfe],
    )]);
    let graph = parse(&bytes).expect("terminator-bounded object payload");

    assert_eq!(
        graph.records[0].payload().fields,
        [
            PayloadField::Atom {
                value: 13,
                offset: 0,
            },
            PayloadField::Atom {
                value: 0,
                offset: 1,
            },
            PayloadField::Atom {
                value: 15,
                offset: 2,
            },
            PayloadField::Reference {
                value: 10,
                offset: 3,
            },
            PayloadField::Terminator,
        ]
    );
}

#[test]
fn object_graph_payload_does_not_consume_terminator_as_paged_atom_data() {
    use crate::object_graph::PayloadField;

    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x81, 0x83],
        &[0x8d, 0xd2, 0xfe],
    )]);
    let graph = parse(&bytes).expect("terminator-bounded paged atom");

    assert_eq!(
        graph.records[0].payload().fields,
        [
            PayloadField::Atom {
                value: 13,
                offset: 0,
            },
            PayloadField::Atom {
                value: 0xd2,
                offset: 1,
            },
            PayloadField::Terminator,
        ]
    );
}

#[test]
fn outer_object_graph_vm_reads_list_identities_and_null_handles() {
    use crate::object_graph::{HeadToken, ListItem, PayloadField, PayloadSubtype};

    let graph = parse(&object_graph_vm_stream()).unwrap();
    assert!(graph.records[0].head().contains(&HeadToken::NullHandle));
    assert_eq!(graph.records[0].subtype(), PayloadSubtype::ListAggregator);
    assert!(matches!(
        &graph.records[0].payload().fields[0],
        PayloadField::List { items, .. }
            if items == &vec![
                ListItem::Reference {
                    value: 5,
                    offset: 2,
                },
                ListItem::Reference {
                    value: 9,
                    offset: 4,
                },
                ListItem::Reference {
                    value: 5121,
                    offset: 7,
                },
            ]
    ));
}

#[test]
fn an_object_payload_reads_3c_as_an_atom() {
    use crate::object_graph::PayloadField;

    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x81, 0x83],
        &[0x3c, 0xfe],
    )]);
    let graph = parse(&bytes).expect("literal 3c payload");
    assert_eq!(
        graph.records[0].payload().fields,
        [
            PayloadField::Atom {
                value: 0x3c,
                offset: 0,
            },
            PayloadField::Terminator,
        ]
    );
}

#[test]
fn outer_surface_alias_parser_reads_fixed_core() {
    use crate::object_graph::AliasLead;

    let rows = surface_aliases(&surface_alias_stream(), &[]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].lead(), AliasLead::SurfaceSupportStorage);
    assert_eq!(rows[0].tag(), 0x0012_3456);
    assert_eq!(rows[0].tag_raw, 0xab12_3456);
    assert_eq!(rows[0].entity_record_ordinal(), 7);
    assert_eq!((rows[0].f2, rows[0].f3), (0x1122_3344, 0x5566_7788));
}

#[test]
fn outer_alias_parser_classifies_both_ordinal_linked_storage_leads() {
    use crate::object_graph::AliasLead;

    for (lead, expected) in [
        (0x8eu32, AliasLead::E5LinkedSurfaceStorage),
        (0x8fu32, AliasLead::OrdinalLinkedStorage8f),
    ] {
        let mut bytes = surface_alias_stream();
        bytes[..4].copy_from_slice(&lead.to_le_bytes());
        let [row] = surface_aliases(&bytes, &[])
            .try_into()
            .expect("one ordinal-linked alias row");
        assert_eq!(row.lead(), expected);
        assert_eq!(row.entity_record_ordinal(), 7);
    }
}

#[test]
fn outer_alias_parser_rejects_0133_without_nullable_storage_framing() {
    let mut bytes = surface_alias_stream();
    bytes[..4].copy_from_slice(&0x0000_0133u32.to_le_bytes());
    assert!(surface_aliases(&bytes, &[]).is_empty());
}

#[test]
fn outer_alias_parser_rejects_marker_literals_without_an_alias_lead() {
    for lead in [0u32, 0x15] {
        let mut bytes = surface_alias_stream();
        bytes[..4].copy_from_slice(&lead.to_le_bytes());
        assert!(surface_aliases(&bytes, &[]).is_empty());
    }
}

#[test]
fn outer_alias_parser_closes_group_header_and_overlapping_target_slot() {
    let mut bytes = vec![0x02, 0x00];
    bytes.extend_from_slice(&0xafu32.to_le_bytes());
    bytes.extend_from_slice(&0x148u32.to_le_bytes());
    bytes.extend_from_slice(&[0x00, 0x05, 0x00, 0x01, 0x00, 0x00, 0x00, 0x30, 0x00, 0x00]);
    let mut alias = surface_alias_stream();
    alias[15..19].copy_from_slice(&0x0000_017bu32.to_le_bytes());
    bytes.extend(alias);

    let [row] = surface_aliases(&bytes, &[])
        .try_into()
        .expect("one grouped alias row");
    let group = row.group.as_ref().expect("exact group header");
    assert_eq!(group.prototype, 0xaf);
    assert_eq!(group.group_id, 0x148);
    assert_eq!(group.target_slot, 0x17b);
    assert_eq!(group.storage_prefix, [0x01, 0x00, 0x00, 0x00]);
    assert_eq!(row.entity_record_ordinal(), 0x7b);

    bytes[10] = 1;
    let [row] = surface_aliases(&bytes, &[])
        .try_into()
        .expect("one ungrouped alias row");
    assert!(row.group.is_none());
}

#[test]
fn outer_alias_group_parser_accepts_each_bounded_storage_prefix() {
    for storage in [
        &[0x00, 0x00, 0x00][..],
        &[0x01, 0x00, 0x00, 0x00],
        &[0x01, 0x01, 0x00, 0x7c, 0x02, 0x00, 0x00],
        &[0x01, 0x00, 0x01, 0x00, 0x7c, 0x02, 0x00, 0x00],
    ] {
        let mut bytes = vec![0x02, 0x00];
        bytes.extend_from_slice(&0xafu32.to_le_bytes());
        bytes.extend_from_slice(&0x147u32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x05, 0x00, 0x01, 0x00, 0x00, 0x00, 0x30, 0x00, 0x00]);
        bytes.extend_from_slice(storage);
        let mut alias = surface_alias_stream();
        alias.drain(..4);
        alias[11..15].copy_from_slice(&0x0000_017du32.to_le_bytes());
        bytes.extend(alias);

        let [row] = surface_aliases(&bytes, &[])
            .try_into()
            .expect("one grouped alias row");
        let group = row.group.expect("bounded group storage");
        assert_eq!(group.storage_prefix, storage);
        assert_eq!(group.target_slot, 0x17d);
    }
}

#[test]
fn outer_surface_alias_parser_retains_zero_low_tag_bits() {
    let mut bytes = surface_alias_stream();
    bytes[8..12].copy_from_slice(&0xab00_0000u32.to_le_bytes());

    let rows = surface_aliases(&bytes, &[]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tag(), 0);
    assert_eq!(rows[0].tag_raw, 0xab00_0000);
    assert_eq!(rows[0].entity_record_ordinal(), 7);
    assert_eq!((rows[0].f2, rows[0].f3), (0x1122_3344, 0x5566_7788));
}

#[test]
fn outer_surface_alias_parser_requires_the_lead_word() {
    let bytes = surface_alias_stream();
    assert!(surface_aliases(&bytes[4..], &[]).is_empty());
}

#[test]
fn payload_size_preserves_atom_encoding_width() {
    let compact = decode_payload(&[0x83, 0xfe]).unwrap();
    let wide = decode_payload(&[0xd1, 0x02, 0xfe]).unwrap();
    assert_eq!(compact.fields, wide.fields);
    assert_eq!(compact.size, 2);
    assert_eq!(wide.size, 3);
}

#[test]
fn object_record_wire_checks_derived_roles() {
    let record = super::ObjectRecord {
        pos: 0,
        total_len: 8,
        lead: 0,
        body: super::ObjectRecordBody::Inline(vec![0, 0xfe]),
    };
    let mut wire = json::to_value(&record).unwrap();
    assert_eq!(
        json::from_value::<super::ObjectRecord>(wire.clone()).unwrap(),
        record
    );
    wire["owner_ref"] = cadmpeg_core::json!(2);
    assert!(json::from_value::<super::ObjectRecord>(wire).is_err());
}

#[test]
fn object_record_body_wire_rejects_a_subtype_disagreeing_with_the_payload() {
    let record = ObjectRecord {
        pos: 0,
        total_len: 14,
        lead: 0x12,
        body: super::ObjectRecordBody::Nested {
            head: Vec::new(),
            payload: decode_payload(&[0xe5, 1, 0, 0, 0, 0xaa, 0xfe]).expect("blob payload"),
        },
    };
    let mut wire = json::to_value(&record).unwrap();
    assert_eq!(
        wire["body"]["Nested"]["subtype"],
        cadmpeg_core::json!("Blob")
    );
    assert_eq!(
        json::from_value::<ObjectRecord>(wire.clone()).unwrap(),
        record
    );

    wire["body"]["Nested"]["subtype"] = cadmpeg_core::json!("Empty");
    let error = json::from_value::<ObjectRecord>(wire)
        .unwrap_err()
        .to_string();
    assert!(error.contains("subtype"), "{error}");
}

#[test]
fn payload_field_wire_rejects_a_declared_len_disagreeing_with_the_blob() {
    use crate::object_graph::PayloadField;

    let field = PayloadField::Blob {
        bytes: vec![1, 2, 3].into(),
        offset: 4,
    };
    let mut wire = json::to_value(&field).unwrap();
    assert_eq!(wire["Blob"]["declared_len"], cadmpeg_core::json!(3));
    assert_eq!(
        json::from_value::<PayloadField>(wire.clone()).unwrap(),
        field
    );

    wire["Blob"]["declared_len"] = cadmpeg_core::json!(2);
    let error = json::from_value::<PayloadField>(wire)
        .unwrap_err()
        .to_string();
    assert!(error.contains("declared_len"), "{error}");
}

#[test]
fn object_payload_decodes_a_field_and_a_list_item() {
    for payload in [&[0x83, 0xfe][..], &[0x3b, 0x81, 0x82, 0xfe][..]] {
        assert!(decode_payload(payload).is_some());
    }
}

#[test]
fn grouped_alias_storage_yields_one_surface_alias() {
    let mut bytes = vec![0x02, 0x00];
    bytes.extend_from_slice(&0xafu32.to_le_bytes());
    bytes.extend_from_slice(&0x148u32.to_le_bytes());
    bytes.extend_from_slice(&[0x00, 0x05, 0x00, 0x01, 0x00, 0x00, 0x00, 0x30, 0x00, 0x00]);
    bytes.extend(surface_alias_stream());

    assert_eq!(surface_aliases(&bytes, &[]).len(), 1);
}

/// The head `12 84 82` is covered by both head grammars. The heads that one
/// grammar covers settle its form for all graphs of the document.
#[test]
fn a_head_with_two_readings_has_the_form_of_the_other_heads() {
    let graph = |heads: &[&[u8]]| {
        let records = heads
            .iter()
            .map(|head| object_graph_record(head, &[0xfe]))
            .collect::<Vec<_>>();
        object_graph_from_records(&records)
    };
    let twofold: &[&[u8]] = &[&[0x12, 0x84, 0x82], &[0x10, 0x82]];
    let class_lead: &[&[u8]] = &[&[0x22, 0x84, 0x82]];
    let marked: &[&[u8]] = &[&[0x14, 0x01, 0x84, 0x82]];
    let as_marked = [(Some(3), Some(1)), (None, Some(1))];
    let as_class_lead = [(Some(1), None), (Some(1), None)];
    for (graphs, roles, assumed) in [
        (vec![twofold, class_lead], as_class_lead, 0),
        (vec![class_lead, twofold], as_class_lead, 0),
        (vec![twofold, marked], as_marked, 0),
        (vec![twofold], as_marked, 2),
        (vec![twofold, class_lead, marked], as_marked, 2),
        (
            vec![twofold, class_lead, class_lead, marked],
            as_class_lead,
            2,
        ),
    ] {
        let bytes = graphs
            .iter()
            .flat_map(|heads| graph(heads))
            .collect::<Vec<_>>();
        let scan = scan(&bytes, &std::collections::HashMap::new());
        assert_eq!(scan.graphs.len(), graphs.len());
        assert_eq!(scan.assumed_heads, assumed, "{graphs:x?}");
        let read = scan
            .graphs
            .iter()
            .find(|graph| graph.records.len() == 2)
            .expect("the graph of the heads with two readings");
        let read = read
            .records
            .iter()
            .map(|record| (record.roles().class_ref, record.roles().owner))
            .collect::<Vec<_>>();
        assert_eq!(read, roles, "{graphs:x?}");
    }
}

/// `levels` object graphs, each inside a blob of the graph around it. Bytes
/// after the last record make every graph fail at its end.
fn failing_graph_tower(levels: usize) -> Vec<u8> {
    let mut inner = Vec::new();
    for _ in 0..levels {
        let mut payload = vec![0xe5];
        payload.extend(
            u32::try_from(inner.len())
                .expect("fixture blob length")
                .to_le_bytes(),
        );
        payload.append(&mut inner);
        payload.push(0xfe);
        inner =
            object_graph_from_records(&[object_graph_record(&[0x14, 0x01, 0x82, 0x83], &payload)]);
        inner.push(0xaa);
        let length = u32::try_from(inner.len()).expect("fixture graph length");
        inner[2..6].copy_from_slice(&length.to_le_bytes());
    }
    inner
}

#[test]
fn failing_nested_graphs_stop_at_the_walk_allowance() {
    const LEVELS: usize = 64;
    let scan = scan(
        &failing_graph_tower(LEVELS),
        &std::collections::HashMap::new(),
    );
    assert!(scan.graphs.is_empty());
    assert!(scan.bounded_candidates > 0);
    assert!(scan.bounded_candidates < LEVELS);

    let mut refusal = crate::nurbs::LaneRefusals::new();
    refusal.push_object_graph_scan_bounded(scan.bounded_candidates);
    let notes = refusal.take_notes();
    let [note] = notes.as_slice() else {
        panic!("one bounded object-graph scan");
    };
    assert_eq!(
        note.code,
        crate::loss::CatiaLossCode::SourceObjectGraphScanBounded.kind()
    );
    assert!(note
        .message
        .contains("bound of 16 walked record bytes per input byte"));
}

#[test]
fn a_graph_after_a_few_failing_graphs_is_still_read() {
    let mut bytes = failing_graph_tower(4);
    bytes.extend(object_graph_stream());
    let scan = scan(&bytes, &std::collections::HashMap::new());
    assert_eq!(scan.graphs.len(), 1);
    assert_eq!(scan.bounded_candidates, 0);
}
