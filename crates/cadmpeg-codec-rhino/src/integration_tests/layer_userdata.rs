// SPDX-License-Identifier: Apache-2.0
//! Layer class-userdata retention contracts.

use cadmpeg_test_support::EditableDecodeResult;

use super::{assert_valid, decode};
use crate::chunks::ArchiveVersion;
use crate::settings::LAYER_EXTENSIONS;
use crate::wire::Uuid;

const LAYER_CLASS: [u8; 16] = [
    0x13, 0x98, 0x80, 0x95, 0x85, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const OPENNURBS5_APPLICATION: Uuid = Uuid::from_canonical([
    0xc8, 0xcd, 0xa5, 0x97, 0xd9, 0x57, 0x46, 0x25, 0xa4, 0xb3, 0xa0, 0xb5, 0x10, 0xfc, 0x30, 0xd4,
]);
const OBSOLETE_LAYER_SETTINGS: Uuid = Uuid::from_canonical([
    0xbf, 0xb6, 0x3c, 0x09, 0x4b, 0xc7, 0x47, 0x27, 0x89, 0xbb, 0x7c, 0xc7, 0x54, 0x11, 0x82, 0x00,
]);

fn layer_payload(archive: ArchiveVersion) -> Vec<u8> {
    let rendering = crate::test_support::test_dump::crc_chunk(
        archive,
        0x4000_8000,
        &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    layer_payload_with(&rendering, &[0])
}

fn layer_payload_with(rendering: &[u8], extension_items: &[u8]) -> Vec<u8> {
    layer_payload_with_id(rendering, extension_items, [0x11; 16])
}

fn layer_payload_with_id(rendering: &[u8], extension_items: &[u8], id: [u8; 16]) -> Vec<u8> {
    let mut payload = vec![0x1f];
    payload.extend(0_i32.to_le_bytes());
    payload.extend(7_i32.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend((-1_i32).to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend([10, 20, 30, 255]);
    payload.extend(0_i16.to_le_bytes());
    payload.extend(0_i16.to_le_bytes());
    payload.extend(0.0_f64.to_le_bytes());
    payload.extend(1.0_f64.to_le_bytes());
    payload.extend(crate::test_support::test_dump::utf16_bytes("layer-witness"));
    payload.push(1);
    payload.extend((-1_i32).to_le_bytes());
    payload.extend([40, 50, 60, 255]);
    payload.extend(0.25_f64.to_le_bytes());
    payload.push(0);
    payload.extend(id);
    payload.extend([0; 16]);
    payload.push(1);
    payload.extend(rendering);
    payload.extend([0; 16]);
    payload.extend(extension_items);
    payload
}

fn layer_userdata(archive: ArchiveVersion, payload: &[u8]) -> Vec<u8> {
    let application = Uuid::from_canonical([
        0xc8, 0xcd, 0xa5, 0x97, 0xd9, 0x57, 0x46, 0x25, 0xa4, 0xb3, 0xa0, 0xb5, 0x10, 0xfc, 0x30,
        0xd4,
    ])
    .to_wire();
    crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
        archive,
        LAYER_EXTENSIONS.to_wire(),
        application,
        60,
        202_608_010,
        payload,
    )
}

fn obsolete_layer_userdata(archive: ArchiveVersion, class_uuid: Uuid, major: i32) -> Vec<u8> {
    let payload = crate::test_support::test_dump::crc_chunk(
        archive,
        0x4000_8000,
        &[
            major.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
            [0xde, 0xad].as_slice(),
        ]
        .concat(),
    );
    crate::test_support::test_dump::class_userdata_v2_with_class_and_item_direct_payload(
        archive,
        class_uuid.to_wire(),
        class_uuid.to_wire(),
        OPENNURBS5_APPLICATION.to_wire(),
        50,
        202_608_010,
        &payload,
    )
}

fn malformed_obsolete_layer_userdata(archive: ArchiveVersion, class_uuid: Uuid) -> Vec<u8> {
    crate::test_support::test_dump::class_userdata_v2_with_class_and_item_direct_payload(
        archive,
        class_uuid.to_wire(),
        class_uuid.to_wire(),
        OPENNURBS5_APPLICATION.to_wire(),
        50,
        202_608_010,
        &[0xde, 0xad],
    )
}

fn layer_record(archive: ArchiveVersion, userdata_payload: &[u8]) -> Vec<u8> {
    layer_record_with_userdata(archive, &layer_userdata(archive, userdata_payload))
}

fn layer_record_with_userdata(archive: ArchiveVersion, userdata: &[u8]) -> Vec<u8> {
    let class = crate::test_support::test_dump::class_wrapper_with_userdata(
        archive,
        LAYER_CLASS,
        &layer_payload(archive),
        userdata,
    );
    #[allow(clippy::single_range_in_vec_init)] // The class wrapper is one checksum child.
    crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x2000_8050,
        &class,
        &[0..class.len()],
    )
}

fn layer_record_with_id(archive: ArchiveVersion, id: [u8; 16]) -> Vec<u8> {
    let rendering = crate::test_support::test_dump::crc_chunk(
        archive,
        0x4000_8000,
        &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    let class = crate::test_support::test_dump::class_wrapper_with_userdata(
        archive,
        LAYER_CLASS,
        &layer_payload_with_id(&rendering, &[0], id),
        &[],
    );
    #[allow(clippy::single_range_in_vec_init)] // The class wrapper is one checksum child.
    crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x2000_8050,
        &class,
        &[0..class.len()],
    )
}

fn layer_record_with_rendering_and_extensions(
    archive: ArchiveVersion,
    rendering: &[u8],
    extension_items: &[u8],
) -> Vec<u8> {
    let class = crate::test_support::test_dump::class_wrapper_with_userdata(
        archive,
        LAYER_CLASS,
        &layer_payload_with(rendering, extension_items),
        &[],
    );
    #[allow(clippy::single_range_in_vec_init)] // The class wrapper is one checksum child.
    crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x2000_8050,
        &class,
        &[0..class.len()],
    )
}

fn obsolete_mapping_rendering(archive: ArchiveVersion, mapping_major: i32) -> Vec<u8> {
    obsolete_mapping_rendering_with_version(archive, mapping_major, 1)
}

fn obsolete_mapping_rendering_with_version(
    archive: ArchiveVersion,
    mapping_major: i32,
    mapping_minor: i32,
) -> Vec<u8> {
    let mut channel_body = 7_i32.to_le_bytes().to_vec();
    channel_body.extend([0x33; 16]);
    channel_body.extend(
        (0..16)
            .map(|index| if index % 5 == 0 { 1.0 } else { 0.0 })
            .flat_map(f64::to_le_bytes),
    );
    let mut channel_payload = mapping_major.to_le_bytes().to_vec();
    channel_payload.extend(mapping_minor.to_le_bytes());
    channel_payload.extend(channel_body);
    let channel = crate::test_support::test_dump::crc_chunk(archive, 0x4000_8000, &channel_payload);

    let mut material_body = vec![1, 0, 0, 0, 0, 0, 0, 0];
    material_body.extend([0x11; 16]);
    material_body.extend([0x22; 16]);
    material_body.extend(1_i32.to_le_bytes());
    let channel_start = material_body.len();
    material_body.extend(channel);
    let channel_end = material_body.len();
    let material = crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x4000_8000,
        &material_body,
        std::slice::from_ref(&(channel_start..channel_end)),
    );

    let mut rendering_body = vec![1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
    let material_start = rendering_body.len();
    rendering_body.extend(material);
    let material_end = rendering_body.len();
    rendering_body.extend([0xaa, 0xbb]);
    crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x4000_8000,
        &rendering_body,
        std::slice::from_ref(&(material_start..material_end)),
    )
}

