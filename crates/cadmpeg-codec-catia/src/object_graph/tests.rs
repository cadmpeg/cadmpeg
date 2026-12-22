// SPDX-License-Identifier: Apache-2.0
//! Object-graph parser tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

mod aliases;

use super::{HeadOwner, ObjectRecord};
use cadmpeg_core::serde_erase::json;

#[test]
fn payload_field_borrowed_wire_preserves_json_bytes() {
    let fields = [
        super::PayloadField::Blob {
            bytes: vec![1, 2, 3].into(),
            offset: 4,
        },
        super::PayloadField::List {
            declared_count: 1,
            items: Vec::new(),
            unclosed: true,
            offset: 5,
        },
        super::PayloadField::BulkTable {
            count: 0,
            rows: Vec::new(),
            offset: 6,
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
use crate::test_support::test_object_graph::{
    catalog_stream, entity_backed_object_graph, inline_object_graph_record,
    object_graph_ambiguous_3c_stream, object_graph_bulk_table_stream, object_graph_from_records,
    object_graph_record, object_graph_stream, object_graph_vm_stream, owned_separator_fields,
    separator_head, sequential_entity_backed_object_graph, value_block_stream,
};

use super::parse;

use super::parse_all;

use super::parse_all_with_paired_roots;

use super::decode_payload;

fn owner_ref(record: &ObjectRecord) -> Option<u32> {
    match record.roles().owner {
        Some(HeadOwner::Entity(value)) => Some(value),
        Some(HeadOwner::UnassignedLiteral(_)) | None => None,
    }
}

#[test]
fn outer_object_graph_parser_reads_nested_heads_and_payload_fields() {
    use crate::object_graph::{PayloadField, PayloadSubtype};

    let graph = parse(&object_graph_stream()).unwrap();
    assert_eq!(graph.records.len(), 2);
    assert_eq!(owner_ref(&graph.records[0]), Some(2));
    assert_eq!(graph.records[0].roles().class_ref, None);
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
        object_graph_record(&separator_head(0x04, 0xa4, 2, None), &[0xfe]),
    ];
    let graph = parse(&object_graph_from_records(&records)).expect("length-closing object payload");
    assert_eq!(graph.records.len(), 2);
    assert_eq!(owner_ref(&graph.records[0]), None);
    assert_eq!(graph.records[0].roles().class_ref, None);
    assert_eq!(
        &graph.records[0].head()[graph.records[0].head().len() - 2..],
        [
            crate::object_graph::HeadToken::Reference(2),
            crate::object_graph::HeadToken::Reference(3),
        ]
    );
}

#[test]
fn outer_object_graph_rejects_ambiguous_length_closing_child_frames() {
    let mut first = object_graph_record(&separator_head(0x04, 0xa3, 2, None), &[0xfe]);
    let fake = 8;
    first.splice(fake..fake, [0x7c, 0x0a, 0, 0, 0, 0]);
    let closing_len = u32::try_from(first.len() - fake).expect("fixture child length");
    first[fake + 2..fake + 6].copy_from_slice(&closing_len.to_le_bytes());
    let record_len = u32::try_from(first.len()).expect("fixture record length");
    first[2..6].copy_from_slice(&record_len.to_le_bytes());

    let second = object_graph_record(&separator_head(0x04, 0xa4, 2, None), &[0xfe]);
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
        let bytes = object_graph_from_records(&[object_graph_record(
            &separator_head(0x04, 0xa1, 1, None),
            payload,
        )]);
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
fn object_graph_payload_reads_tagged_fixed_width_references() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x04],
        &[
            0x81, 0x80, 0xfe, 0x1e, 0, 0, 0x81, 0x32, 0xeb, 0, 0, 0, 0xfe,
        ],
    )]);
    let graph = parse(&bytes).expect("tagged fixed-width references");

    assert!(matches!(
        graph.records[0].payload().fields.as_slice(),
        [
            crate::object_graph::PayloadField::Reference { value: 7934, .. },
            crate::object_graph::PayloadField::Reference { value: 235, .. },
            crate::object_graph::PayloadField::Terminator,
        ]
    ));
}

#[test]
fn empty_object_list_leaves_the_next_field_to_the_payload() {
    let bytes = object_graph_from_records(&[
        object_graph_record(
            &separator_head(0x04, 0xa1, 1, None),
            &[0x3b, 0x81, 0x32, 2, 0, 0, 0, 0xfe],
        ),
        object_graph_record(&separator_head(0x04, 0xa1, 2, None), &[0xfe]),
    ]);
    let native = crate::native::CatiaNative::decode(&bytes);

    assert!(matches!(
        native.object_graphs[0].records[0].payload.fields.as_slice(),
        [
            crate::object_graph::PayloadField::List {
                declared_count: 1,
                items,
                unclosed: false,
                ..
            },
            crate::object_graph::PayloadField::Reference {
                value: 2,
                offset: 2,
            },
            crate::object_graph::PayloadField::Terminator,
        ] if items.is_empty()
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
    let bytes = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa1, 1, None),
        &[0xfe],
    )]);
    let graph = parse(&bytes).expect("one-record object graph");

    assert_eq!(graph.records.len(), 1);
    assert_eq!(owner_ref(&graph.records[0]), Some(1));
    assert_eq!(graph.records[0].roles().class_ref, None);
    assert_eq!(
        graph.records[0].subtype(),
        crate::object_graph::PayloadSubtype::Empty
    );
}

#[test]
fn outer_object_graph_preserves_inline_records() {
    let nested = object_graph_record(&separator_head(0x04, 0xa1, 1, None), &[0xfe]);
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

    let [graph] = parse_all_with_paired_roots(&bytes, &paired_roots)
        .try_into()
        .expect("one entity-paired object graph");
    assert_eq!(graph.records[0].lead, 0x00);
    assert_eq!(graph.records[0].inline_body(), Some(body.as_slice()));
    assert!(graph.records[0].head().is_empty());

    assert!(
        parse_all_with_paired_roots(&bytes, &std::collections::HashMap::from([(0, 2)]),).is_empty()
    );
}

