// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use cadmpeg_test_support::wire;

use crate::loss::Diagnostics;
use cadmpeg_ir::report::Severity;

use crate::chunks::ArchiveVersion;
use crate::objects::{AttributeState, ObjectRecord, IDEF_OBJECT_MODE};
use crate::settings;
use crate::test_support::test_dump::{
    anonymous_chunk, class_userdata_v1_with_direct_payload, class_userdata_v2_with_direct_payload,
    crc_chunk, descriptor, fixed_attributes, long_chunk, mesh_parameters, minimal_document,
    object_record, object_record_with_attribute_userdata, object_record_with_payload,
    object_record_without_end, point_payload, set_test_units, short_chunk, table,
    tagged_attributes, utf16_bytes, uuid_bytes, POINT_CLASS,
};
use crate::wire::Uuid;

fn parse_attributes(
    bytes: &[u8],
    body_range: std::ops::Range<usize>,
    source_range: std::ops::Range<usize>,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    warnings: &mut Diagnostics,
) -> Result<crate::objects::ObjectAttributes, crate::chunks::FramingError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("build the decode context");
    crate::objects::parse_attributes(
        &ctx,
        bytes,
        body_range,
        source_range,
        archive,
        writer_version,
        warnings,
    )
}

fn parse_whole(
    bytes: &[u8],
    archive: ArchiveVersion,
    writer_version: Option<i64>,
) -> Result<crate::objects::ObjectAttributes, crate::chunks::FramingError> {
    parse_attributes(
        bytes,
        0..bytes.len(),
        0..bytes.len(),
        archive,
        writer_version,
        &mut Diagnostics::new(),
    )
}

#[test]
fn legacy_v5_fixed_attributes_follow_writer_cutoff() {
    let bytes = fixed_attributes(1, 0, Some(true));
    let parsed = parse_whole(&bytes, ArchiveVersion::V5, Some(200_712_189))
        .expect("pre-cutoff V5 writer uses the fixed attributes reader");
    assert_eq!(parsed.version, (1, 1));
    assert_eq!(parsed.name, "name");

    let error = parse_whole(&bytes, ArchiveVersion::V5, Some(200_712_190))
        .expect_err("the cutoff selects the tagged V5 reader");
    assert!(matches!(
        error,
        crate::chunks::FramingError::Unsupported { .. }
    ));
}

#[test]
fn object_attribute_booleans_use_writer_version_strictness() {
    let bytes = tagged_attributes(&[(11, vec![2])], 0);
    let legacy = parse_whole(&bytes, ArchiveVersion::V8, Some(201_708_239))
        .expect("legacy Boolean remains permissive");
    assert!(legacy.visible);

    for writer_version in [201_708_240_i64, 2_348_836_140_i64] {
        let error = parse_whole(&bytes, ArchiveVersion::V8, Some(writer_version))
            .expect_err("modern Boolean must be canonical");
        assert!(matches!(
            error,
            crate::chunks::FramingError::Structural { .. }
        ));
    }
}