fn embedded_linetype(archive: ArchiveVersion, segment_tags: [u32; 2]) -> Vec<u8> {
    let model_attributes = crate::test_support::test_dump::crc_chunk(archive, 0x4000_8002, &[]);
    let mut body = Vec::new();
    body.extend(2_i32.to_le_bytes());
    body.extend(4_i32.to_le_bytes());
    body.extend(&model_attributes);
    body.extend(2_i32.to_le_bytes());
    for (length, tag) in [1.5_f64, 2.5].into_iter().zip(segment_tags) {
        body.extend(length.to_le_bytes());
        body.extend(tag.to_le_bytes());
    }
    body.push(0);
    crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x4000_8000,
        &body,
        std::slice::from_ref(&(8..8 + model_attributes.len())),
    )
}

fn document(archive: ArchiveVersion, layer: Vec<u8>) -> Vec<u8> {
    document_with_stamp(archive, layer, Some(202_608_010))
}

fn document_with_stamp(
    archive: ArchiveVersion,
    layer: Vec<u8>,
    writer_version: Option<i64>,
) -> Vec<u8> {
    let properties: Vec<Vec<u8>> = writer_version
        .map(|value| {
            vec![crate::test_support::test_dump::short_chunk(
                archive,
                0xa000_0026,
                value,
            )]
        })
        .unwrap_or_default();
    crate::test_support::test_dump::minimal_document(
        "80",
        &[
            crate::test_support::test_dump::table(archive, 0x1000_0014, &properties),
            crate::test_support::test_dump::table(archive, 0x1000_0015, &[]),
            crate::test_support::test_dump::table(archive, 0x1000_0011, &[layer]),
            crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
        ],
    )
}