#[test]
fn object_graph_payload_lists_keep_persistent_identities() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa1, 1, None),
        &[
            0x3b, 0x83, 0x81, 0xd7, 0xc2, 0x80, 0x78, 0x56, 0x34, 0x12, 0x84, 0x80, 0x21, 0x43,
            0x65, 0x07, 0xfe,
        ],
    )]);
    let graph = parse(&bytes).expect("list of keyed members");

    assert!(matches!(
        graph.records[0].payload().fields.as_slice(),
        [
            crate::object_graph::PayloadField::List {
                declared_count: 3,
                items,
                unclosed: false,
                ..
            },
            crate::object_graph::PayloadField::Terminator,
        ] if items == &[
            crate::object_graph::ListItem::Reference {
                value: 1730,
                offset: 2,
            },
            crate::object_graph::ListItem::Atom {
                value: 0x1234_5678,
                offset: 5,
            },
            crate::object_graph::ListItem::Reference {
                value: 3,
                offset: 10,
            },
            crate::object_graph::ListItem::Atom {
                value: 0x0765_4321,
                offset: 11,
            },
        ]
    ));
}

#[test]
fn object_graph_payload_preserves_nonterminal_fe_atoms() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa1, 1, None),
        &[0x85, 0x81, 0xfe, 0x81, 0xfe],
    )]);
    let graph = parse(&bytes).expect("interior FE atom");

    assert!(matches!(
        graph.records[0].payload().fields.as_slice(),
        [
            crate::object_graph::PayloadField::Atom { value: 5, .. },
            crate::object_graph::PayloadField::Reference {
                value: 0xfd,
                offset: 1,
            },
            crate::object_graph::PayloadField::Atom { value: 0x81, .. },
            crate::object_graph::PayloadField::Terminator,
        ]
    ));
}

#[test]
fn list_tag_without_a_member_run_is_an_atom() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa1, 1, None),
        &[0x3b, 0x82, 0xfe, 0x85, 0xfe],
    )]);
    let graph = parse(&bytes).expect("list tag before an interior FE");

    assert!(matches!(
        graph.records[0].payload().fields.as_slice(),
        [
            crate::object_graph::PayloadField::Atom {
                value: 0x3b,
                offset: 0,
            },
            crate::object_graph::PayloadField::Atom {
                value: 2,
                offset: 1,
            },
            crate::object_graph::PayloadField::Atom {
                value: 0xfe,
                offset: 2,
            },
            crate::object_graph::PayloadField::Atom {
                value: 5,
                offset: 3,
            },
            crate::object_graph::PayloadField::Terminator,
        ]
    ));
}

#[test]
fn outer_object_graph_keeps_adjacent_compact_head_references_separate() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa3, 1, Some(4)),
        &[0xfe],
    )]);
    let graph = parse(&bytes).expect("compact object head");
    let record = &graph.records[0];

    assert_eq!(owner_ref(record), Some(1));
    assert_eq!(record.roles().class_ref, None);
    assert_eq!(record.roles().storage_ref, Some(4));
    assert_eq!(
        &record.head()[2..],
        [
            crate::object_graph::HeadToken::Reference(0x23),
            crate::object_graph::HeadToken::Reference(1),
            crate::object_graph::HeadToken::Reference(4),
        ]
    );
}

#[test]
fn outer_object_graph_does_not_slide_head_roles_across_null_handles() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x04, 0x01, 0xa3, 0x83, 0xff, 0xff, 0xff, 0xff, 0x83],
        &[0xfe],
    )]);
    let graph = parse(&bytes).expect("null-interrupted object head");
    let record = &graph.records[0];

    assert_eq!(owner_ref(record), Some(2));
    assert_eq!(record.roles().class_ref, None);
    assert_eq!(record.roles().storage_ref, None);
    assert!(matches!(
        record.head().last(),
        Some(crate::object_graph::HeadToken::Reference(3))
    ));
}

#[test]
fn outer_object_graph_does_not_promote_unassigned_head_bytes() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x04, 0x01, 0xe5, 0xff, 0xff, 0xff, 0xe4],
        &[0xfe],
    )]);
    let graph = parse(&bytes).expect("literal head bytes");

    assert_eq!(owner_ref(&graph.records[0]), None);
    assert_eq!(graph.records[0].roles().class_ref, None);
    assert_eq!(graph.records[0].roles().storage_ref, None);
    assert_eq!(
        &graph.records[0].head()[2..],
        [
            crate::object_graph::HeadToken::Literal(0xe5),
            crate::object_graph::HeadToken::Literal(0xff),
            crate::object_graph::HeadToken::Literal(0xff),
            crate::object_graph::HeadToken::Literal(0xff),
            crate::object_graph::HeadToken::Literal(0xe4),
        ]
    );
}

#[test]
fn outer_object_graph_requires_the_head_separator_for_relations() {
    let bytes =
        object_graph_from_records(&[object_graph_record(&[0x04, 0x82, 0x83, 0x84], &[0xfe])]);
    let graph = parse(&bytes).expect("retained malformed head");

    assert_eq!(owner_ref(&graph.records[0]), None);
    assert_eq!(graph.records[0].roles().class_ref, None);
    assert_eq!(graph.records[0].roles().storage_ref, None);
    assert!(graph.records[0]
        .head()
        .iter()
        .any(|token| matches!(token, crate::object_graph::HeadToken::Reference(2))));
}

#[test]
fn outer_object_graph_reads_compact_owner_and_field_roles() {
    let bytes = object_graph_from_records(&[
        object_graph_record(&[0x02, 0x82], &[0xfe]),
        object_graph_record(&[0x12, 0x82, 0x83], &[0xfe]),
        object_graph_record(&[0x52, 0x82, 0x83, 0x84], &[0xfe]),
    ]);
    let graph = parse(&bytes).expect("compact heads");

    assert_eq!(owner_ref(&graph.records[0]), Some(2));
    assert_eq!(graph.records[0].roles().class_ref, None);
    assert_eq!(owner_ref(&graph.records[1]), Some(2));
    assert_eq!(graph.records[1].roles().class_ref, Some(3));
    assert_eq!(graph.records[1].roles().storage_ref, None);
    assert_eq!(owner_ref(&graph.records[2]), Some(2));
    assert_eq!(graph.records[2].roles().class_ref, Some(3));
    assert_eq!(graph.records[2].roles().storage_ref, Some(4));
}