#[test]
pub(crate) fn identity_resolution_defers_material_and_parent_colors() {
    let layer = settings::LayerRecord {
        source: settings::SourceRange { range: 0..1 },
        index: -1,
        iges_level: Some(0),
        render_material_index: -1,
        color: [10, 20, 30, 255],
        name: "Layer".to_string(),
        description: None,
        visible: true,
        locked: false,
        id: Some(Uuid::from_wire([1; 16])),
        hierarchy: None,
        linetype_index: None,
        plot: None,
        display_material_id: None,
        no_clipping_planes: None,
        visible_in_new_details: None,
        rendering: None,
        extension_items: Vec::new(),
        embedded_linetype: None,
        embedded_section_style: None,
        per_viewport_settings: Vec::new(),
    };
    let mut duplicate_layer = layer.clone();
    duplicate_layer.name = "Later layer".to_string();
    duplicate_layer.color = [90, 80, 70, 255];
    let mut metadata = settings::DocumentMetadata::default();
    metadata.layers.extend([layer, duplicate_layer]);
    let mut attributes = parse_attributes(
        &fixed_attributes(1, 0, None),
        0..fixed_attributes(1, 0, None).len(),
        0..fixed_attributes(1, 0, None).len(),
        ArchiveVersion::V4,
        None,
        &mut Diagnostics::new(),
    )
    .expect("required invariant");
    attributes.layer_index = -1;
    attributes.color_source = crate::objects::ColorSource::Material;
    let material = vec![ObjectRecord::Framed(Box::new(descriptor(
        attributes.clone(),
        10,
    )))];
    let mut warnings = Diagnostics::new();
    let material = crate::objects::resolve_identities(material, &metadata, &mut warnings)
        .expect("resolve identities");
    assert_eq!(
        material[0]
            .identity()
            .expect("required invariant")
            .effective_color,
        None
    );
    assert_eq!(
        material[0]
            .identity()
            .expect("required invariant")
            .layer
            .as_ref()
            .map(|layer| layer.name.as_str()),
        Some("Layer")
    );
    assert!(warnings.iter().any(|warning| {
        warning.code == Some(crate::loss::RhinoLossCode::DuplicateRecordResolved)
            && warning.contains("repeated layer index -1")
    }));

    attributes.color_source = crate::objects::ColorSource::Parent;
    attributes.object_mode = 0xf3;
    let parent = vec![ObjectRecord::Framed(Box::new(descriptor(attributes, 20)))];
    let parent = crate::objects::resolve_identities(parent, &metadata, &mut warnings)
        .expect("resolve identities");
    assert_eq!(
        parent[0]
            .identity()
            .expect("required invariant")
            .effective_color,
        None
    );
    assert_eq!(
        parent[0]
            .identity()
            .expect("required invariant")
            .object_mode
            & 0x0f,
        IDEF_OBJECT_MODE
    );
}

#[test]
fn identity_resolution_keys_nil_and_duplicate_uuids_by_record() {
    let bytes = fixed_attributes(1, 0, None);
    let attributes = parse_whole(&bytes, ArchiveVersion::V4, None).expect("required invariant");
    let mut duplicate = attributes.clone();
    duplicate.object_id = Uuid::from_wire([1; 16]);
    let mut duplicate_again = duplicate.clone();
    duplicate_again.object_id = duplicate.object_id;
    let mut objects = vec![
        ObjectRecord::Framed(Box::new(descriptor(attributes, 10))),
        ObjectRecord::Framed(Box::new(descriptor(duplicate, 20))),
        ObjectRecord::Framed(Box::new(descriptor(duplicate_again, 30))),
    ];
    let ObjectRecord::Framed(object) = &mut objects[0] else {
        panic!("test object is framed");
    };
    object.class_uuid = Uuid::from_wire([9; 16]);
    let mut warnings = Diagnostics::new();
    let objects = crate::objects::resolve_identities(
        objects,
        &settings::DocumentMetadata::default(),
        &mut warnings,
    )
    .expect("resolve identities");
    let identity = |index: usize| objects[index].identity().expect("framed object");
    assert_eq!(identity(0).key, "record-000000-offset-10");
    assert_eq!(identity(1).key, identity(1).object_id.to_string());
    assert_eq!(identity(2).key, "record-000002-offset-30");
    assert_eq!(
        identity(2).record_id().as_str(),
        "rhino:object:record#000002"
    );
    assert_eq!(
        warnings
            .iter()
            .filter(|warning| !warning.message.contains("references missing layer index"))
            .map(|warning| (warning.code, warning.message.as_str()))
            .collect::<Vec<_>>(),
        [(
            Some(crate::loss::RhinoLossCode::DuplicateRecordResolved),
            format!(
                "object rhino:object:record#000002: duplicate object UUID {}",
                Uuid::from_wire([1; 16])
            )
            .as_str()
        )],
        "a nil UUID is not a finding"
    );
    assert_eq!(
        objects[0]
            .identity()
            .expect("required invariant")
            .class_uuid,
        Uuid::from_wire([9; 16])
    );
}