fn assert_layer_record_retained(result: &EditableDecodeResult, layer: &[u8], message: &str) {
    let layers = &result.ir().native.namespace_any("rhino").unwrap().arenas()["layers"];
    assert_eq!(layers.len(), 1);
    let fields = layers[0].fields().unwrap();
    assert_eq!(
        fields
            .get("archive_index")
            .and_then(serde_json::Value::as_i64),
        Some(7)
    );
    assert_eq!(
        fields.get("name").and_then(serde_json::Value::as_str),
        Some("layer-witness")
    );
    assert!(fields
        .get("per_viewport_settings")
        .is_none_or(|value| value.as_array().is_some_and(Vec::is_empty)));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains(message)));
    let retained = result
        .source_fidelity()
        .retained_records()
        .iter()
        .find(|(id, _)| {
            id.as_str()
                .starts_with("rhino:opaque:record#10000011-20008050-")
        })
        .map(|(_, record)| record)
        .expect("layer record is retained");
    assert_eq!(retained.data(), Some(layer));
    assert_valid(result);
}

#[test]
fn layer_userdata_future_payload_retains_complete_layer_record() {
    let archive = ArchiveVersion::V8;
    let outer_payload = crate::test_support::test_dump::crc_chunk(
        archive,
        0x4000_8000,
        &[
            2_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
            [0xde, 0xad].as_slice(),
        ]
        .concat(),
    );
    let layer = layer_record(archive, &outer_payload);
    let result = decode(document(archive, layer.clone()));
    assert_layer_record_retained(&result, &layer, "layer per-viewport userdata at offset");
}

/// The layer parent-link charge reaches the report as a typed loss code.
///
/// `parse_layer` creates the typed loss at the decision site. This asserts the
/// code that survives the decode pipeline.
#[test]
fn unstamped_layer_carries_the_parent_link_typed_loss_code() {
    let archive = ArchiveVersion::V8;
    let layer = layer_record(archive, &[0xde, 0xad]);

    let unstamped = decode(document_with_stamp(archive, layer.clone(), None));
    assert!(
        unstamped.report().losses.iter().any(|loss| {
            loss.code == crate::loss::RhinoLossCode::SourceWriterStampUnverified.kind()
                && loss.message.contains("layer parent link")
        }),
        "{:?}",
        unstamped.report().losses
    );

    // The same record under a stamp: the parent link is read, so nothing is
    // charged and the layer still reaches the native arena.
    let stamped = decode(document(archive, layer));
    let layers = &stamped.ir().native.namespace_any("rhino").unwrap().arenas()["layers"];
    assert_eq!(layers.len(), 1);
    assert!(
        !stamped
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::SourceWriterStampUnverified.kind()),
        "{:?}",
        stamped.report().losses
    );
}