#[test]
fn outer_object_graph_reads_extended_compact_owner_roles() {
    let bytes = object_graph_from_records(&[
        object_graph_record(&[0x12, 0x82, 0x80, 0x83, 0, 0], &[0xfe]),
        object_graph_record(&[0x12, 0x82, 0x80, 0xe8, 0x16, 0, 0], &[0xfe]),
    ]);
    let graph = parse(&bytes).expect("extended compact heads");

    for record in &graph.records {
        assert_eq!(owner_ref(record), Some(2));
        assert_eq!(record.roles().class_ref, None);
        assert_eq!(record.roles().storage_ref, None);
    }
}

#[test]
fn outer_object_graph_rejects_incomplete_extended_compact_owner_framing() {
    for head in [
        &[0x12, 0x82, 0x80, 0x83, 0][..],
        &[0x12, 0x82, 0x80, 0x83, 0, 1][..],
        &[0x12, 0x80, 0x80, 0x83, 0, 0][..],
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("retained compact head");

        assert_eq!(owner_ref(&graph.records[0]), None);
        assert_eq!(graph.records[0].roles().class_ref, None);
        assert_eq!(graph.records[0].roles().storage_ref, None);
    }
}

#[test]
fn outer_object_graph_reads_extended_class_storage_owner_roles() {
    let bytes = object_graph_from_records(&[
        object_graph_record(
            &[0x16, 0x94, 0x80, 0x95, 22, 0, 0, 0x80, 0x96, 0, 0],
            &[0xfe],
        ),
        object_graph_record(&[0x16, 0x94, 0x80, 0x95, 0, 0, 0x80, 17, 28, 0, 0], &[0xfe]),
    ]);
    let graph = parse(&bytes).expect("extended compact heads");

    for record in &graph.records {
        assert_eq!(record.roles().class_ref, Some(20));
        assert_eq!(record.roles().storage_ref, Some(0));
        assert_eq!(owner_ref(record), Some(21));
    }
}

#[test]
fn outer_object_graph_reads_short_extended_class_storage_owner_roles() {
    let bytes = object_graph_from_records(&[
        object_graph_record(&[0x16, 0x94, 0x95, 0x80, 0x96, 20, 0, 0], &[0xfe]),
        object_graph_record(&[0x16, 0x94, 0x95, 0x80, 17, 21, 0, 0], &[0xfe]),
    ]);
    let graph = parse(&bytes).expect("short extended compact heads");

    for record in &graph.records {
        assert_eq!(record.roles().class_ref, Some(20));
        assert_eq!(record.roles().storage_ref, Some(21));
        assert_eq!(owner_ref(record), Some(0));
    }
}

#[test]
fn outer_object_graph_reads_reference_terminated_class_storage_owner_roles() {
    let bytes = object_graph_from_records(&[
        object_graph_record(&[0x16, 0x94, 0x96, 0x80, 0x97, 0, 0], &[0xfe]),
        object_graph_record(&[0x16, 0x94, 0x80, 0x96, 23, 0, 0, 0xd2, 0x2b], &[0xfe]),
        object_graph_record(&[0x16, 0x94, 0x80, 123, 21, 0, 0, 0xd2, 0x2b], &[0xfe]),
    ]);
    let graph = parse(&bytes).expect("reference-terminated compact heads");

    for record in &graph.records {
        assert_eq!(record.roles().class_ref, Some(20));
    }
    assert_eq!(graph.records[0].roles().storage_ref, Some(22));
    assert_eq!(owner_ref(&graph.records[0]), Some(0));
    for record in &graph.records[1..] {
        assert_eq!(record.roles().storage_ref, Some(0));
    }
    assert_eq!(owner_ref(&graph.records[1]), Some(22));
    assert_eq!(owner_ref(&graph.records[2]), None);
    for record in &graph.records[1..] {
        assert!(matches!(
            record.head().last(),
            Some(crate::object_graph::HeadToken::Reference(300))
        ));
    }
}

#[test]
fn outer_object_graph_rejects_partial_reference_terminated_roles() {
    for head in [
        &[0x16, 0x94, 0x80, 0x96, 23, 0, 0][..],
        &[0x16, 0x94, 0x80, 0x96, 22, 0, 0, 0x97][..],
        &[0x16, 0x94, 0x80, 0x96, 23, 0, 0, 97][..],
        &[0x16, 0x94, 0x80, 0x80, 0x97, 0, 0][..],
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("retained compact head");

        assert_eq!(graph.records[0].roles().class_ref, None);
        assert_eq!(graph.records[0].roles().storage_ref, None);
        assert_eq!(owner_ref(&graph.records[0]), None);
    }
}

#[test]
fn outer_object_graph_rejects_partial_short_extended_class_storage_owner_roles() {
    for head in [
        &[0x16, 0x94, 0x95, 0x80, 0x96, 20, 0][..],
        &[0x16, 0x94, 0x95, 0x80, 0x96, 20, 0, 1][..],
        &[0x16, 0x94, 0x80, 0x80, 0x96, 20, 0, 0][..],
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("retained compact head");

        assert_eq!(graph.records[0].roles().class_ref, None);
        assert_eq!(graph.records[0].roles().storage_ref, None);
        assert_eq!(owner_ref(&graph.records[0]), None);
    }
}

#[test]
fn outer_object_graph_reads_two_block_extended_class_storage_owner_roles() {
    let bytes = object_graph_from_records(&[
        object_graph_record(
            &[0x16, 0x94, 0x80, 0x95, 23, 0, 0, 0x80, 0x96, 25, 0, 0],
            &[0xfe],
        ),
        object_graph_record(
            &[0x16, 0x94, 0x80, 95, 23, 0, 0, 0x80, 0x96, 25, 0, 0],
            &[0xfe],
        ),
        object_graph_record(
            &[0x16, 0x94, 0x80, 1, 23, 0, 0, 0x80, 0x96, 25, 0, 0],
            &[0xfe],
        ),
    ]);
    let graph = parse(&bytes).expect("two-block extended compact heads");

    assert_eq!(owner_ref(&graph.records[0]), Some(21));
    for record in &graph.records {
        assert_eq!(record.roles().class_ref, Some(20));
        assert_eq!(record.roles().storage_ref, Some(0));
    }
    assert_eq!(owner_ref(&graph.records[1]), None);
    assert_eq!(owner_ref(&graph.records[2]), None);
}