#[test]
pub(crate) fn attribute_userdata_recovers_after_malformed_bounded_record() {
    let mut malformed = long_chunk(ArchiveVersion::V4, 0x0002_7ffd, &[0x10]);
    let mut valid_body = vec![0x10];
    valid_body.extend(uuid_bytes());
    valid_body.extend(uuid_bytes());
    valid_body.extend(1_i32.to_le_bytes());
    valid_body.extend([0; 128]);
    valid_body.extend(crc_chunk(ArchiveVersion::V4, 0x4000_8000, &[9, 8, 7]));
    valid_body.extend(short_chunk(ArchiveVersion::V4, 0x8002_7fff, 0));
    let valid = long_chunk(ArchiveVersion::V4, 0x0002_7ffd, &valid_body);
    malformed.extend(valid);
    let mut warnings = Diagnostics::new();
    let descriptors = crate::objects::parse_attribute_userdata(
        &malformed,
        0..malformed.len(),
        ArchiveVersion::V4,
        &mut warnings,
    )
    .expect("valid userdata descriptor remains after malformed child");
    assert_eq!(descriptors.len(), 1);
    assert!(descriptors[0].known().is_some());
    assert!(descriptors[0].known().unwrap().range.start > 0);
    assert!(!warnings.is_empty());
}

fn scan_point_with_attribute_userdata(
    version: &str,
    archive: ArchiveVersion,
    userdata: &[u8],
) -> Result<crate::container::Scan<'static>, cadmpeg_core::CodecError> {
    let attributes = if archive == ArchiveVersion::V4 {
        fixed_attributes(8, 0, Some(true))
    } else {
        tagged_attributes(&[], 0)
    };
    let object =
        object_record_with_attribute_userdata(archive, 1, POINT_CLASS, &[], &attributes, userdata);
    let bytes = minimal_document(
        version,
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[object]),
        ],
    );
    crate::container::scan_owned(bytes)
}

#[track_caller]
fn assert_mesh_parameters<'a>(
    object: &'a crate::objects::ObjectDescriptor,
    class: Uuid,
    expectation: &str,
) -> &'a settings::MeshParameters {
    assert_eq!(object.attributes_userdata.len(), 1);
    assert_eq!(
        object.attributes_userdata[0]
            .known()
            .map(|value| value.class_uuid),
        Some(class)
    );
    let mesh = object
        .attributes
        .parsed()
        .and_then(|attributes| attributes.custom_render_mesh.as_ref())
        .expect(expectation);
    assert_eq!(mesh.version, (1, 5));
    assert!(!mesh.generation.compute_curvature);
    assert_eq!(mesh.custom_settings, Some(true));
    assert_eq!(mesh.obsolete_weld, -17);
    assert_eq!(mesh.tolerance, crate::test_support::finite(0.125));
    assert_eq!(
        mesh.subd.as_ref().map(|value| value.display_density),
        Some(5)
    );
    assert_eq!(mesh.subd.as_ref().map(|value| value.mesh_location), Some(2));
    mesh
}

#[track_caller]
fn assert_mesh_userdata_dropped(scan: &crate::container::Scan<'_>, family: &str) {
    let object = scan.objects[0].framed().expect("test object is framed");
    assert!(object.attributes.parsed().is_some());
    assert!(object
        .attributes
        .parsed()
        .expect("object attributes")
        .custom_render_mesh
        .is_none());
    assert!(object
        .checksum_warnings
        .iter()
        .any(|warning| warning.contains(family) && warning.contains("dropped")));
}

#[test]
fn obsolete_custom_mesh_userdata_transfers_to_object_attributes() {
    for (version, archive) in [("40", ArchiveVersion::V4), ("50", ArchiveVersion::V5)] {
        let mut userdata_body = 37_i32.to_le_bytes().to_vec();
        userdata_body.push(1);
        userdata_body.extend(mesh_parameters(archive));
        userdata_body.extend([0xde, 0xad]);
        let userdata = if archive == ArchiveVersion::V4 {
            class_userdata_v1_with_direct_payload(
                archive,
                crate::objects::OBSOLETE_CUSTOM_MESH_USERDATA.to_wire(),
                &userdata_body,
            )
        } else {
            class_userdata_v2_with_direct_payload(
                archive,
                crate::objects::OBSOLETE_CUSTOM_MESH_USERDATA.to_wire(),
                [0; 16],
                50,
                2_348_836_140_u32,
                &userdata_body,
            )
        };
        let scan = scan_point_with_attribute_userdata(version, archive, &userdata)
            .expect("custom mesh object record");
        let object = scan.objects[0].framed().expect("test object is framed");
        let mesh = assert_mesh_parameters(
            object,
            crate::objects::OBSOLETE_CUSTOM_MESH_USERDATA,
            "converted custom mesh settings",
        );
        assert!(mesh.generation.simple_planes);
        assert_eq!(mesh.custom_settings_enabled, Some(true));
        assert!(object.checksum_warnings.iter().all(|warning| {
            !warning.contains("obsolete custom mesh userdata") || !warning.contains("dropped")
        }));
    }
}