#[test]
fn layer_userdata_malformed_payload_retains_complete_layer_record() {
    let archive = ArchiveVersion::V8;
    let layer = layer_record(archive, &[0xde, 0xad]);
    let result = decode(document(archive, layer.clone()));
    assert_layer_record_retained(&result, &layer, "layer per-viewport userdata at offset");
}

#[test]
fn obsolete_layer_settings_are_consumed_without_typed_layer_fields() {
    let archive = ArchiveVersion::V8;
    for major in [1, 2] {
        let userdata = obsolete_layer_userdata(archive, OBSOLETE_LAYER_SETTINGS, major);
        let layer = layer_record_with_userdata(archive, &userdata);
        let result = decode(document(archive, layer));
        let layers = &result.ir().native.namespace_any("rhino").unwrap().arenas()["layers"];
        assert_eq!(layers.len(), 1);
        let fields = layers[0].fields().unwrap();
        assert_eq!(
            fields.get("name").and_then(serde_json::Value::as_str),
            Some("layer-witness")
        );
        assert!(fields
            .get("per_viewport_settings")
            .is_none_or(|value| value.as_array().is_some_and(Vec::is_empty)));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("layer per-viewport userdata")));
        assert_valid(&result);
    }
}

#[test]
fn malformed_obsolete_layer_settings_are_discarded_without_altering_the_layer() {
    let archive = ArchiveVersion::V8;
    let userdata = malformed_obsolete_layer_userdata(archive, OBSOLETE_LAYER_SETTINGS);
    let layer = layer_record_with_userdata(archive, &userdata);
    let result = decode(document(archive, layer));
    let layers = &result.ir().native.namespace_any("rhino").unwrap().arenas()["layers"];
    assert_eq!(layers.len(), 1);
    let fields = layers[0].fields().unwrap();
    assert_eq!(
        fields.get("name").and_then(serde_json::Value::as_str),
        Some("layer-witness")
    );
    assert!(fields
        .get("per_viewport_settings")
        .is_none_or(|value| value.as_array().is_some_and(Vec::is_empty)));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("layer per-viewport userdata")));
    assert_valid(&result);
}

#[test]
fn complete_decode_admits_nonempty_obsolete_mapping_channels() {
    let archive = ArchiveVersion::V8;
    let rendering = obsolete_mapping_rendering(archive, 1);
    let layer = layer_record_with_rendering_and_extensions(archive, &rendering, &[0]);
    let result = decode(document(archive, layer));

    let layers = &result.ir().native.namespace_any("rhino").unwrap().arenas()["layers"];
    assert_eq!(layers.len(), 1);
    assert!(!result.report().losses.iter().any(|loss| {
        loss.message
            .contains("rendering material mapping array is not empty")
    }));
    assert_valid(&result);
}

#[test]
fn complete_decode_keeps_nil_layer_uuid_absent_and_source_record() {
    let archive = ArchiveVersion::V8;
    let layer = layer_record_with_id(archive, [0; 16]);
    let result = decode(document(archive, layer.clone()));
    let layers = &result.ir().native.namespace_any("rhino").unwrap().arenas()["layers"];
    assert_eq!(layers.len(), 1);
    assert!(layers[0]
        .id()
        .starts_with("rhino:presentation:layer#index-7-offset-"));
    let fields = layers[0].fields().unwrap();
    assert!(fields
        .get("source_uuid")
        .is_some_and(serde_json::Value::is_null));
    assert!(result
        .source_fidelity()
        .retained_records()
        .iter()
        .any(|(_, record)| record.data() == Some(layer.as_slice())));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("duplicate layer UUID")));
    assert_valid(&result);
}