#[test]
fn outer_object_graph_retains_roles_before_a_literal_short_extended_owner() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x16, 0x94, 0x80, 66, 23, 0, 0, 0x80, 0x97, 0, 0],
        &[0xfe],
    )]);
    let graph = parse(&bytes).expect("literal-owner extended head");
    let record = &graph.records[0];

    assert_eq!(record.roles().class_ref, Some(20));
    assert_eq!(record.roles().storage_ref, Some(0));
    assert_eq!(owner_ref(record), None);
    assert_eq!(
        record.roles().owner.and_then(|owner| match owner {
            HeadOwner::UnassignedLiteral(value) => Some(value),
            HeadOwner::Entity(_) => None,
        }),
        Some(66)
    );
}

#[test]
fn outer_object_graph_rejects_partial_two_block_extended_roles() {
    for head in [
        &[0x16, 0x94, 0x80, 0x95, 23, 0, 0, 0x80, 0x96, 25, 0][..],
        &[0x16, 0x94, 0x80, 0x95, 24, 0, 0, 0x80, 0x96, 25, 0, 0][..],
        &[0x16, 0x94, 0x80, 0x95, 23, 0, 0, 0x80, 0x96, 26, 0, 0][..],
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("retained compact head");

        assert_eq!(graph.records[0].roles().class_ref, None);
        assert_eq!(graph.records[0].roles().storage_ref, None);
        assert_eq!(owner_ref(&graph.records[0]), None);
    }
}

#[test]
fn outer_object_graph_rejects_partial_extended_class_storage_owner_roles() {
    for head in [
        &[0x16, 0x94, 0x80, 0x95, 22, 0, 1, 0x80, 0x96, 0, 0][..],
        &[0x16, 0x94, 0x80, 0x95, 0, 0, 0x80, 17, 29, 0, 0][..],
        &[0x16, 0x94, 0x80, 0x80, 22, 0, 0, 0x80, 0x96, 0, 0][..],
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("retained compact head");

        assert_eq!(graph.records[0].roles().class_ref, None);
        assert_eq!(graph.records[0].roles().storage_ref, None);
        assert_eq!(owner_ref(&graph.records[0]), None);
    }
}

#[test]
fn outer_object_graph_reads_class_storage_owner_compact_roles() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x16, 0x92, 0xd2, 0x2b, 0xd2, 0x39],
        &[0xfe],
    )]);
    let graph = parse(&bytes).expect("class-storage-owner compact head");
    let record = &graph.records[0];

    assert_eq!(record.roles().class_ref, Some(18));
    assert_eq!(record.roles().storage_ref, Some(300));
    assert_eq!(owner_ref(record), Some(314));
}

#[test]
fn outer_object_graph_retains_class_first_roles_before_an_unassigned_slot() {
    let bytes = object_graph_from_records(&[
        object_graph_record(&[0x16, 0x94, 0x95, 95], &[0xfe]),
        object_graph_record(&[0x16, 0x94, 95, 0x96], &[0xfe]),
    ]);
    let graph = parse(&bytes).expect("class-first compact heads");

    assert_eq!(graph.records[0].roles().class_ref, Some(20));
    assert_eq!(graph.records[0].roles().storage_ref, Some(21));
    assert_eq!(owner_ref(&graph.records[0]), None);
    assert_eq!(graph.records[1].roles().class_ref, Some(20));
    assert_eq!(graph.records[1].roles().storage_ref, None);
    assert_eq!(owner_ref(&graph.records[1]), None);
}

#[test]
fn outer_object_graph_reads_null_lane_class_storage_owner_roles() {
    let bytes = object_graph_from_records(&[
        object_graph_record(
            &[0x1a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0xd2, 0x2b],
            &[0xfe],
        ),
        object_graph_record(
            &[0x1a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0x80, 0x95, 0, 0],
            &[0xfe],
        ),
        object_graph_record(
            &[
                0x1a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0x80, 0x95, 23, 0, 0,
            ],
            &[0xfe],
        ),
        object_graph_record(
            &[0x1a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0x80, 95, 23, 0, 0],
            &[0xfe],
        ),
    ]);
    let graph = parse(&bytes).expect("null-lane compact head");

    for record in &graph.records {
        assert_eq!(record.roles().class_ref, Some(20));
        assert_eq!(record.roles().storage_ref, Some(0));
    }
    assert_eq!(owner_ref(&graph.records[0]), Some(300));
    for record in &graph.records[1..] {
        assert_eq!(owner_ref(record), Some(0));
    }
}

#[test]
fn outer_object_graph_reads_terminal_null_lane_roles() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x5a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0xd2, 0x2b, 0x83],
        &[0xfe],
    )]);
    let graph = parse(&bytes).expect("terminal null-lane head");
    let record = &graph.records[0];

    assert_eq!(record.roles().class_ref, Some(20));
    assert_eq!(record.roles().storage_ref, Some(0));
    assert_eq!(owner_ref(record), Some(300));
    assert!(matches!(
        record.head().last(),
        Some(crate::object_graph::HeadToken::Reference(3))
    ));
}

#[test]
fn outer_object_graph_rejects_incomplete_terminal_null_lane_roles() {
    for head in [
        &[0x5a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0xd2, 0x2b][..],
        &[0x5a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0xd2, 0x2b, 0x84][..],
        &[0x5a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0x80, 0x83][..],
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("retained terminal null-lane head");

        assert_eq!(graph.records[0].roles().class_ref, None);
        assert_eq!(graph.records[0].roles().storage_ref, None);
        assert_eq!(owner_ref(&graph.records[0]), None);
    }
}

#[test]
fn outer_object_graph_reads_terminal_lane_class_storage_owner_roles() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &[0x56, 0x94, 0x95, 0x96, 0x83],
        &[0xfe],
    )]);
    let graph = parse(&bytes).expect("terminal-lane compact head");
    let record = &graph.records[0];

    assert_eq!(record.roles().class_ref, Some(20));
    assert_eq!(record.roles().storage_ref, Some(21));
    assert_eq!(owner_ref(record), Some(22));
    assert!(matches!(
        record.head().last(),
        Some(crate::object_graph::HeadToken::Reference(3))
    ));
}

#[test]
fn outer_object_graph_reads_extended_terminal_lane_roles() {
    let bytes = object_graph_from_records(&[
        object_graph_record(
            &[0x56, 0x94, 0x80, 0x96, 22, 0, 0, 0x80, 0x97, 0, 0, 0x83],
            &[0xfe],
        ),
        object_graph_record(
            &[0x56, 0x94, 0x80, 96, 23, 0, 0, 0x80, 97, 25, 0, 0, 0x83],
            &[0xfe],
        ),
    ]);
    let graph = parse(&bytes).expect("extended terminal-lane heads");

    for record in &graph.records {
        assert_eq!(record.roles().class_ref, Some(20));
        assert_eq!(record.roles().storage_ref, Some(0));
    }
    assert_eq!(owner_ref(&graph.records[0]), Some(22));
    assert_eq!(owner_ref(&graph.records[1]), None);
}

