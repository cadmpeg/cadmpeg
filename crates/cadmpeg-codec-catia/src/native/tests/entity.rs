// SPDX-License-Identifier: Apache-2.0
//! Native-namespace tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

use cadmpeg_test_support::wire;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::test_bytes::be32;
use crate::test_support::test_container::standard_catpart;
use crate::test_support::test_object_graph::{
    catalog_stream, entity_backed_object_graph, entity_table_record_with_definition_and_value,
    entity_table_record_with_value, inline_object_graph_record, object_graph_from_records,
    object_graph_record, standard_catpart_with_crossing_entity_value_packet,
    standard_catpart_with_entity_value_schema_selection,
    standard_catpart_with_numeric_entity_value_pair,
};
use crate::CatiaCodec;

#[test]
fn inline_entity_and_object_records_pair_by_extent_and_cardinality() {
    let mut entity = vec![0x7c, 0x05, 12, 0, 0, 0, 0x03, 0xea];
    entity.extend_from_slice(&1_u32.to_le_bytes());
    let graph_offset = entity.len() + 1;
    entity.push(0xde);
    entity.extend(object_graph_from_records(&[inline_object_graph_record(&[
        0x00, 0x90, 0x81, 0x81, 0x00,
    ])]));

    let native = crate::native::CatiaNative::decode(&entity);
    let graph = native
        .object_graphs
        .iter()
        .find(|graph| graph.byte_offset == u64_from_index(graph_offset))
        .expect("entity-paired graph");
    assert_eq!(graph.records.len(), 1);
    assert_eq!(graph.records[0].entity_id(), Some(1));
    let record = native
        .entity_records
        .iter()
        .find(|record| record.object_graph == graph.id)
        .expect("paired inline entity");
    assert_eq!(record.inline_body(), Some(&[0x03, 0xea, 1, 0, 0, 0][..]));
    assert_eq!(record.object_record, graph.records[0].id);
}

#[test]
fn native_namespace_retains_and_validates_definition_schema_selections() {
    let records = [object_graph_record(&[0x14, 0x01, 0x82, 0x82], &[0xfe])];
    let mut bytes =
        entity_table_record_with_definition_and_value(1, &[0, 0, 0x32, 5, 0, 0, 0], &[]);
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(&records));
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Sketch",
    ]));

    let native = crate::native::CatiaNative::decode(&bytes);
    assert_eq!(
        native.entity_records[0].definition_schema_selections,
        [crate::native::CatiaDefinitionSchemaSelection {
            offset: 2,
            ordinal: 5,
            entry: Some(native.catalogs[0].entries[4].id.clone()),
            name: Some("Sketch".to_string()),
        }]
    );

    let mut malformed = native;
    malformed.entity_records[0].definition_schema_selections[0].name = Some("Pad".to_string());
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    malformed
        .store(&mut namespace)
        .expect("store malformed definition-schema view");
    assert!(matches!(
        crate::native::CatiaNative::load(&namespace),
        Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
    ));
}