#[test]
fn complete_decode_admits_unset_and_future_embedded_linetype_tags() {
    let archive = ArchiveVersion::V8;
    let rendering = crate::test_support::test_dump::crc_chunk(
        archive,
        0x4000_8000,
        &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    let linetype = embedded_linetype(archive, [u32::MAX, 7]);
    let extension = [vec![33], linetype, vec![0]].concat();
    let layer = layer_record_with_rendering_and_extensions(archive, &rendering, &extension);
    let result = decode(document(archive, layer.clone()));

    let layers = &result.ir().native.namespace_any("rhino").unwrap().arenas()["layers"];
    assert_eq!(layers.len(), 1);
    assert!(!result.report().losses.iter().any(|loss| {
        loss.message.contains("metadata record 0x20008050") && loss.message.contains("degraded")
    }));
    assert!(result
        .source_fidelity()
        .retained_records()
        .iter()
        .any(|(_, record)| record.data() == Some(layer.as_slice())));
    assert_valid(&result);
}

#[test]
fn complete_decode_retains_malformed_obsolete_mapping_child() {
    let archive = ArchiveVersion::V8;
    let rendering = obsolete_mapping_rendering(archive, 2);
    let layer = layer_record_with_rendering_and_extensions(archive, &rendering, &[0]);
    let result = decode(document(archive, layer.clone()));

    let layers = &result.ir().native.namespace_any("rhino").unwrap().arenas()["layers"];
    assert!(layers.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("metadata record 0x20008050") && loss.message.contains("rendering")
    }));
    let retained = result
        .source_fidelity()
        .retained_records()
        .iter()
        .find(|(id, record)| {
            id.as_str()
                .starts_with("rhino:opaque:record#10000011-20008050-")
                && record.data() == Some(layer.as_slice())
        });
    assert!(
        retained.is_some(),
        "malformed layer source was not retained"
    );
    assert_valid(&result);
}

#[test]
fn complete_decode_retains_negative_obsolete_mapping_minor() {
    let archive = ArchiveVersion::V8;
    let rendering = obsolete_mapping_rendering_with_version(archive, 1, -1);
    let layer = layer_record_with_rendering_and_extensions(archive, &rendering, &[0]);
    let result = decode(document(archive, layer.clone()));

    let layers = &result.ir().native.namespace_any("rhino").unwrap().arenas()["layers"];
    assert!(layers.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("metadata record 0x20008050")
            && loss.message.contains("rendering")
            && loss
                .message
                .contains("unsupported obsolete rendering mapping version")
    }),);
    assert!(result
        .source_fidelity()
        .retained_records()
        .iter()
        .any(|(_, record)| record.data() == Some(layer.as_slice())));
    assert_valid(&result);
}

#[test]
fn duplicate_layer_indexes_keep_each_source_summary_entry() {
    let archive = ArchiveVersion::V8;
    let first = layer_record(archive, &[0xde, 0xad]);
    let second = layer_record(archive, &[0xde, 0xad]);
    let properties = vec![crate::test_support::test_dump::short_chunk(
        archive,
        0xa000_0026,
        202_608_010,
    )];
    let bytes = crate::test_support::test_dump::minimal_document(
        "80",
        &[
            crate::test_support::test_dump::table(archive, 0x1000_0014, &properties),
            crate::test_support::test_dump::table(archive, 0x1000_0015, &[]),
            crate::test_support::test_dump::table(archive, 0x1000_0011, &[first, second]),
            crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
        ],
    );
    let result = decode(bytes);
    let attributes = &result.ir().source.as_ref().unwrap().attributes;
    let layer_entries = attributes
        .iter()
        .filter(|(key, _)| key.as_str().starts_with("layer.7."))
        .collect::<Vec<_>>();
    assert_eq!(layer_entries.len(), 10);
    assert_eq!(
        layer_entries
            .iter()
            .filter(|(key, _)| {
                key.as_str()
                    .rsplit_once('.')
                    .is_some_and(|(_, tail)| tail == "index")
            })
            .count(),
        2
    );
    assert!(layer_entries.iter().all(|(key, _)| {
        key.as_str().contains("record-000000-offset-")
            || key.as_str().contains("record-000001-offset-")
    }));
    assert_valid(&result);
}