#[test]
fn outer_object_graph_rejects_incomplete_terminal_lane_roles() {
    for head in [
        &[0x56, 0x94, 0x95, 0x96][..],
        &[0x56, 0x94, 0x95, 0x96, 0x84][..],
        &[0x56, 0x94, 0x95, 0x80, 0x83][..],
        &[0x56, 0x94, 0x80, 0x96, 22, 0, 0, 0x80, 0x97, 0, 0, 0x84][..],
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("retained compact head");

        assert_eq!(graph.records[0].roles().class_ref, None);
        assert_eq!(graph.records[0].roles().storage_ref, None);
        assert_eq!(owner_ref(&graph.records[0]), None);
    }
}

#[test]
fn outer_object_graph_rejects_incomplete_null_lane_roles() {
    for head in [
        &[0x1a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff][..],
        &[0x1a, 0x94, 0x80, 0, 0, 0, 0, 0xd2, 0x2b][..],
        &[0x1a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0x80][..],
        &[
            0x1a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0x80, 0x95, 24, 0, 0,
        ][..],
        &[
            0x1a, 0x94, 0x80, 0xff, 0xff, 0xff, 0xff, 0x80, 0x95, 23, 0, 1,
        ][..],
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("retained compact head");

        assert_eq!(owner_ref(&graph.records[0]), None);
        assert_eq!(graph.records[0].roles().class_ref, None);
        assert_eq!(graph.records[0].roles().storage_ref, None);
    }
}

#[test]
fn outer_object_graph_reads_extended_owner_class_storage_roles() {
    let bytes = object_graph_from_records(&[
        object_graph_record(&[0x52, 0x92, 0x80, 0x95, 22, 0, 0, 0x83], &[0xfe]),
        object_graph_record(&[0x52, 0x92, 0x80, 95, 22, 0, 0, 0x83], &[0xfe]),
        object_graph_record(&[0x52, 0x92, 0x80, 0x95, 0, 0, 0x83], &[0xfe]),
        object_graph_record(&[0x52, 0x92, 0x80, 0x95, 0, 0, 0x80, 0x95, 0, 0], &[0xfe]),
        object_graph_record(
            &[0x52, 0x92, 0x80, 95, 22, 0, 0, 0x80, 95, 22, 0, 0],
            &[0xfe],
        ),
    ]);
    let graph = parse(&bytes).expect("extended compact heads");

    for record in &graph.records {
        assert_eq!(owner_ref(record), Some(18));
        assert_eq!(record.roles().class_ref, Some(0));
    }
    assert_eq!(graph.records[0].roles().storage_ref, Some(21));
    assert_eq!(graph.records[1].roles().storage_ref, None);
    assert_eq!(graph.records[2].roles().storage_ref, Some(21));
    assert_eq!(graph.records[3].roles().storage_ref, Some(21));
    assert_eq!(graph.records[4].roles().storage_ref, None);
}

#[test]
fn outer_object_graph_rejects_incomplete_extended_owner_class_storage_roles() {
    for head in [
        &[0x52, 0x92, 0x80, 0x95, 22, 0, 0, 0x84][..],
        &[0x52, 0x92, 0x80, 0x95, 0, 0, 0x80, 0x96, 0, 0][..],
        &[0x52, 0x92, 0x80, 95, 22, 0, 0, 0x80, 95, 23, 0, 0][..],
        &[0x52, 0x80, 0x80, 0x95, 22, 0, 0, 0x83][..],
    ] {
        let bytes = object_graph_from_records(&[object_graph_record(head, &[0xfe])]);
        let graph = parse(&bytes).expect("retained compact head");

        assert_eq!(owner_ref(&graph.records[0]), None);
        assert_eq!(graph.records[0].roles().class_ref, None);
        assert_eq!(graph.records[0].roles().storage_ref, None);
    }
}

#[test]
fn object_graph_payload_reads_fixed_width_escaped_values() {
    use crate::object_graph::PayloadField;

    let records = [
        object_graph_record(
            &separator_head(0x04, 0xa3, 1, None),
            &[
                0x80, 0x78, 0x56, 0x34, 0x12, 0x32, 2, 0, 0, 0, 0x32, 0xef, 0xcd, 0xab, 0x89, 0xfe,
            ],
        ),
        object_graph_record(&separator_head(0x04, 0xa4, 1, None), &[0xfe]),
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
                offset: 10,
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
                10,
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
            &separator_head(0x04, 0xa1, 1, None),
            &[tag, 0xfe],
        )]);
        let graph = parse(&bytes).expect("terminated tagged payload");
        let record = &graph.records[0];

        assert_eq!(
            record.payload().fields,
            [
                crate::object_graph::PayloadField::Atom {
                    value: u32::from(tag),
                    offset: 0,
                },
                crate::object_graph::PayloadField::Terminator,
            ]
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
            &separator_head(0x04, 0xa1, 1, None),
            &[0x3b, 0x83, 0x81, 0x83, 0xfe],
        ),
        object_graph_record(&separator_head(0x04, 0xa1, 2, None), &[0xfe]),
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
fn incomplete_object_list_tags_do_not_consume_the_payload_terminator() {
    let bytes = object_graph_from_records(&[
        object_graph_record(
            &separator_head(0x04, 0xa1, 1, None),
            &[0x3b, 0x83, 0x81, 0x83, 0x81, 0xfe],
        ),
        object_graph_record(&separator_head(0x04, 0xa1, 2, None), &[0xfe]),
    ]);
    let native = crate::native::CatiaNative::decode(&bytes);
    let record = &native.object_graphs[0].records[0];

    assert!(record.references.is_empty());
    assert!(native.design_objects[0].relations.is_empty());
    assert!(matches!(
        record.payload.fields.as_slice(),
        [
            crate::object_graph::PayloadField::List {
                declared_count: 3,
                items,
                ..
            },
            crate::object_graph::PayloadField::Terminator,
        ] if items == &[crate::object_graph::ListItem::Reference {
            value: 2,
            offset: 2,
        }]
    ));
}