#[test]
fn per_object_mesh_userdata_transfers_nested_parameters_to_object_attributes() {
    for (version, archive, archive_version) in [
        ("4", ArchiveVersion::V4, 4),
        ("50", ArchiveVersion::V5, 50),
        ("60", ArchiveVersion::V6, 60),
    ] {
        let inner = crate::test_support::test_dump::mesh_parameters_crc_chunk(archive);
        let mut outer_body = 1_i32.to_le_bytes().to_vec();
        outer_body.extend(0_i32.to_le_bytes());
        let inner_start = outer_body.len();
        outer_body.extend(&inner);
        let inner_end = outer_body.len();
        outer_body.extend([0xde, 0xad]);
        let userdata_body = crate::test_support::test_dump::crc_chunk_excluding(
            archive,
            0x4000_8000,
            &outer_body,
            std::slice::from_ref(&(inner_start..inner_end)),
        );
        let userdata = class_userdata_v2_with_direct_payload(
            archive,
            crate::objects::PER_OBJECT_MESH_PARAMETERS_USERDATA.to_wire(),
            [0; 16],
            archive_version,
            0,
            &userdata_body,
        );
        let scan = scan_point_with_attribute_userdata(version, archive, &userdata)
            .expect("per-object mesh record");
        let object = scan.objects[0].framed().expect("test object is framed");
        let mesh = assert_mesh_parameters(
            object,
            crate::objects::PER_OBJECT_MESH_PARAMETERS_USERDATA,
            "nested custom mesh settings",
        );
        assert_eq!(mesh.custom_settings_enabled, Some(false));
        assert!(
            object.checksum_warnings.iter().all(|warning| {
                !warning.contains("per-object mesh userdata")
                    && !warning.contains("SubD display parameters")
            }),
            "{:?}",
            object.checksum_warnings
        );
        if archive != ArchiveVersion::V4 {
            assert!(
                object.checksum_warnings.is_empty(),
                "{:?}",
                object.checksum_warnings
            );
        }
    }
}

#[test]
fn malformed_per_object_mesh_userdata_keeps_object_attributes() {
    let archive = ArchiveVersion::V5;
    let malformed_outer = anonymous_chunk(archive, 0, &short_chunk(archive, 0x4000_8000, 0));
    let userdata = class_userdata_v2_with_direct_payload(
        archive,
        crate::objects::PER_OBJECT_MESH_PARAMETERS_USERDATA.to_wire(),
        [0; 16],
        50,
        0,
        &malformed_outer,
    );
    let scan = scan_point_with_attribute_userdata("50", archive, &userdata)
        .expect("malformed per-object mesh record");
    assert_mesh_userdata_dropped(&scan, "per-object mesh userdata");
}

#[test]
fn user_string_list_reads_ordered_entries_and_bounded_suffixes() {
    let archive = ArchiveVersion::V5;
    let mut first = utf16_bytes("CaseKey");
    first.extend(utf16_bytes("first"));
    let mut second = utf16_bytes("casekey");
    second.extend(utf16_bytes("second"));
    let mut list_body = 2_i32.to_le_bytes().to_vec();
    list_body.extend(anonymous_chunk(archive, 7, &first));
    let mut second_entry = anonymous_chunk(archive, 9, &second);
    second_entry.extend([0xaa, 0xbb]);
    list_body.extend(second_entry);
    let mut payload = anonymous_chunk(archive, 3, &list_body);
    payload.extend([0xde, 0xad]);

    let mut warnings = crate::loss::Diagnostics::new();
    let values = crate::objects::parse_user_string_list(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &payload,
        0..payload.len(),
        archive,
        &mut warnings,
    )
    .expect("user-string list");
    assert_eq!(
        values,
        [
            ("CaseKey".to_string(), "first".to_string()),
            ("casekey".to_string(), "second".to_string())
        ]
    );
    assert!(warnings
        .iter()
        .any(|warning| { warning.code == Some(crate::loss::RhinoLossCode::IntegrityFailure) }));
}