/// Store `native`, rewrite its first object record with `tamper`, and return
/// the message of the load failure the rewritten namespace produces.
fn load_tampered_object_record(
    native: &crate::native::CatiaNative,
    tamper: impl FnOnce(&mut serde_json::Value),
) -> String {
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    native.store(&mut namespace).expect("store object records");
    let arena = namespace
        .arenas_mut()
        .get_mut("object_graph_records")
        .expect("object-record arena");
    let mut record = json::to_value(&arena[0]).unwrap();
    tamper(&mut record);
    arena[0] = json::from_value(record).unwrap();
    match crate::native::CatiaNative::load(&namespace) {
        Ok(_) => panic!("tampered object record loaded"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn native_namespace_rejects_an_object_record_subtype_disagreeing_with_its_payload() {
    let payload = [
        0xb0, 0x83, 0x81, 0xbc, 0x81, 0xbe, 0x81, 0xb1, 0x83, 0x81, 0xbc, 0x81, 0xbe, 0xd1, 0x80,
        0xfe,
    ];
    let records = [object_graph_record(&[0x14, 0x01, 0x82, 0x82], &payload)];
    let native = crate::native::CatiaNative::decode(&entity_backed_object_graph(&records, &[1]));
    assert_eq!(
        native.object_graphs[0].records[0].subtype(),
        crate::object_graph::PayloadSubtype::AtomVector
    );

    let error = load_tampered_object_record(&native, |record| {
        record["subtype"] = cadmpeg_core::json!("Empty");
    });
    assert!(error.contains("subtype"), "{error}");
}

#[test]
fn native_namespace_retains_and_validates_complete_entity_numeric_pairs() {
    let value = [
        0x91, 0x84, 0xe8, 0xe4, 0x07, 0x37, 0x83, 0x81, 0xe6, 0, 0, 0, 0, 0, 0, 0x12, 0x40, 0xe8,
        0xfe, 0xfe,
    ];
    let records = [object_graph_record(&[0x14, 0x01, 0x82, 0x82], &[0xfe])];
    let mut bytes = entity_table_record_with_value(1, &value);
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(&records));

    let native = crate::native::CatiaNative::decode(&bytes);
    let pair = native.entity_records[0]
        .numeric_pair()
        .expect("complete numeric pair");
    assert_eq!(
        pair.slots,
        [
            crate::entity_table::NumericPairSlot::Binary64 {
                bits: 4.5_f64.to_bits(),
                offset: 8,
            },
            crate::entity_table::NumericPairSlot::ZeroLiteral { offset: 17 },
        ]
    );

    let mut wire = json::to_value(&native.entity_records[0]).unwrap();
    wire["numeric_pair"]["slots"][0] =
        json::to_value(crate::entity_table::NumericPairSlot::ZeroLiteral { offset: 8 }).unwrap();
    assert!(json::from_value::<crate::native::entity_record::CatiaEntityRecord>(wire).is_err());
}

#[test]
fn decode_reports_complete_numeric_entity_value_pairs_separately_from_packets() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_numeric_entity_value_pair()),
            &DecodeOptions::default(),
        )
        .expect("decode complete numeric entity-value pair");

    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_NUMERIC_ENTITY_VALUE_PAIR_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_NUMERIC_ENTITY_VALUE_PACKET_COUNT.as_str()
        ),
        0
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.message
            .contains("1 complete numeric entity-value pair(s)")
            && loss
                .message
                .contains("0 embedded numeric entity-value packet(s)")
    }));
}

#[test]
fn native_namespace_retains_and_validates_complete_entity_reference_signatures() {
    let value = [
        0x32, 3, 0, 0, 0, 0x82, 0xe8, 0xe0, 0x0a, 0x37, 0x85, 0x81, b'2', b'(', b'E', b')', 0xfe,
        0x32, 4, 0, 0, 0, 0x82, 0xe9, 0xe0, 0x17, 0x08, 0x37, 0xfe, 0xfe, 0xfe,
    ];
    let records = [
        object_graph_record(&[0x14, 0x01, 0x82, 0x82], &[0xfe]),
        object_graph_record(&[0x14, 0x01, 0x82, 0x83], &[0xfe]),
    ];
    let mut bytes = entity_table_record_with_value(1, &value);
    bytes.extend(entity_table_record_with_value(2, &value));
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(&records));

    let native = crate::native::CatiaNative::decode(&bytes);
    let signature = native.entity_records[0]
        .reference_signature
        .as_ref()
        .expect("complete reference signature");
    assert_eq!(signature.first_field(), 3);
    assert_eq!(signature.second_field(), 4);
    assert_eq!(signature.second_field_offset(), 17);
    assert_eq!(signature.signature(), "2(E)");
    assert_eq!(signature.signature_offset(), 12);

    let mut file = standard_catpart();
    file.splice(16..16, bytes.clone());
    let file_len = u32::try_from(file.len()).expect("bounded CATPart fixture");
    file[8..12].copy_from_slice(&be32(file_len));
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode reference signatures");
    for (key, count) in [
        (crate::coverage::DECODED_REFERENCE_SIGNATURE_COUNT, 2),
        (
            crate::coverage::DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_2_COUNT,
            2,
        ),
        (
            crate::coverage::DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_35_COUNT,
            0,
        ),
        (
            crate::coverage::DECODED_REFERENCE_SIGNATURE_INSTRUCTION_COUNT,
            8,
        ),
        (crate::coverage::DECODED_REFERENCE_SIGNATURE_TOKEN_COUNT, 8),
    ] {
        assert_eq!(
            wire::coverage_count(decoded.report(), key.as_str()),
            count,
            "{}",
            key.as_str()
        );
    }

    let mut malformed = native;
    malformed.entity_records[0].reference_signature = None;
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    malformed
        .store(&mut namespace)
        .expect("store malformed reference-signature view");
    assert!(matches!(
        crate::native::CatiaNative::load(&namespace),
        Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
    ));
}