#[test]
fn closed_object_list_leaves_the_next_field_key_to_the_payload() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &separator_head(0x14, 0xa1, 1, None),
        &[
            0x3b, 0x83, 0x81, 0x83, 0x81, 0x84, 0x81, 0x32, 0x01, 0x02, 0x00, 0x00, 0xd7, 0xc3,
            0xfe,
        ],
    )]);
    let native = crate::native::CatiaNative::decode(&bytes);
    let record = &native.object_graphs[0].records[0];

    assert!(matches!(
        record.payload.fields.as_slice(),
        [
            crate::object_graph::PayloadField::List {
                declared_count: 3,
                unclosed: false,
                ..
            },
            crate::object_graph::PayloadField::Scalar {
                tag: 0x32,
                value: 513,
                offset: 7,
            },
            crate::object_graph::PayloadField::Reference {
                value: 1731,
                offset: 12,
            },
            crate::object_graph::PayloadField::Terminator,
        ]
    ));
    assert_eq!(
        record
            .references
            .iter()
            .map(crate::native::CatiaObjectRecordReference::entity_id)
            .collect::<Vec<_>>(),
        [2, 3, 1731]
    );
}

#[test]
fn object_list_without_its_closing_token_keeps_the_final_member() {
    for (payload, unclosed) in [
        (&[0x3b, 0x82, 0x81, 0x83, 0x81, 0xfe][..], false),
        (&[0x3b, 0x82, 0x81, 0x83, 0xfe], true),
    ] {
        let stream = object_graph_from_records(&[object_graph_record(
            &separator_head(0x04, 0xa1, 1, None),
            payload,
        )]);
        let native = crate::native::CatiaNative::decode(&stream);
        let record = &native.object_graphs[0].records[0];
        assert_eq!(record.references.len(), 1, "{payload:x?}");
        assert_eq!(record.references[0].entity_id(), 2);

        let (part, _) = crate::test_support::test_container::outer_container_catpart(&stream);
        let decoded = cadmpeg_ir::codec::Codec::decode(
            &crate::CatiaCodec,
            &mut std::io::Cursor::new(part),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode the part");
        assert_eq!(
            decoded.report().losses.iter().any(|loss| {
                loss.code == crate::loss::CatiaLossCode::HistoryObjectListEndAssumed.kind()
            }),
            unclosed,
            "{payload:x?}"
        );
    }
}

#[test]
fn incomplete_object_list_headers_do_not_consume_the_payload_terminator() {
    let bytes = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa1, 1, None),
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
    assert_eq!(graph.records[0].roles().class_ref, None);
    assert_eq!(graph.records[1].roles().class_ref, None);
    let mut native_bytes = entity_backed_object_graph(&owned_separator_fields(), &[1, 2]);
    native_bytes.extend_from_slice(&bytes[graph_len..]);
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
    let nested = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa1, 1, None),
        &[0xfe],
    )]);
    let mut payload = vec![0xe5];
    payload.extend_from_slice(
        &u32::try_from(nested.len())
            .expect("fixture nested graph length")
            .to_le_bytes(),
    );
    payload.extend_from_slice(&nested);
    payload.push(0xfe);
    let outer = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa1, 1, None),
        &payload,
    )]);

    let graphs = parse_all(&outer);
    assert_eq!(graphs.len(), 1);
    assert_eq!(graphs[0].pos, 0);
}

#[test]
fn outer_object_graph_resolves_paged_class_ordinals() {
    let records = [
        object_graph_record(&[0x12, 0x82, 0xd1, 0x88], &[0xfe]),
        object_graph_record(&separator_head(0x04, 0xa3, 2, None), &[0xfe]),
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
        &separator_head(0x04, 0xa3, 1, None),
        &[0x8d, 0x80, 0x8f, 0x81, 0x8c, 0xfe],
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
                value: 11,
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
        &separator_head(0x04, 0xa3, 1, None),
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
fn separator_head_with_a_null_owner_handle_has_no_owner() {
    use crate::object_graph::{head_roles, HeadToken};

    let bytes = object_graph_record(
        &[0x14, 0x01, 0xa3, 0x80, 0xff, 0xff, 0xff, 0xff, 0x83],
        &[0xfe],
    );
    let graph = parse(&object_graph_from_records(&[bytes])).expect("null owner record");
    let head = graph.records[0].head();
    assert_eq!(head.get(3), Some(&HeadToken::NullHandle));
    let roles = head_roles(0x14, head);
    assert_eq!((roles.owner, roles.storage_ref), (None, None));
}

#[test]
fn outer_object_graph_vm_reads_lists_paged_atoms_and_null_handles() {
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
                ListItem::Atom {
                    value: 0x1234_5678,
                    offset: 4,
                },
                ListItem::Reference {
                    value: 9,
                    offset: 9,
                },
                ListItem::Reference {
                    value: 6,
                    offset: 11,
                },
            ]
    ));
}

#[test]
fn outer_object_graph_rejects_an_ambiguous_3c_bulk_row_id() {
    assert!(parse(&object_graph_ambiguous_3c_stream()).is_none());
}

#[test]
fn object_graph_payload_decodes_3c_bulk_table_rows() {
    use crate::object_graph::{BulkTableRow, PayloadField};

    let graph = parse(&object_graph_bulk_table_stream()).expect("bulk table");
    assert_eq!(
        graph.records[0].payload().fields,
        [
            PayloadField::BulkTable {
                count: 0,
                rows: vec![
                    BulkTableRow {
                        row_id: 17,
                        handle: 0x692f,
                        offset: 6,
                    },
                    BulkTableRow {
                        row_id: 257,
                        handle: 0x6931,
                        offset: 13,
                    },
                    BulkTableRow {
                        row_id: 5121,
                        handle: 0x6933,
                        offset: 21,
                    },
                ],
                offset: 0,
            },
            PayloadField::Scalar {
                tag: 0x3a,
                value: 5,
                offset: 32,
            },
            PayloadField::Terminator,
        ]
    );
}

#[test]
fn object_graph_payload_keeps_3c_as_literal_when_no_bulk_extent_is_possible() {
    use crate::object_graph::PayloadField;

    let bytes = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa3, 1, None),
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

