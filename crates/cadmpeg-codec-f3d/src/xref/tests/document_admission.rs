// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;
use std::io::Cursor;

use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{
    f3d_without_brep, properties_payload, referencing_f3d_with_properties, XREF_ROLE,
};
use crate::F3dCodec;

fn single_type_metadata(
    type_guid: &str,
    version: u32,
    module: &str,
    class_tag: &str,
    entity: u64,
) -> crate::metastream::MetaStream {
    let entities = [entity];
    let ordinal = class_tag.parse::<usize>().unwrap() - 256;
    let mut types = vec![
        (
            "00000000-0000-0000-0000-000000000000",
            "",
            0,
            "Other",
            &[][..]
        );
        ordinal
    ];
    types.push((type_guid, "", version, module, entities.as_slice()));
    let bytes = crate::test_support::streams_fixture::design_metastream_with_records(
        &types,
        &[(entity, 0)],
    );
    crate::metastream::parse(&bytes, "Design/MetaStream.dat").unwrap()
}

fn placement_records(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Vec<super::super::IndexedRecord> {
    let index = crate::metastream::RecordIndex::new(bytes, meta).unwrap();
    super::super::typed_occurrence_placement_records(&index)
}

#[test]
fn fixture_placement_frames_require_registered_component_types() {
    #[derive(serde::Deserialize)]
    struct Case {
        label: String,
        type_guid: String,
        version: u32,
        module: String,
        class_tag: String,
        entity: u64,
        source_hex: cadmpeg_ir::native::bytes::NativeBytes,
        role: Option<String>,
        matrix: Option<[f64; 16]>,
    }
    let cases: Vec<Case> = serde_json::from_str(&crate::test_support::verification::text(
        "xref/original_records.json",
        include_str!("../../test_support/xref/original_records.json"),
    ))
    .unwrap();
    for case in cases {
        let meta = single_type_metadata(
            &case.type_guid,
            case.version,
            &case.module,
            &case.class_tag,
            case.entity,
        );
        let bytes = case.source_hex.as_ref();
        let records = placement_records(bytes, &meta);
        let placements = super::super::occurrence_placements(bytes, &records, None);
        let Some(role) = case.role else {
            assert!(records.is_empty(), "{}", case.label);
            assert!(placements.is_empty(), "{}", case.label);
            continue;
        };
        assert_eq!(placements.len(), 1, "{}", case.label);
        assert_eq!(placements[0].link_names, [role], "{}", case.label);
        assert_eq!(
            placements[0].transform.map(|rows| rows.concat()),
            case.matrix.map(|values| values.to_vec()),
            "{}",
            case.label
        );
    }
}

#[test]
fn placement_metadata_boundaries_ignore_header_bytes_in_a_rigid_transform() {
    let role = "cccccccc-dddd-eeee-ffff-000000000000";
    let translation = f64::from_le_bytes([3, 0, 0, 0, b'3', b'8', b'0', 0]);
    let matrix = [
        [1.0, 0.0, 0.0, translation],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let bytes = crate::test_support::legacy_occurrence_record(role, 10, Some(matrix));
    let meta = single_type_metadata(
        super::super::OCCURRENCE_PLACEMENT_TYPE_GUID,
        2,
        "Component",
        "380",
        10,
    );
    let records = placement_records(&bytes, &meta);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].end, bytes.len());
    let placements = super::super::occurrence_placements(&bytes, &records, None);
    assert_eq!(placements.len(), 1);
    assert_eq!(placements[0].transform, Some(matrix));
}

#[test]
fn a_legacy_placement_with_a_sheared_matrix_fails_under_its_role() {
    let role = "cccccccc-dddd-eeee-ffff-000000000000";
    let sheared = [
        [1.0, 0.5, 0.0, 3.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let bytes = crate::test_support::legacy_occurrence_record(role, 10, Some(sheared));
    let meta = single_type_metadata(
        super::super::OCCURRENCE_PLACEMENT_TYPE_GUID,
        2,
        "Component",
        "380",
        10,
    );
    let records = placement_records(&bytes, &meta);
    let (placements, failures) = super::super::occurrence_placements_with_failures(
        &bytes,
        &records,
        None,
        None::<&std::collections::HashSet<usize>>,
        None::<&std::collections::HashSet<u64>>,
    )
    .unwrap();
    assert!(placements.is_empty());
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].link_names, [role]);
}

