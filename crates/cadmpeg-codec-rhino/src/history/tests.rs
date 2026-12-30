// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use crate::test_support::test_dump::versioned_anonymous_chunk;
use cadmpeg_test_support::EditableDecodeResult;

use super::{
    parse_value, parse_value_with_warnings, project, HistoryRecord, HistoryValue, RecordType,
    Value, HISTORY_CLASS,
};
use crate::chunks::ArchiveVersion;
use crate::chunks::TCODE_CRC;
use crate::loss::Diagnostics;
use crate::test_support::test_dump::{
    anonymous_chunk, class_wrapper, crc_chunk, crc_table, minimal_document, nested_crc_chunk,
    units_record, utf16_bytes,
};
use crate::wire::Uuid;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

fn anonymous_value(minor: i32, body: &[u8]) -> Vec<u8> {
    versioned_anonymous_chunk(ArchiveVersion::V8, 1, minor, body)
}

fn value(type_code: i32, payload: &[u8]) -> Vec<u8> {
    let mut body = type_code.to_le_bytes().to_vec();
    body.extend(7_i32.to_le_bytes());
    body.extend(payload);
    anonymous_value(0, &body)
}

fn id(value: u8) -> Uuid {
    let mut bytes = [0; 16];
    bytes[15] = value;
    Uuid::from_canonical(bytes)
}

fn record(record_id: u8, command: u8, antecedents: &[u8], descendants: &[u8]) -> HistoryRecord {
    HistoryRecord {
        source_range: usize::from(record_id)..usize::from(record_id) + 1,
        id: id(record_id),
        version: 1,
        command_id: id(command),
        descendants: descendants.iter().copied().map(id).collect(),
        antecedents: antecedents.iter().copied().map(id).collect(),
        values: vec![HistoryValue {
            id: 7,
            value: Value::Doubles(vec![2.5]),
        }],
        record_type: Some(RecordType::FeatureParameters),
        copy_on_replace: Some(false),
    }
}

fn source_band_history_record_with_major(
    archive: ArchiveVersion,
    major: i32,
    minor: i32,
    record_type: i32,
    history_values: &[Vec<u8>],
) -> Vec<u8> {
    let mut values_body = i32::try_from(history_values.len())
        .expect("fixture value count")
        .to_le_bytes()
        .to_vec();
    for value in history_values {
        values_body.extend(value);
    }
    values_body.extend([0xcc, 0xdd]);
    let values = anonymous_chunk(archive, 0, &values_body);
    let empty_list = anonymous_chunk(archive, 0, &0_i32.to_le_bytes());

    let mut body = id(1).to_wire().to_vec();
    body.extend(42_i32.to_le_bytes());
    body.extend(id(2).to_wire());
    body.extend(&empty_list);
    body.extend(&empty_list);
    body.extend(values);
    if minor >= 1 {
        body.extend(record_type.to_le_bytes());
    }
    if minor >= 2 {
        body.push(1);
    }
    body.extend([0xaa, 0xbb]);

    let payload = versioned_anonymous_chunk(archive, major, minor, &body);
    let class = class_wrapper(archive, HISTORY_CLASS.to_wire(), &payload);
    crc_chunk(archive, 0x2000_807b, &class)
}

fn history_record_with_point_geometry(archive: ArchiveVersion) -> Vec<u8> {
    let mut geometry_payload = 1_i32.to_le_bytes().to_vec();
    geometry_payload.extend(crate::test_support::test_archive::class_wrapper(
        crate::test_support::test_dump::POINT_CLASS,
        &crate::test_support::test_archive::point_payload([1.0, 2.0, 3.0]),
    ));
    let geometry_value = value(10, &anonymous_chunk(archive, 0, &geometry_payload));
    let mut values_body = 1_i32.to_le_bytes().to_vec();
    values_body.extend(geometry_value);
    let values = anonymous_chunk(archive, 0, &values_body);
    let empty_list = anonymous_chunk(archive, 0, &0_i32.to_le_bytes());
    let mut body = id(1).to_wire().to_vec();
    body.extend(42_i32.to_le_bytes());
    body.extend(id(2).to_wire());
    body.extend(&empty_list);
    body.extend(&empty_list);
    body.extend(values);
    body.extend(1_i32.to_le_bytes());
    body.push(0);
    let payload = versioned_anonymous_chunk(archive, 1, 2, &body);
    let class = class_wrapper(archive, HISTORY_CLASS.to_wire(), &payload);
    nested_crc_chunk(archive, 0x2000_807b, &class)
}