#[test]
fn native_namespace_tokenizes_and_validates_complete_entity_values() {
    let mut value = vec![0x32, 4, 0, 0, 0, 0x87, 0xe6];
    value.extend_from_slice(&12.5_f64.to_bits().to_le_bytes());
    value.extend_from_slice(&[0x87, 0xe8, 0xfe]);
    let records = [object_graph_record(&[0x14, 0x01, 0x82, 0x82], &[0xfe])];
    let mut bytes = entity_table_record_with_value(1, &value);
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(&records));

    let native = crate::native::CatiaNative::decode(&bytes);
    let fields = native.entity_records[0].value_fields();
    assert_eq!(
        fields,
        [
            crate::value_block::ValueField::SchemaSelector {
                ordinal: 4,
                offset: 0,
            },
            crate::value_block::ValueField::Binary64 {
                bits: 12.5_f64.to_bits(),
                offset: 5,
            },
            crate::value_block::ValueField::Marker {
                code: 0xe8,
                offset: 15,
            },
            crate::value_block::ValueField::Terminator { offset: 17 },
        ]
    );
}

#[test]
fn native_namespace_resolves_and_validates_entity_value_schema_selections() {
    let native =
        crate::native::CatiaNative::decode(&standard_catpart_with_entity_value_schema_selection());
    let selection = &native.entity_records[0].value_schema_selections[0];
    assert_eq!(selection.ordinal, 5);
    assert_eq!(selection.offset, 0);
    assert_eq!(selection.name, "TargetValue");
    assert!(!selection.entry.is_empty());
    assert_eq!(
        selection.encoded_value,
        [
            crate::value_block::ValueField::Binary64 {
                bits: 12.5_f64.to_bits(),
                offset: 5,
            },
            crate::value_block::ValueField::Opcode {
                code: 0xe8,
                offset: 15,
            },
            crate::value_block::ValueField::Atom {
                value: 3851,
                width: 2,
                offset: 16,
            },
            crate::value_block::ValueField::Separator { offset: 18 },
            crate::value_block::ValueField::Terminator { offset: 19 },
            crate::value_block::ValueField::Terminator { offset: 20 },
        ]
    );
    assert_eq!(
        selection.packets,
        [crate::entity_table::EntityValuePacket::Compact {
            offset: 15,
            value_selector: 0x0ae0,
        }]
    );

    let assert_rejected = |malformed: crate::native::CatiaNative| {
        let mut namespace = cadmpeg_ir::NativeNamespace::default();
        malformed
            .store(&mut namespace)
            .expect("store malformed entity-value schema view");
        assert!(matches!(
            crate::native::CatiaNative::load(&namespace),
            Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
        ));
    };

    let mut wrong_name = native.clone();
    wrong_name.entity_records[0].value_schema_selections[0].name = "WrongValue".to_string();
    assert_rejected(wrong_name);

    let mut wrong_packet = native;
    let crate::entity_table::EntityValuePacket::Compact { value_selector, .. } =
        &mut wrong_packet.entity_records[0].value_schema_selections[0].packets[0]
    else {
        panic!("compact value packet");
    };
    *value_selector += 1;
    assert_rejected(wrong_packet);
}

#[test]
fn entity_value_schema_selection_excludes_a_packet_crossing_its_boundary() {
    let native =
        crate::native::CatiaNative::decode(&standard_catpart_with_crossing_entity_value_packet());
    let packets = {
        let fields = native.entity_records[0].value_fields();
        native.entity_records[0].value_packets(&fields)
    };
    assert_eq!(packets.len(), 1);
    assert_eq!(native.entity_records[0].value_schema_selections.len(), 2);
    assert!(native.entity_records[0]
        .value_schema_selections
        .iter()
        .all(|selection| selection.packets.is_empty()));

    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    native
        .store(&mut namespace)
        .expect("store crossing packet fixture");
    crate::native::CatiaNative::load(&namespace).expect("validate canonical packet ownership");
}

/// The minimal `7C05` frame the parser accepts carries four empty byte
/// vectors, so `empty_nested` names a producible record rather than an
/// unreachable one.
#[test]
fn the_minimal_parsed_entity_frame_is_the_empty_nested_body() {
    let frame = entity_table_record_with_definition_and_value(1, &[], &[]);
    let mut bytes = frame.clone();
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x82, 0x82],
        &[0xfe],
    )]));

    let native = crate::native::CatiaNative::decode(&bytes);
    let [record] = native.entity_records.as_slice() else {
        panic!("one minimal entity record");
    };
    assert_eq!(
        record.body,
        crate::native::CatiaEntityRecordBody::empty_nested()
    );
    assert_eq!(record.byte_len(), 24);
    assert_eq!(
        cadmpeg_core::decode::index_from_u64(record.byte_len()).expect("fixture length fits usize"),
        frame.len()
    );
}