#[test]
fn missing_metadata_does_not_infer_an_external_transform_from_record_shape() {
    use std::io::{Read, Write};
    let matrix = [
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let archive = super::document_with_modern_placement(XREF_ROLE, matrix);
    let mut source = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for ordinal in 0..source.len() {
        let mut entry = source.by_index(ordinal).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name.ends_with("/MetaStream.dat") {
            continue;
        }
        zip.start_file(
            name,
            cadmpeg_container::member_options(zip::CompressionMethod::Stored),
        )
        .unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &zip.finish().unwrap().into_inner(),
        &DecodeOptions::default(),
    )
    .unwrap();
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    assert_eq!(native.xref_references.len(), 1);
    assert_eq!(native.xref_references[0].transform, None);
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::XrefPlacementMetadataMissing.kind()
    }));
}

#[test]
fn assembly_root_without_brep_is_not_a_blocking_loss() {
    let archive = f3d_without_brep("assembly-design", "root.f3d", &[("comp.f3d", XREF_ROLE)]);
    let decoded = crate::test_support::native_fixture::decode_full(&archive);
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.severity < cadmpeg_ir::report::Severity::Error),
        "assembly document must not report blocking/error losses: {:?}",
        decoded.report().losses
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("assembly document")));
    assert!(decoded
        .report()
        .notes
        .iter()
        .any(|note| note.contains("comp.f3d") && note.contains(XREF_ROLE)));
    let native = cadmpeg_f3d_native::native::F3dNative::load_inner(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        decoded.ir().native.namespace_any("f3d").unwrap(),
    )
    .unwrap();
    assert_eq!(native.xref_designs.len(), 2);
    assert_eq!(native.xref_references.len(), 1);
    assert_eq!(native.xref_references[0].relative_path.as_str(), "comp.f3d");
    assert_eq!(native.xref_references[0].neutron_role.as_str(), XREF_ROLE);
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(
        source.attributes.get("docstruct_type").map(String::as_str),
        Some("assembly-design")
    );
}

#[test]
fn part_without_brep_keeps_blocking_losses() {
    let archive = f3d_without_brep("part-design", "part.f3d", &[]);
    let decoded = crate::test_support::native_fixture::decode_full(&archive);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.severity == cadmpeg_ir::report::Severity::Blocking));
}

#[test]
fn empty_model_maps_with_outgoing_references_are_an_assembly_without_docstruct() {
    let snapshot = crate::test_support::smbh_geometry_fixture::synthetic_wire_body_smbh();
    let archive = crate::test_support::body_map_fixture::f3d_with_empty_model_maps(
        &snapshot,
        &[("part.f3d", XREF_ROLE)],
    );
    let decoded = crate::test_support::native_fixture::decode_full(&archive);
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(!decoded.report().geometry_transferred());
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != crate::loss::F3dLossCode::BodylessDesignCarrier.kind()));
    assert_eq!(decoded.ir().model.occurrences.len(), 1);
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(
                |loss| loss.code == crate::loss::F3dLossCode::XrefPlacementIdentityAssumed.kind()
            )
            .count(),
        1
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::AssemblyComponentsExternal.kind()));
    assert!(decoded.report().losses.iter().all(|loss| loss.code
        != crate::loss::F3dLossCode::MissingGeometryStream.kind()
        && !loss.message.contains("not a decodable BinaryFile")));
    assert!(!decoded
        .ir()
        .source
        .as_ref()
        .unwrap()
        .attributes
        .contains_key("docstruct_type"));
}

/// One document at each decode depth.
fn decode_depths(archive: &[u8]) -> [EditableDecodeResult; 3] {
    use cadmpeg_core::decode::DecodeDepth;
    [
        DecodeDepth::Container,
        DecodeDepth::Geometry,
        DecodeDepth::Design,
    ]
    .map(|depth| {
        let options = DecodeOptions {
            demand: depth.into(),
            ..DecodeOptions::default()
        };
        EditableDecodeResult::from(
            F3dCodec
                .decode(&mut Cursor::new(archive), &options)
                .expect("a document type does not refuse the document"),
        )
    })
}