#[test]
fn projection_links_unique_prior_producers_and_preserves_native_parameters() {
    let records = [record(1, 11, &[], &[40]), record(2, 12, &[40], &[41])];
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    assert_eq!(
        project(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &records,
            &mut ir,
        )
        .expect("history projection")
        .dropped_dependencies,
        0
    );
    let records = ir
        .native
        .namespace_any("rhino")
        .expect("rhino namespace")
        .arenas()
        .get("history_records")
        .expect("history records");
    assert_eq!(records.len(), 2);
    assert_eq!(
        records[1].id(),
        "rhino:history:record#00000000-0000-0000-0000-000000000002"
    );
}

#[test]
fn projection_counts_dependency_with_ambiguous_producers() {
    let records = [
        record(1, 11, &[], &[40]),
        record(2, 12, &[], &[40]),
        record(3, 13, &[40], &[41]),
    ];
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    assert_eq!(
        project(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &records,
            &mut ir,
        )
        .expect("history projection")
        .dropped_dependencies,
        1
    );
}

#[test]
fn full_history_document_retains_geometry_without_a_unit_scale() {
    let archive = ArchiveVersion::V8;
    let history_record = history_record_with_point_geometry(archive);
    for (unit, retained) in [
        (Some(2), false),
        (Some(0), false),
        (Some(255), true),
        (None, true),
    ] {
        let unit_records = unit
            .map(|value| vec![units_record(archive, value)])
            .unwrap_or_default();
        let bytes = minimal_document(
            "80",
            &[
                crc_table(archive, 0x1000_0014, &[]),
                crc_table(archive, 0x1000_0015, &unit_records),
                crc_table(archive, 0x1000_0013, &[]),
                crc_table(archive, 0x1000_0026, std::slice::from_ref(&history_record)),
            ],
        );
        let result = EditableDecodeResult::from(
            crate::RhinoCodec
                .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
                .expect("complete history document"),
        );
        assert_eq!(result.ir().design.features.len(), 1);
        if retained {
            let Some((_, source)) = result
                .source_fidelity()
                .retained_records()
                .iter()
                .find(|(id, _)| id.as_str().starts_with("rhino:history:source#"))
            else {
                panic!(
                    "history source was not retained; keys={:?}",
                    result
                        .source_fidelity()
                        .retained_records()
                        .keys()
                        .collect::<Vec<_>>()
                )
            };
            assert_eq!(source.data(), Some(history_record.as_slice()));
            assert_eq!(
                source.untyped().iter().copied().collect::<Vec<_>>(),
                [cadmpeg_core::decode::ArenaClass::Model]
            );
            assert!(result.ir().design.features[0].unstated.is_some());
            assert!(result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::RhinoLossCode::HistoryGeometryNotTransferred.kind()
                    && loss.message.contains("no coordinate-unit binding")
            }));
        } else {
            assert!(result.ir().design.features[0].unstated.is_none());
            assert!(!result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::RhinoLossCode::HistoryGeometryNotTransferred.kind()
            }));
            assert!(!result
                .source_fidelity()
                .retained_records()
                .keys()
                .any(|id| id.as_str().starts_with("rhino:history:source#")));
        }
    }
}

fn scan_history_table(
    records: &[Vec<u8>],
) -> Result<crate::container::Scan<'static>, cadmpeg_core::CodecError> {
    let archive = ArchiveVersion::V5;
    crate::container::scan_owned(minimal_document(
        "50",
        &[
            crc_table(archive, 0x1000_0014, &[]),
            crc_table(archive, 0x1000_0015, &[]),
            crc_table(archive, 0x1000_0013, &[]),
            crc_table(archive, 0x1000_0026, records),
        ],
    ))
}

#[test]
fn future_history_major_is_retained_as_a_complete_record() {
    let archive = ArchiveVersion::V5;
    let future_record = source_band_history_record_with_major(archive, 2, 1, 1, &[]);
    let scan =
        scan_history_table(std::slice::from_ref(&future_record)).expect("future history record");
    assert!(scan.history.is_empty());
    let retained = scan
        .opaque_records
        .iter()
        .find(|record| record.table_typecode & !TCODE_CRC == 0x1000_0026)
        .expect("future history record is retained");
    assert_eq!(retained.record.typecode, 0x2000_807b);
    assert_eq!(
        &scan.data[retained.record.range.clone()],
        future_record.as_slice()
    );
}