#[test]
fn user_string_list_checks_entry_and_outer_anonymous_checksums() {
    let archive = ArchiveVersion::V5;
    let mut entry_body = utf16_bytes("k");
    entry_body.extend(utf16_bytes("v"));
    let mut entry = anonymous_chunk(archive, 0, &entry_body);
    let mut list_body = 1_i32.to_le_bytes().to_vec();
    let entry_start = list_body.len() + 8;
    list_body.extend(&entry);
    let entry_end = list_body.len() + 8;
    let valid_payload = crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x4000_8000,
        &[
            1_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
            &list_body,
        ]
        .concat(),
        std::slice::from_ref(&(entry_start..entry_end)),
    );
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut warnings = crate::loss::Diagnostics::new();
    let values = crate::objects::parse_user_string_list(
        &ctx,
        &valid_payload,
        0..valid_payload.len(),
        archive,
        &mut warnings,
    )
    .expect("valid user-string list");
    assert_eq!(values, [("k".to_string(), "v".to_string())]);
    assert!(warnings.is_empty(), "{warnings:?}");

    let entry_crc = entry.len() - 1;
    entry[entry_crc] ^= 1;
    let mut bad_entry_list = 1_i32.to_le_bytes().to_vec();
    bad_entry_list.extend(&entry);
    let bad_entry_payload = crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x4000_8000,
        &[
            1_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
            &bad_entry_list,
        ]
        .concat(),
        std::slice::from_ref(&(entry_start..entry_end)),
    );
    let mut warnings = crate::loss::Diagnostics::new();
    crate::objects::parse_user_string_list(
        &ctx,
        &bad_entry_payload,
        0..bad_entry_payload.len(),
        archive,
        &mut warnings,
    )
    .expect("bad entry CRC still parses");
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure))
            .count(),
        1
    );

    let mut bad_outer_payload = valid_payload;
    let last = bad_outer_payload.len() - 1;
    bad_outer_payload[last] ^= 1;
    let mut warnings = crate::loss::Diagnostics::new();
    crate::objects::parse_user_string_list(
        &ctx,
        &bad_outer_payload,
        0..bad_outer_payload.len(),
        archive,
        &mut warnings,
    )
    .expect("bad outer CRC still parses");
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure))
            .count(),
        1
    );
}

#[test]
pub(crate) fn malformed_bounded_object_is_retained_and_later_point_decodes() {
    let archive = ArchiveVersion::V5;
    for malformed in [object_record_without_end(archive, 1, [0; 16]), {
        let mut bytes = object_record(archive, 1, [0; 16]);
        bytes[12..16].copy_from_slice(&0x82a0_0072_u32.to_le_bytes());
        bytes
    }] {
        let point =
            object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0]));
        let bytes = minimal_document(
            "50",
            &[
                table(archive, 0x1000_0014, &[]),
                table(archive, 0x1000_0015, &[]),
                table(archive, 0x1000_0013, &[malformed, point]),
            ],
        );
        let mut scan = crate::container::scan_owned(bytes).expect("bounded object recovery");
        assert!(scan.objects[0].is_degraded());
        set_test_units(&mut scan, 1.0);
        let result = crate::decode::decode_for_test(&scan);
        assert_eq!(
            result
                .ir()
                .native_unknowns("rhino")
                .expect("required invariant")
                .iter()
                .filter(|record| record.id.as_str().starts_with("rhino:object:record#"))
                .count(),
            2
        );
        assert_eq!(result.ir().geometry.points.len(), 1);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.severity == Severity::Error));
    }
}