fn suffix_bearing_record() -> ObjectRecord {
    use crate::object_graph::{ObjectPayload, ObjectRecordBody, PayloadField};

    let atom = |value, offset| PayloadField::Atom { value, offset };
    let reference = |value, offset| PayloadField::Reference { value, offset };
    ObjectRecord {
        pos: 0,
        total_len: 89,
        lead: 0,
        body: ObjectRecordBody::Nested {
            head: Vec::new(),
            payload: ObjectPayload {
                size: 83,
                fields: vec![
                    atom(44, 0),
                    PayloadField::Blob {
                        bytes: vec![0; 59].into(),
                        offset: 1,
                    },
                    atom(5, 65),
                    atom(46, 66),
                    atom(19, 67),
                    atom(48, 68),
                    atom(3, 69),
                    reference(60, 70),
                    reference(62, 72),
                    reference(49, 74),
                    atom(3, 76),
                    reference(60, 77),
                    reference(62, 79),
                    atom(129, 81),
                    PayloadField::Terminator,
                ],
            },
        },
    }
}

#[test]
fn object_record_body_wire_rejects_a_subtype_disagreeing_with_the_payload() {
    let record = suffix_bearing_record();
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
fn object_record_body_wire_rejects_a_repeated_suffix_disagreeing_with_the_payload() {
    let record = suffix_bearing_record();
    let mut wire = json::to_value(&record).unwrap();
    assert_eq!(
        wire["body"]["Nested"]["repeated_reference_suffix"]["terminal_reference"],
        cadmpeg_core::json!(49)
    );
    assert_eq!(
        json::from_value::<ObjectRecord>(wire.clone()).unwrap(),
        record
    );

    wire["body"]["Nested"]["repeated_reference_suffix"]["terminal_reference"] =
        cadmpeg_core::json!(50);
    let error = json::from_value::<ObjectRecord>(wire)
        .unwrap_err()
        .to_string();
    assert!(error.contains("repeated_reference_suffix"), "{error}");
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
fn payload_field_wire_rejects_a_table_count_disagreeing_with_the_rows() {
    use crate::object_graph::{BulkTableRow, PayloadField};

    let field = PayloadField::BulkTable {
        count: 1,
        rows: vec![BulkTableRow {
            row_id: 7,
            handle: 9,
            offset: 11,
        }],
        offset: 4,
    };
    let mut wire = json::to_value(&field).unwrap();
    assert_eq!(wire["BulkTable"]["table_count"], cadmpeg_core::json!(1));
    assert_eq!(
        json::from_value::<PayloadField>(wire.clone()).unwrap(),
        field
    );

    wire["BulkTable"]["table_count"] = cadmpeg_core::json!(2);
    let error = json::from_value::<PayloadField>(wire)
        .unwrap_err()
        .to_string();
    assert!(error.contains("table_count"), "{error}");
}

#[test]
fn object_payload_decodes_a_field_and_a_list_item() {
    for payload in [&[0x83, 0xfe][..], &[0x3b, 0x81, 0x82, 0xfe][..]] {
        assert!(decode_payload(payload).is_some());
    }
}

#[test]
fn bulk_table_rows_parse_one_row() {
    let bytes = [0x81, 0x82, 0x80, 0, 0, 0, 0];

    let parsed = super::parse_bulk_table_rows(&bytes, 0, 1).expect("one row");
    assert_eq!(parsed.0.len(), 1);
}

#[test]
fn separator_owner_uses_entity_identity_and_keeps_kind_code() {
    use super::{decode_head, head_roles, HeadToken};
    let definition_suffix = [0x03_u8, 0xa1];
    let head = decode_head(&[0x14, 0x01, 0xa1, 0xd7, 0xc2]);
    assert_eq!(
        head[2],
        HeadToken::Reference(u32::from(definition_suffix[1] - 0x80))
    );
    assert_eq!(head_roles(0x14, &head).owner, Some(HeadOwner::Entity(1730)));
    assert_eq!(head_roles(0x14, &head).class_ref, None);
    let other = decode_head(&[0x14, 0x01, 0xa1, 0xd9, 0x3e]);
    assert_eq!(
        head_roles(0x14, &other).owner,
        Some(HeadOwner::Entity(2110))
    );
    let escaped = decode_head(&[0x14, 0x01, 0xa1, 0x80, 0x3e, 0x08, 0, 0]);
    assert_eq!(
        head_roles(0x14, &escaped).owner,
        Some(HeadOwner::Entity(2110))
    );
}

#[test]
fn separator_storage_uses_the_entity_identity_encoding_of_the_owner() {
    use super::{decode_head, head_roles};
    for (head, owner, storage) in [
        (&[0x54, 0x01, 0xab, 0xd9, 0x3e, 0xd9, 0x3e][..], 2110, 2110),
        (&[0x54, 0x01, 0xa0, 0xd7, 0x90, 0x83], 1680, 2),
        (
            &[0x54, 0x01, 0xa0, 0xd7, 0x90, 0x80, 0x3e, 0x08, 0, 0],
            1680,
            2110,
        ),
    ] {
        let roles = head_roles(0x54, &decode_head(head));
        assert_eq!(roles.owner, Some(HeadOwner::Entity(owner)), "{head:x?}");
        assert_eq!(roles.storage_ref, Some(storage), "{head:x?}");
    }
}

#[test]
fn atom_width_boundary_is_distinct_from_reference_identity() {
    use super::{atom, reference_value};
    assert_eq!(atom(&[0xd0, 0xfe], 0), Some((80, 1)));
    assert_eq!(atom(&[0xd1, 0, 0xfe], 0), Some((1, 2)));
    assert_eq!(atom(&[0xd9, 0x3e, 0xfe], 0), Some((2111, 2)));
    assert_eq!(reference_value(&[0xd9, 0x3e, 0xfe], 0), Some((2110, 2)));
    assert_eq!(reference_value(&[0xd7, 0xc2, 0xfe], 0), Some((1730, 2)));
    assert_eq!(
        reference_value(&[0x80, 0x3e, 8, 0, 0, 0xfe], 0),
        Some((2110, 5))
    );
}

#[test]
fn keyed_payload_separates_catalog_selector_from_entity() {
    use super::PayloadField;
    let payload = decode_payload(&[0x32, 0x11, 1, 0, 0, 0xd9, 0x50, 0xfe]).unwrap();
    assert!(matches!(
        payload.fields.as_slice(),
        [
            PayloadField::Scalar {
                tag: 0x32,
                value: 273,
                offset: 0
            },
            PayloadField::Reference {
                value: 2128,
                offset: 5
            },
            PayloadField::Terminator,
        ]
    ));
    let payload = decode_payload(&[
        0x32, 0x62, 2, 0, 0, 0x82, 0x81, 0xd9, 0x3e, 0x80, 0x97, 0x98, 5, 0x82, 0xfe,
    ])
    .unwrap();
    assert!(matches!(
        payload.fields[0],
        PayloadField::Scalar {
            tag: 0x32,
            value: 610,
            ..
        }
    ));
    assert!(matches!(
        payload.fields[2],
        PayloadField::Reference { value: 2110, .. }
    ));
    assert!(matches!(
        payload.fields[3],
        PayloadField::Atom {
            value: 0x8205_9897,
            ..
        }
    ));
}

#[test]
fn incomplete_reference_after_a_fixed_width_field_keeps_the_payload() {
    use super::PayloadField;
    // The paged prefix has no low byte before the terminator.
    assert_eq!(
        decode_payload(&[0x32, 4, 0, 0, 0, 0xd1, 0xfe])
            .unwrap()
            .fields,
        [
            PayloadField::Reference {
                value: 4,
                offset: 0
            },
            PayloadField::Atom {
                value: 0xd1,
                offset: 5
            },
            PayloadField::Terminator,
        ]
    );
    // The tag has no reference before the terminator.
    assert_eq!(
        decode_payload(&[0x32, 4, 0, 0, 0, 0x81, 0xfe])
            .unwrap()
            .fields,
        [
            PayloadField::Reference {
                value: 4,
                offset: 0
            },
            PayloadField::Atom {
                value: 0x81,
                offset: 5
            },
            PayloadField::Terminator,
        ]
    );
}

#[test]
fn every_complete_reference_form_follows_a_field_key() {
    use super::PayloadField;
    let cases: [(&[u8], u32); 6] = [
        (&[0x86], 5),
        (&[0x80, 5, 0, 0, 0], 5),
        (&[0xd9, 0x3e], 2110),
        (&[0x81, 0xd9, 0x3e], 2110),
        (&[0x81, 0x80, 5, 0, 0, 0], 5),
        (&[0x81, 0x32, 5, 0, 0, 0], 5),
    ];
    for (reference, value) in cases {
        let mut bytes = vec![0x32, 6, 0, 0, 0];
        bytes.extend_from_slice(reference);
        bytes.push(0xfe);
        assert_eq!(
            decode_payload(&bytes).unwrap().fields,
            [
                PayloadField::Scalar {
                    tag: 0x32,
                    value: 6,
                    offset: 0
                },
                PayloadField::Reference { value, offset: 5 },
                PayloadField::Terminator,
            ],
            "{reference:02x?}"
        );
    }
    // A fixed-width token that leaves no terminator does not follow a key.
    let truncated = decode_payload(&[0x32, 6, 0, 0, 0, 0x81, 0x32, 5, 0, 0, 0xfe]).unwrap();
    let is_key = |field: &PayloadField| matches!(field, PayloadField::Scalar { .. });
    assert!(!truncated.fields.iter().any(is_key));
}

#[test]
fn reference_list_count_after_a_field_key_is_not_an_entity() {
    use super::PayloadField;
    let key = PayloadField::Scalar {
        tag: 0x32,
        value: 284,
        offset: 0,
    };
    // Two members with the persistent identity zero.
    let fields = decode_payload(&[
        0x32, 0x1c, 1, 0, 0, 0x83, 0x81, 0xd2, 0x0f, 0x81, 0xd2, 0x11, 0x81, 0xfe,
    ])
    .unwrap()
    .fields;
    assert_eq!(
        fields[..4],
        [
            key.clone(),
            PayloadField::Atom {
                value: 3,
                offset: 5
            },
            PayloadField::Reference {
                value: 271,
                offset: 6
            },
            PayloadField::Reference {
                value: 273,
                offset: 9
            },
        ]
    );
    // Two members with stored persistent identities.
    let fields = decode_payload(&[
        0x32, 0x1c, 1, 0, 0, 0x83, 0x81, 0xd2, 0x0f, 0x80, 1, 0, 0, 0, 0xd2, 0x11, 0x80, 2, 0, 0,
        0, 0xfe,
    ])
    .unwrap()
    .fields;
    assert_eq!(
        fields[..3],
        [
            key.clone(),
            PayloadField::Atom {
                value: 3,
                offset: 5
            },
            PayloadField::Reference {
                value: 271,
                offset: 6
            },
        ]
    );
    // One member of two: not a list, so the compact token is the reference.
    let fields = decode_payload(&[0x32, 0x1c, 1, 0, 0, 0x83, 0x81, 0xd2, 0x0f, 0xfe])
        .unwrap()
        .fields;
    assert_eq!(
        fields[..2],
        [
            key,
            PayloadField::Reference {
                value: 2,
                offset: 5
            }
        ]
    );
}

#[test]
fn positional_tokens_restore_the_atom_after_a_field_key() {
    use super::PayloadField;
    let atom = |value| PayloadField::Atom { value, offset: 5 };
    let reference = |value| PayloadField::Reference { value, offset: 5 };
    let cases: [(&[u8], PayloadField); 6] = [
        (&[0x86], atom(6)),
        (&[0xd9, 0x3e], atom(2111)),
        (&[0x80, 6, 0, 0, 0], atom(6)),
        (&[0x81, 0x86], reference(5)),
        (&[0x81, 0xd9, 0x3e], reference(2110)),
        (&[0x81, 0x32, 5, 0, 0, 0], reference(5)),
    ];
    for (token, expected) in cases {
        let mut bytes = vec![0x32, 7, 0, 0, 0];
        bytes.extend_from_slice(token);
        // The token ends the payload, or another field follows it.
        for tail in [&[0xfe][..], &[0x32, 9, 0, 0, 0, 0xfe]] {
            let mut bytes = bytes.clone();
            bytes.extend_from_slice(tail);
            let payload = decode_payload(&bytes).unwrap();
            assert_eq!(
                payload.tokens()[..2],
                [
                    PayloadField::Reference {
                        value: 7,
                        offset: 0
                    },
                    expected.clone()
                ],
                "{token:02x?}"
            );
        }
    }
    let plain = decode_payload(&[0x86, 0x81, 0xd9, 0x3e, 0xfe]).unwrap();
    assert_eq!(plain.tokens(), plain.fields.as_slice());
}