fn count(decoded: &EditableDecodeResult, code: &cadmpeg_ir::report::loss::LossKind) -> usize {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == *code)
        .count()
}

fn given_up_properties(decoded: &EditableDecodeResult) -> usize {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| {
            cadmpeg_ir::unknown::part::gives_up(&loss.code)
                && loss.message.contains("Properties.dat")
        })
        .count()
}

fn docstruct_attributes(
    decoded: &EditableDecodeResult,
) -> &std::collections::BTreeMap<cadmpeg_core::text::NonBlankString, String> {
    &decoded.ir().source.as_ref().unwrap().attributes
}

/// Spec §1.2: a non-empty payload is a JSON object whose `docstruct` member
/// states `type` as a string. An entry that breaks this states no kind of
/// document, so the missing geometry stays an error.
#[test]
fn an_unreadable_document_type_keeps_the_geometry_errors() {
    let mut short = properties_payload(br#"{"docstruct":{"type":"assembly-design"}}"#);
    short.pop();
    for properties in [
        short,
        Vec::new(),
        vec![0, 0, 0],
        properties_payload(br#"{"docstruct":{"type":"assembly-design""#),
        properties_payload(b"{\"docstruct\":{\"type\":\"\xff\"}}"),
        properties_payload(br#"["docstruct"]"#),
        properties_payload(br#"{"docstruct":null}"#),
        properties_payload(br#"{"docstruct":{"version":"1.0.0"}}"#),
        properties_payload(br#"{"docstruct":{"type":1}}"#),
    ] {
        for decoded in decode_depths(&referencing_f3d_with_properties(Some(&properties))) {
            for code in [
                F3dLossCode::GeometryNotTransferred,
                F3dLossCode::TopologyNotTransferred,
                F3dLossCode::MissingGeometryStream,
            ] {
                assert_eq!(count(&decoded, &code.kind()), 1, "{code:?} {properties:?}");
            }
            assert_eq!(count(&decoded, &F3dLossCode::DocumentTypeAssumed.kind()), 1);
            assert_eq!(
                count(&decoded, &F3dLossCode::AssemblyComponentsExternal.kind()),
                1
            );
            assert_eq!(given_up_properties(&decoded), 1, "{properties:?}");
            assert!(!docstruct_attributes(&decoded).contains_key("docstruct_type"));
        }
    }
}

/// Spec §1.2: a document without a `docstruct` declaration, without a B-rep
/// stream and with outgoing references is an assembly.
#[test]
fn an_unstated_document_type_is_an_assembly_without_a_geometry_error() {
    let empty_slot = 0_u32.to_le_bytes().to_vec();
    let undeclared = properties_payload(b"{}");
    for properties in [None, Some(empty_slot), Some(undeclared)] {
        for decoded in decode_depths(&referencing_f3d_with_properties(properties.as_deref())) {
            assert!(decoded
                .report()
                .losses
                .iter()
                .all(|loss| loss.severity < cadmpeg_ir::report::Severity::Error));
            assert_eq!(
                count(&decoded, &F3dLossCode::AssemblyComponentsExternal.kind()),
                1
            );
            assert_eq!(count(&decoded, &F3dLossCode::DocumentTypeAssumed.kind()), 0);
            assert_eq!(given_up_properties(&decoded), 0);
        }
    }
}

#[test]
fn an_unreadable_subtype_is_charged_and_keeps_the_document_type() {
    let properties = properties_payload(br#"{"docstruct":{"type":"assembly-design","subtype":7}}"#);
    for decoded in decode_depths(&referencing_f3d_with_properties(Some(&properties))) {
        let attributes = docstruct_attributes(&decoded);
        assert_eq!(
            attributes.get("docstruct_type").map(String::as_str),
            Some("assembly-design")
        );
        assert!(!attributes.contains_key("docstruct_subtype"));
        assert_eq!(given_up_properties(&decoded), 1);
        assert_eq!(
            count(&decoded, &F3dLossCode::GeometryNotTransferred.kind()),
            0
        );
    }
}