#[test]
fn an_unknown_history_record_kept_without_decoding_is_untyped_model_content() {
    let archive = ArchiveVersion::V5;
    let record = source_band_history_record_with_major(archive, 1, 1, 2, &[]);
    let bytes = minimal_document(
        "50",
        &[
            crc_table(archive, 0x1000_0014, &[]),
            crc_table(archive, 0x1000_0015, &[]),
            crc_table(archive, 0x1000_0013, &[]),
            crc_table(archive, 0x1000_0026, std::slice::from_ref(&record)),
        ],
    );
    let result = EditableDecodeResult::from(
        crate::RhinoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("history document"),
    );
    let marked = result
        .source_fidelity()
        .retained_records()
        .iter()
        .filter(|(_, retained)| !retained.untyped().is_empty())
        .map(|(id, retained)| {
            (
                id.as_str().to_owned(),
                retained.data().map(<[u8]>::to_vec),
                retained.untyped().iter().copied().collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(marked.len(), 1, "{marked:?}");
    assert!(marked[0].0.starts_with("rhino:opaque:record#"));
    assert_eq!(marked[0].1.as_deref(), Some(record.as_slice()));
    assert_eq!(marked[0].2, [cadmpeg_core::decode::ArenaClass::Model]);
}

#[test]
fn embedded_geometry_polyedge_and_subd_chain_values_are_typed() {
    let geometry = crate::test_support::test_archive::class_wrapper(
        crate::test_support::test_dump::POINT_CLASS,
        &crate::test_support::test_archive::point_payload([1.0, 2.0, 3.0]),
    );
    let mut geometry_payload = 1_i32.to_le_bytes().to_vec();
    geometry_payload.extend(geometry);
    let geometry_value = value(10, &anonymous_value(0, &geometry_payload));
    let (parsed, next) = parse_value(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &geometry_value,
        0,
        geometry_value.len(),
        ArchiveVersion::V8,
    )
    .expect("embedded geometry");
    assert_eq!(next, geometry_value.len());
    assert!(matches!(&parsed.value, Value::Geometries(values)
        if values.len() == 1
            && values[0].class_id == Uuid::from_wire(crate::test_support::test_dump::POINT_CLASS)));
    let mut polyedge = 0_i32.to_le_bytes().to_vec();
    polyedge.extend(2_i32.to_le_bytes());
    polyedge.extend(0.25_f64.to_le_bytes());
    polyedge.extend(0.75_f64.to_le_bytes());
    polyedge.extend(3_i32.to_le_bytes());
    let mut polyedges = 1_i32.to_le_bytes().to_vec();
    polyedges.extend(anonymous_value(0, &polyedge));
    let polyedge_value = value(13, &anonymous_value(0, &polyedges));
    let (parsed, _) = parse_value(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &polyedge_value,
        0,
        polyedge_value.len(),
        ArchiveVersion::V8,
    )
    .expect("polyedge");
    let Value::PolyEdges(values) = parsed.value else {
        panic!("expected polyedges");
    };
    assert_eq!(values.len(), 1);
    assert!(values[0].polyedge.segments.is_empty());
    assert_eq!(values[0].polyedge.parameters, [0.25, 0.75]);
    assert_eq!(Some(values[0].evaluation_mode), Some(3));

    let subd_id = id(42);
    let mut chain = [0_u8; 16].to_vec();
    chain[15] = 42;
    chain.extend(2_i32.to_le_bytes());
    chain.extend(2_i32.to_le_bytes());
    chain.extend(11_u32.to_le_bytes());
    chain.extend(12_u32.to_le_bytes());
    chain.extend(2_i32.to_le_bytes());
    chain.extend([0, 1]);
    let mut chains = 1_i32.to_le_bytes().to_vec();
    chains.extend(anonymous_value(1, &chain));
    let chain_value = value(14, &anonymous_value(1, &chains));
    let (parsed, _) = parse_value(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &chain_value,
        0,
        chain_value.len(),
        ArchiveVersion::V8,
    )
    .expect("SubD edge chain");
    assert!(matches!(parsed.value, Value::SubdEdgeChains(values)
    if values.len() == 1
        && values[0].subd_id == subd_id
        && values[0].edges.as_ref().is_some_and(|edges| {
            edges.iter().map(|edge| (edge.id, edge.reversed)).collect::<Vec<_>>()
                == [(11, false), (12, true)]
        })));
}

#[test]
fn unknown_history_subd_orientation_is_malformed() {
    let archive = ArchiveVersion::V8;
    let mut chain = [0_u8; 16].to_vec();
    chain.extend(1_i32.to_le_bytes());
    chain.extend(1_i32.to_le_bytes());
    chain.extend(11_u32.to_le_bytes());
    chain.extend(1_i32.to_le_bytes());
    chain.push(2);
    let mut chains = 1_i32.to_le_bytes().to_vec();
    chains.extend(anonymous_value(1, &chain));
    let history_value = value(14, &anonymous_value(1, &chains));
    let record = source_band_history_record_with_major(archive, 1, 1, 1, &[history_value]);
    let bytes = minimal_document(
        "80",
        &[
            crc_table(archive, 0x1000_0014, &[]),
            crc_table(archive, 0x1000_0015, &[]),
            crc_table(archive, 0x1000_0013, &[]),
            crc_table(archive, 0x1000_0026, std::slice::from_ref(&record)),
        ],
    );
    let scan = crate::container::scan_owned(bytes).expect("history table");
    assert!(scan.history.is_empty());
    assert!(scan
        .warnings
        .messages()
        .any(|message| message.contains("orientation")));
    let retained = scan
        .opaque_records
        .iter()
        .find(|value| value.table_typecode & !TCODE_CRC == 0x1000_0026)
        .expect("invalid orientation retained");
    assert_eq!(&scan.data[retained.record.range.clone()], record.as_slice());
}

#[test]
fn subd_edge_chain_count_mismatch_drops_dependent_arrays_with_a_diagnostic() {
    let mut chain = [0_u8; 16].to_vec();
    chain[15] = 42;
    chain.extend(2_i32.to_le_bytes());
    chain.extend(2_i32.to_le_bytes());
    chain.extend(11_u32.to_le_bytes());
    chain.extend(12_u32.to_le_bytes());
    chain.extend(1_i32.to_le_bytes());
    chain.push(0);
    let mut chains = 1_i32.to_le_bytes().to_vec();
    chains.extend(anonymous_value(1, &chain));
    let value = value(14, &anonymous_value(1, &chains));
    let mut warnings = Diagnostics::new();
    let (parsed, _) = parse_value_with_warnings(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &value,
        0,
        value.len(),
        ArchiveVersion::V8,
        &mut warnings,
    )
    .expect("mismatched redundant arrays remain bounded");
    assert!(matches!(
        parsed.value,
        Value::SubdEdgeChains(values)
            if values.len() == 1
                && values[0].edges.is_none()
    ));
    assert_eq!(warnings.len(), 1);
}

#[test]
pub(crate) fn scan_decodes_history_identity_dependencies_and_typed_values() {
    let archive = ArchiveVersion::V5;
    let record_id = [1, 0, 0, 0, 2, 0, 3, 0, 4, 5, 6, 7, 8, 9, 10, 11];
    let command_id = [12, 0, 0, 0, 13, 0, 14, 0, 15, 16, 17, 18, 19, 20, 21, 22];
    let descendant = [23, 0, 0, 0, 24, 0, 25, 0, 26, 27, 28, 29, 30, 31, 32, 33];
    let antecedent = [34, 0, 0, 0, 35, 0, 36, 0, 37, 38, 39, 40, 41, 42, 43, 44];
    let uuid_list = |uuid: [u8; 16]| {
        let mut body = 1_i32.to_le_bytes().to_vec();
        body.extend(uuid);
        anonymous_chunk(archive, 0, &body)
    };
    let value = |kind: i32, id: i32, payload: &[u8]| {
        let mut body = kind.to_le_bytes().to_vec();
        body.extend(id.to_le_bytes());
        body.extend(payload);
        anonymous_chunk(archive, 0, &body)
    };
    let mut integers = 2_i32.to_le_bytes().to_vec();
    integers.extend(7_i32.to_le_bytes());
    integers.extend((-9_i32).to_le_bytes());
    let mut text = 1_i32.to_le_bytes().to_vec();
    text.extend(utf16_bytes("distance"));
    let referenced_object = [45, 0, 0, 0, 46, 0, 47, 0, 48, 49, 50, 51, 52, 53, 54, 55];
    let mut object_reference = referenced_object.to_vec();
    object_reference.extend(7_i32.to_le_bytes());
    object_reference.extend(8_i32.to_le_bytes());
    object_reference.extend(4_i32.to_le_bytes());
    for coordinate in [1.0_f64, 2.0, 3.0] {
        object_reference.extend(coordinate.to_le_bytes());
    }
    object_reference.extend(9_i32.to_le_bytes());
    object_reference.extend(10_i32.to_le_bytes());
    object_reference.extend(11_i32.to_le_bytes());
    for parameter in [0.1_f64, 0.2, 0.3, 0.4] {
        object_reference.extend(parameter.to_le_bytes());
    }
    object_reference.extend(0_i32.to_le_bytes());
    for bound in [0.0_f64, 1.0, 2.0, 3.0, 4.0, 5.0] {
        object_reference.extend(bound.to_le_bytes());
    }
    object_reference.extend(12_i32.to_le_bytes());
    let object_reference = anonymous_chunk(archive, 3, &object_reference);
    let mut object_references = 1_i32.to_le_bytes().to_vec();
    object_references.extend(object_reference);
    let values = [
        value(2, 10, &integers),
        value(8, 20, &text),
        value(9, 25, &object_references),
        value(99, 30, &[0xaa, 0xbb]),
    ];
    let mut values_body = 4_i32.to_le_bytes().to_vec();
    values_body.extend(values.concat());
    let mut body = record_id.to_vec();
    body.extend(202_607_130_i32.to_le_bytes());
    body.extend(command_id);
    body.extend(uuid_list(descendant));
    body.extend(uuid_list(antecedent));
    body.extend(anonymous_chunk(archive, 0, &values_body));
    body.extend(1_i32.to_le_bytes());
    body.push(1);
    let payload = anonymous_chunk(archive, 2, &body);
    let history_class = [
        0x2f, 0xfd, 0xd0, 0xec, 0x88, 0x20, 0xdc, 0x49, 0x96, 0x41, 0x9c, 0xf7, 0xa2, 0x8f, 0xfa,
        0x6b,
    ];
    let record = crc_chunk(
        archive,
        0x2000_807b,
        &class_wrapper(archive, history_class, &payload),
    );
    let scan = scan_history_table(&[record]).expect("typed history record");
    let history = &scan.history[0];
    assert_eq!(
        history.id.to_string(),
        "00000001-0002-0003-0405-060708090a0b"
    );
    assert_eq!(history.version, 202_607_130);
    assert_eq!(
        history.command_id.to_string(),
        "0000000c-000d-000e-0f10-111213141516"
    );
    assert_eq!(history.descendants.len(), 1);
    assert_eq!(history.antecedents.len(), 1);
    assert_eq!(history.values.len(), 4);
    assert!(matches!(
        &history.values[0].value,
        crate::history::Value::Integers(values) if values == &[7, -9]
    ));
    assert!(matches!(
        &history.values[1].value,
        crate::history::Value::Strings(values) if values == &["distance"]
    ));
    assert!(matches!(
        &history.values[2].value,
        crate::history::Value::ObjectReferences(values)
            if values.len() == 1
                && values[0].object_id.to_string() == "0000002d-002e-002f-3031-323334353637"
                && values[0].component == [7, 8]
                && values[0].geometry_type == 4
                && values[0].point.0.get() == [1.0, 2.0, 3.0]
                && values[0].evaluation.parameter_type == 9
                && values[0].evaluation.component == [10, 11]
                && values[0].evaluation.parameters == [0.1, 0.2, 0.3, 0.4]
                && values[0].evaluation.intervals
                    == [Some([0.0, 1.0]), Some([2.0, 3.0]), Some([4.0, 5.0])]
                && values[0].instance_path.is_empty()
                && values[0].osnap_mode == Some(12)
    ));
    assert!(matches!(
        history.values[3].value,
        crate::history::Value::Opaque { type_code: 99, .. }
    ));
    assert_eq!(
        history.record_type,
        Some(crate::history::RecordType::FeatureParameters)
    );
    assert_eq!(history.copy_on_replace, Some(true));

    let decoded = crate::decode::decode_for_test(&scan);
    assert_eq!(decoded.ir().design.features.len(), 1);
    assert_eq!(
        decoded.ir().design.features[0]
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("rhino:history:record#00000001-0002-0003-0405-060708090a0b")
    );
}

#[test]
fn malformed_history_record_emits_coded_warning() {
    let archive = ArchiveVersion::V8;
    let bad = crc_chunk(archive, 0x2000_807b, &[0xde, 0xad]);
    let bytes = minimal_document(
        "80",
        &[
            crc_table(archive, 0x1000_0014, &[]),
            crc_table(archive, 0x1000_0015, &[]),
            crc_table(archive, 0x1000_0013, &[]),
            crc_table(archive, 0x1000_0026, &[bad]),
        ],
    );
    let scan = crate::container::scan_owned(bytes).expect("history table");
    assert!(
        scan.warnings.iter().any(|w| w.code.is_some()),
        "{:?}",
        scan.warnings
    );
}

#[test]
fn embedded_history_geometry_crc_warning_is_preserved() {
    let archive = ArchiveVersion::V8;
    let mut bad_uuid_chunk = crc_chunk(archive, 0x0002_fffb, &[1; 16]);
    let last = bad_uuid_chunk.len() - 1;
    bad_uuid_chunk[last] ^= 1;
    let mut wrapper_body = bad_uuid_chunk;
    wrapper_body.extend(crc_chunk(archive, 0x0002_fffc, &[]));
    wrapper_body.extend(crate::test_support::test_dump::short_chunk(
        archive,
        0x8002_7fff,
        0,
    ));
    let wrapper = crate::test_support::test_dump::long_chunk(archive, 0x0002_7ffa, &wrapper_body);
    let mut list_body = 1_i32.to_le_bytes().to_vec();
    list_body.extend(wrapper);
    let geom_value = value(10, &anonymous_value(0, &list_body));
    let record = source_band_history_record_with_major(archive, 1, 1, 1, &[geom_value]);
    let bytes = minimal_document(
        "80",
        &[
            crc_table(archive, 0x1000_0014, &[]),
            crc_table(archive, 0x1000_0015, &[]),
            crc_table(archive, 0x1000_0013, &[]),
            crc_table(archive, 0x1000_0026, &[record]),
        ],
    );
    let scan = crate::container::scan_owned(bytes).expect("history table");
    assert!(
        scan.warnings
            .iter()
            .any(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure)),
        "{:?}",
        scan.warnings
    );
}

#[test]
fn repeated_ambiguous_antecedent_counts_once() {
    let records = [
        record(1, 11, &[], &[40]),
        record(2, 12, &[], &[40]),
        record(3, 13, &[40, 40], &[41]),
    ];
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let dropped = project(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
        &records,
        &mut ir,
    )
    .expect("history projection")
    .dropped_dependencies;
    assert_eq!(dropped, 1);
}

#[test]
fn duplicate_history_record_uuid_reports_duplicate_record_resolved() {
    let records = [record(1, 11, &[], &[40]), record(1, 12, &[], &[41])];
    let mut scan = crate::test_support::test_dump::scan_with_objects(&[]);
    scan.history = records.to_vec();
    let result = crate::decode::decode_for_test(&scan);
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::RhinoLossCode::DuplicateRecordResolved.kind()
        }),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn poly_edge_rejects_mismatched_parameter_count() {
    let archive = ArchiveVersion::V8;
    let mut payload = 1_i32.to_le_bytes().to_vec();
    let mut wrapper_body = crc_chunk(archive, 0x0002_fffb, &[1; 16]);
    wrapper_body.extend(crc_chunk(archive, 0x0002_fffc, &[]));
    wrapper_body.extend(crate::test_support::test_dump::short_chunk(
        archive,
        0x8002_7fff,
        0,
    ));
    payload.extend(crate::test_support::test_dump::long_chunk(
        archive,
        0x0002_7ffa,
        &wrapper_body,
    ));
    payload.extend(1_i32.to_le_bytes());
    payload.extend(0.0_f64.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    let chunk = anonymous_value(0, &payload);
    let err = super::poly_edge(&chunk, 0, chunk.len(), archive)
        .expect_err("1 segment requires 2 joint parameters, not 1");
    assert!(
        matches!(err, crate::chunks::FramingError::Structural { .. }),
        "{err:?}"
    );
}