#[test]
fn object_warning_lists_do_not_inherit_global_warnings() {
    let archive = ArchiveVersion::V5;
    let first = object_record(archive, 1, [0; 16]);
    let mut second = object_record(archive, 2, [1; 16]);
    let last = second.len() - 1;
    second[last] ^= 1;
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[first, second]),
        ],
    );
    let scan = crate::container::scan_owned(bytes).expect("required invariant");
    assert!(scan.objects[0]
        .framed()
        .expect("test object is framed")
        .checksum_warnings
        .is_empty());
    assert!(scan.objects[1]
        .framed()
        .expect("test object is framed")
        .checksum_warnings
        .is_empty());
    assert_eq!(
        scan.warnings
            .iter()
            .filter(|warning| warning.contains("CRC mismatch"))
            .count(),
        1
    );
}

#[test]
fn geometry_decode_does_not_clear_attribute_degradation() {
    let archive = ArchiveVersion::V5;
    let object = object_record(archive, 1, [0; 16]);
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[object]),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("required invariant");
    let ObjectRecord::Framed(object) = &mut scan.objects[0] else {
        panic!("test object is framed");
    };
    object.attributes = AttributeState::Degraded;
    crate::decode::with_expand(&scan, |expand| {
        let mut context = crate::decode::DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            expand,
        )
        .expect("test transaction");
        assert!(context.mark_decoded(0));
        let result =
            crate::decode::seal_for_test(context.commit().expect("test decode commit"), false);
        assert!(result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::RhinoLossCode::ObjectAttributesDegraded.kind()
        }));
    });
}

#[test]
fn report_attributes_aggregated_class_losses_to_first_object_record() {
    let archive = ArchiveVersion::V5;
    let class_uuid = [7; 16];
    let object = object_record(archive, 1, class_uuid);
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[object]),
        ],
    );
    let scan = crate::container::scan_owned(bytes).expect("required invariant");
    let offset = cadmpeg_core::decode::u64_from_index(scan.objects[0].range().start);
    let class = scan.objects[0].class_uuid().unwrap().to_string();
    let result = crate::decode::decode_for_test(&scan);

    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Geometry
                && loss.provenance.is_some()
        })
        .and_then(|loss| loss.provenance.as_ref())
        .expect("retained geometry loss has provenance");
    let expected_tag = format!("OBJECT_RECORD/class={class}/type=0x00000001");
    assert_eq!(wire::field::<String>(&loss, "format"), "rhino");
    assert_eq!(
        wire::field_or_default::<Option<String>>(&loss, "stream").as_deref(),
        None
    );
    assert_eq!(loss.offset, offset);
    assert_eq!(loss.tag.as_deref(), Some(expected_tag.as_str()));
    assert!(!result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code != crate::loss::RhinoLossCode::IntegrityFailure.kind())
        .any(|loss| { loss.message.contains("OBJECT_RECORD") || loss.message.contains("offset") }));
}

#[test]
fn an_object_record_with_a_null_class_wrapper_is_an_empty_object() {
    let archive = ArchiveVersion::V8;
    let null_wrapper = long_chunk(
        archive,
        0x0002_7ffa,
        &crc_chunk(archive, 0x0002_fffb, &[0; 16]),
    );
    let mut body = short_chunk(archive, 0x8200_0071, 1);
    body.extend(null_wrapper);
    body.extend(short_chunk(archive, 0x8200_007f, 0));
    let bytes = crc_chunk(archive, 0x2000_8070, &body);
    let chunk = crate::chunks::chunk_at(&bytes, 0, bytes.len(), archive, false).expect("record");
    let record = crate::records::Record::long(chunk.typecode, chunk.range(), chunk.body());

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("build the decode context");
    let parsed = crate::objects::parse_object_record(
        &ctx,
        &bytes,
        &record,
        archive,
        None,
        &mut Diagnostics::new(),
    )
    .expect("null object");
    let object = parsed.framed().expect("framed null object");
    assert!(object.class_data_range.is_empty());
}