#[test]
fn derived_definition_schema_selections_match_decoded_record() {
    let records = [object_graph_record(&[0x14, 0x01, 0x82, 0x82], &[0xfe])];
    let mut bytes =
        entity_table_record_with_definition_and_value(1, &[0, 0, 0x32, 5, 0, 0, 0], &[]);
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(&records));
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Sketch",
    ]));
    let native = crate::native::CatiaNative::decode(&bytes);
    let record = &native.entity_records[0];
    let selectors =
        crate::entity_table::parse_definition_schema_selectors(record.definition_prefix());
    let catalog = native.catalogs.first();
    let admitted = crate::test_support::with_service_context(|ctx| {
        super::super::definition_schema_selections(ctx, &selectors, catalog)
    })
    .expect("derive the definition schema selections");
    assert_eq!(admitted, record.definition_schema_selections);

    let entry = &catalog.expect("fixture catalog").entries[4];
    let class_text = u64::try_from(entry.id.len() + "Sketch".len()).expect("fixture text fits");
    let admitted = crate::test_support::with_retained_limit(class_text, |ctx| {
        super::super::definition_schema_selections(ctx, &selectors, catalog)
    })
    .expect("one class copy fits its own length");
    assert_eq!(admitted, record.definition_schema_selections);
    let error = crate::test_support::with_retained_limit(class_text - 1, |ctx| {
        super::super::definition_schema_selections(ctx, &selectors, catalog)
    })
    .expect_err("the class copy is charged before it is made");
    assert!(matches!(
        error,
        cadmpeg_core::CodecError::ResourceLimit(limit)
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
                && limit.operation == "retain CATIA schema class text"
    ));
}

#[test]
fn schema_selector_value_reads_as_one_selector_field() {
    let value = [0x32, 4, 0, 0, 0];
    let records = [object_graph_record(&[0x14, 0x01, 0x82, 0x82], &[0xfe])];
    let mut bytes = entity_table_record_with_value(1, &value);
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(&records));
    let native = crate::native::CatiaNative::decode(&bytes);
    let record = &native.entity_records[0];
    let fields = record.value_fields();
    assert_eq!(
        fields,
        [crate::value_block::ValueField::SchemaSelector {
            ordinal: 4,
            offset: 0,
        }]
    );
}

#[test]
fn entity_value_selection_packets_match_a_pairwise_window_filter() {
    use crate::entity_table::EntityValuePacket;
    use crate::value_block::ValueField;

    let catalog = super::super::CatiaCatalog {
        id: "catia:catalog#0".to_string(),
        byte_offset: 0,
        byte_len: 1,
        entries: (0..2)
            .map(|ordinal| super::super::CatiaCatalogEntry {
                id: format!("catia:catalog-entry#{ordinal}"),
                parent: "catia:catalog#0".to_string(),
                ordinal,
                byte_offset: 0,
                value: format!("Schema{ordinal}"),
            })
            .collect(),
    };
    // One field per byte. The selector at 24 names no catalog entry, so the
    // window opened at 12 runs on to the selector at 36.
    let fields = (0..48)
        .map(|offset| match offset {
            0 | 12 | 36 => ValueField::SchemaSelector { ordinal: 1, offset },
            24 => ValueField::SchemaSelector { ordinal: 9, offset },
            _ => ValueField::Opcode { code: 0xe6, offset },
        })
        .collect::<Vec<_>>();
    let mut packets = (0..48)
        .rev()
        .map(|offset| EntityValuePacket::Compact {
            offset,
            value_selector: 0,
        })
        .collect::<Vec<_>>();
    packets.extend(
        (0..48)
            .step_by(5)
            .map(|offset| EntityValuePacket::E9Scalar {
                offset,
                scalar_offset: offset + 6,
                bits: 0,
            }),
    );
    let selections = crate::test_support::with_service_context(|ctx| {
        super::super::entity_value_schema_selections(ctx, &fields, Some(&catalog), &packets)
    })
    .expect("derive the synthetic entity value schema selections");

    let windows = [(1, Some(12)), (13, Some(36)), (37, None)];
    assert_eq!(
        selections
            .iter()
            .map(|selection| selection.offset)
            .collect::<Vec<_>>(),
        [0, 12, 36]
    );
    for (selection, (start, end)) in selections.iter().zip(windows) {
        let pairwise = packets
            .iter()
            .filter(|packet| {
                packet.byte_range().is_some_and(|range| {
                    range.start >= start && end.is_none_or(|end| range.end <= end)
                })
            })
            .cloned()
            .collect::<Vec<_>>();
        assert!(!pairwise.is_empty());
        assert_eq!(selection.packets, pairwise);
    }
}