#[test]
fn material_color_source_resolves_unique_material_and_reports_ambiguous_or_missing() {
    let layer = settings::LayerRecord {
        source: crate::settings::SourceRange { range: 0..10 },
        index: 3,
        iges_level: None,
        render_material_index: 10,
        color: [1, 2, 3, 255],
        name: "Layer 3".to_string(),
        description: None,
        visible: true,
        locked: false,
        id: None,
        hierarchy: None,
        linetype_index: None,
        plot: None,
        display_material_id: None,
        no_clipping_planes: None,
        visible_in_new_details: None,
        rendering: None,
        extension_items: Vec::new(),
        embedded_linetype: None,
        embedded_section_style: None,
        per_viewport_settings: Vec::new(),
    };
    let mut metadata = settings::DocumentMetadata::default();
    metadata.layers.push(layer);

    let mut materials = std::collections::HashMap::new();
    materials.insert(10, Some([200, 100, 50, 255]));
    materials.insert(20, Some([10, 20, 30, 255]));
    materials.insert(30, None); // ambiguous duplicate material index

    let base_attrs = parse_attributes(
        &fixed_attributes(1, 0, None),
        0..fixed_attributes(1, 0, None).len(),
        0..fixed_attributes(1, 0, None).len(),
        ArchiveVersion::V4,
        None,
        &mut Diagnostics::new(),
    )
    .expect("attributes");

    // 1. material_from_layer (0) -> layer.render_material_index (10)
    let mut from_layer = base_attrs.clone();
    from_layer.layer_index = 3;
    from_layer.color_source = crate::objects::ColorSource::Material;
    from_layer.material_source = 0;
    from_layer.material_index = 20;

    // 2. material_from_object (1) -> object.material_index (20)
    let mut from_object = from_layer.clone();
    from_object.material_source = 1;

    // 3. material_from_parent (3) on standalone object -> falls back to layer (10)
    let mut from_parent_standalone = from_layer.clone();
    from_parent_standalone.material_source = 3;

    // 4. material_from_parent (3) on definition member -> unresolved outside placement
    let mut from_parent_idef = from_parent_standalone.clone();
    from_parent_idef.object_mode = 0xf3;

    // 5. ambiguous duplicate material index (30) -> unresolved + duplicate loss
    let mut ambiguous = from_object.clone();
    ambiguous.material_index = 30;

    // 6. missing material index (99) -> unresolved warning
    let mut missing = from_object.clone();
    missing.material_index = 99;

    let objects = vec![
        ObjectRecord::Framed(Box::new(descriptor(from_layer, 10))),
        ObjectRecord::Framed(Box::new(descriptor(from_object, 20))),
        ObjectRecord::Framed(Box::new(descriptor(from_parent_standalone, 30))),
        ObjectRecord::Framed(Box::new(descriptor(from_parent_idef, 40))),
        ObjectRecord::Framed(Box::new(descriptor(ambiguous, 50))),
        ObjectRecord::Framed(Box::new(descriptor(missing, 60))),
    ];
    let mut warnings = Diagnostics::new();
    let resolved = crate::objects::resolve_identities_with_materials(
        objects,
        &metadata,
        &materials,
        &mut warnings,
    )
    .expect("resolve identities with materials");
    let color_of = |i: usize| resolved[i].identity().expect("framed").effective_color;
    assert_eq!(color_of(0), Some([200, 100, 50, 255]));
    assert_eq!(color_of(1), Some([10, 20, 30, 255]));
    assert_eq!(color_of(2), Some([200, 100, 50, 255]));
    assert_eq!(color_of(3), None);
    assert_eq!(color_of(4), None);
    assert_eq!(color_of(5), None);
    assert!(warnings.iter().any(|warning| {
        warning.code == Some(crate::loss::RhinoLossCode::DuplicateRecordResolved)
            && warning.contains("ambiguous material index")
    }));
}

#[test]
fn unknown_v2_attribute_tag_warns_about_skipped_bytes() {
    let mut bytes = vec![0x20];
    bytes.extend([0_u8; 16]);
    bytes.extend(0_i32.to_le_bytes());
    bytes.push(200);
    bytes.extend([1, 2, 3, 4]);
    let mut warnings = Diagnostics::new();
    let _attrs = parse_attributes(
        &bytes,
        0..bytes.len(),
        0..bytes.len(),
        ArchiveVersion::V5,
        None,
        &mut warnings,
    )
    .expect("unknown attribute tag stops parsing gracefully");
    assert!(
        !warnings.is_empty(),
        "expected warning when unknown V2 attribute tag skips trailing bytes"
    );
}

#[test]
fn malformed_class_userdata_keeps_class_wrapper() {
    let archive = ArchiveVersion::V5;
    let point_bytes = point_payload([1.0, 2.0, 3.0]);
    let mut body = crc_chunk(archive, 0x0002_fffb, &POINT_CLASS);
    body.extend(crc_chunk(archive, 0x0002_fffc, &point_bytes));
    // malformed CLASS_USERDATA chunk (version 2 with truncated body)
    body.extend(long_chunk(archive, 0x0002_7ffd, &[0x20, 0x01]));
    body.extend(short_chunk(archive, 0x8002_7fff, 0));
    let wrapper = long_chunk(archive, 0x0002_7ffa, &body);
    let mut warnings = Diagnostics::new();
    let (class, userdata) = crate::class_wrapper::parse_class_wrapper_with_userdata(
        &wrapper,
        0..wrapper.len(),
        archive,
        &mut warnings,
    )
    .expect("malformed userdata must not drop valid class wrapper");
    assert_eq!(class.class_uuid, Uuid::from_wire(POINT_CLASS));
    assert!(userdata.is_empty());
    assert!(
        !warnings.is_empty(),
        "expected warning for dropped malformed class userdata"
    );
}

#[test]
fn active_space_is_normalized_across_v1_and_v2_attributes() {
    // V1 (archive V4) minor 6 writes active_space = 1, meaning page_space (canonical 2).
    let v1_bytes = fixed_attributes(6, 0, None);
    let v1_with_page = parse_whole(&v1_bytes, ArchiveVersion::V4, None).expect("v1 page");
    assert!(!v1_with_page.model_space);
    assert_eq!(v1_with_page.active_space, 2);

    // V1 (archive V4) minor 6 with wire byte 0 means model_space (canonical 1).
    let mut v1_model_bytes = v1_bytes.clone();
    let pos = v1_model_bytes.len() - 5;
    assert_eq!(v1_model_bytes[pos], 1);
    v1_model_bytes[pos] = 0;
    let v1_model = parse_whole(&v1_model_bytes, ArchiveVersion::V4, None).expect("v1 model");
    assert!(v1_model.model_space);
    assert_eq!(v1_model.active_space, 1);

    // V2 (archive V5) omitted tag 19 defaults to model_space (canonical 1).
    let v2_default = tagged_attributes(&[], 0);
    let v2_default_attrs = parse_whole(&v2_default, ArchiveVersion::V5, None).expect("v2 default");
    assert!(v2_default_attrs.model_space);
    assert_eq!(v2_default_attrs.active_space, 1);

    // V2 (archive V5) explicit tag 19 = 1 means model_space (canonical 1).
    let v2_model = tagged_attributes(&[(19, vec![1])], 0);
    let v2_model_attrs = parse_whole(&v2_model, ArchiveVersion::V5, None).expect("v2 model");
    assert!(v2_model_attrs.model_space);
    assert_eq!(v2_model_attrs.active_space, 1);

    // V2 (archive V5) explicit tag 19 = 2 means page_space (canonical 2).
    let v2_page = tagged_attributes(&[(19, vec![2])], 0);
    let v2_page_attrs = parse_whole(&v2_page, ArchiveVersion::V5, None).expect("v2 page");
    assert!(!v2_page_attrs.model_space);
    assert_eq!(v2_page_attrs.active_space, 2);
}

#[test]
fn object_identity_warning_names_stored_record_id() {
    let mut attrs =
        parse_whole(&fixed_attributes(1, 0, None), ArchiveVersion::V4, None).expect("attributes");
    attrs.object_id = Uuid::nil();
    attrs.layer_index = 99;
    let objects = vec![ObjectRecord::Framed(Box::new(descriptor(attrs, 10)))];
    let metadata = settings::DocumentMetadata::default();
    let mut warnings = Diagnostics::new();
    let _resolved =
        crate::objects::resolve_identities(objects, &metadata, &mut warnings).expect("resolved");
    assert!(
        warnings
            .messages()
            .any(|msg| msg.contains("rhino:object:record#000000")),
        "{warnings:?}"
    );
}
