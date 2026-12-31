use super::{
    annotation_settings, install, render_settings, render_userdata, CLASS_USERDATA, SETTINGS_TABLE,
};
use crate::chunks::{ArchiveVersion, TCODE_CLASS_END as CLASS_END};
use crate::class_wrapper::{ClassUserdata, UserdataDescriptor};
use crate::test_support::test_dump::{
    anonymous_chunk, crc_chunk, long_chunk, metadata_record, push_f64, push_i32, short_chunk,
    utf16_bytes,
};
use crate::wire::Uuid;
use crate::wire::ANONYMOUS;

fn metadata_scan() -> crate::container::Scan<'static> {
    let archive = ArchiveVersion::V5;
    let bytes = crate::test_support::test_dump::minimal_document(
        "50",
        &[
            crate::test_support::test_dump::table(archive, 0x1000_0014, &[]),
            crate::test_support::test_dump::table(archive, SETTINGS_TABLE, &[]),
            crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
        ],
    );
    crate::container::scan_owned(bytes).expect("complete metadata fixture")
}

fn revision() -> crate::settings::RevisionHistory {
    crate::settings::RevisionHistory {
        source: crate::settings::SourceRange { range: 0..0 },
        created_by: "creator".to_string(),
        created: crate::settings::UtcTime { fields: [0; 8] },
        last_edited_by: "editor".to_string(),
        last_edited: crate::settings::UtcTime { fields: [0; 8] },
        revision_count: 1,
    }
}

fn notes() -> crate::settings::Notes {
    crate::settings::Notes {
        source: crate::settings::SourceRange { range: 0..0 },
        html: false,
        text: "note".to_string(),
        visible: true,
        rectangle: [0; 4],
        locked: false,
    }
}

fn application() -> crate::settings::Application {
    crate::settings::Application {
        source: crate::settings::SourceRange { range: 0..0 },
        name: "app".to_string(),
        url: "url".to_string(),
        details: "details".to_string(),
    }
}

#[test]
fn document_metadata_projection_succeeds_under_service_profile() {
    let mut scan = metadata_scan();
    scan.metadata.properties.revision_history = Some(revision());
    scan.metadata.properties.notes = Some(notes());
    scan.metadata.properties.application = Some(application());
    scan.metadata
        .properties
        .previews
        .push(crate::settings::PreviewDescriptor {
            source: crate::settings::SourceRange { range: 0..0 },
            compressed: false,
        });
    scan.metadata
        .settings
        .unsupported
        .push(crate::settings::SettingDescriptor {
            typecode: 0x2000_803f,
            source: crate::settings::SourceRange { range: 0..0 },
        });
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        scan.data,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("root bytes admitted");
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    install(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
        &scan,
        &mut ir,
    )
    .expect("install the document metadata");
    let rhino = ir
        .native
        .namespace_any("rhino")
        .expect("native metadata namespace");
    for arena in [
        "revisions",
        "document_notes",
        "applications",
        "previews",
        "setting_records",
    ] {
        assert_eq!(rhino.arenas()[arena].len(), 1, "{arena}");
    }
}

fn push_color(bytes: &mut Vec<u8>, value: [u8; 4]) {
    bytes.extend(value);
}

fn modern_body(minor: i32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_i32(&mut bytes, 1);
    push_i32(&mut bytes, minor);
    bytes.push(1);
    push_i32(&mut bytes, 1234);
    push_i32(&mut bytes, 567);
    push_f64(&mut bytes, 144.5);
    push_i32(&mut bytes, 2);
    push_color(&mut bytes, [1, 2, 3, 4]);
    push_i32(&mut bytes, 2);
    push_color(&mut bytes, [5, 6, 7, 8]);
    push_color(&mut bytes, [9, 10, 11, 12]);
    bytes.extend(utf16_bytes("background.png"));
    bytes.extend([1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0]);
    for value in [3, 2, 2048, 1024] {
        push_i32(&mut bytes, value);
    }
    push_f64(&mut bytes, 1.25);
    if minor >= 1 {
        push_i32(&mut bytes, 2);
        push_f64(&mut bytes, 100.0);
        push_f64(&mut bytes, 64.0);
        push_f64(&mut bytes, 0.1);
        push_i32(&mut bytes, 10);
    }
    if minor >= 2 {
        push_i32(&mut bytes, 2);
        bytes.extend(utf16_bytes("specific-viewport"));
        bytes.extend(utf16_bytes("named-view"));
        bytes.extend(utf16_bytes("snapshot"));
    }
    if minor >= 3 {
        bytes.push(1);
    }
    bytes.extend([0xaa, 0xbb]);
    bytes
}

fn annotation_body(minor: u8) -> Vec<u8> {
    let mut bytes = vec![0x10 | minor];
    for value in [1.0, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5] {
        push_f64(&mut bytes, value);
    }
    push_i32(&mut bytes, 2);
    for value in [4, 1, 2, 3, 2, 6] {
        push_i32(&mut bytes, value);
    }
    bytes.extend(utf16_bytes("WitnessFace"));
    if minor >= 1 {
        push_f64(&mut bytes, 1.25);
        bytes.push(0);
    }
    if minor >= 2 {
        push_f64(&mut bytes, 2.5);
        bytes.push(0);
    }
    if minor >= 3 {
        bytes.extend([1, 0]);
    }
    if minor >= 4 {
        bytes.push(1);
        bytes.extend([0; 16]);
    }
    bytes.extend([0xde, 0xad]);
    bytes
}

#[test]
fn annotation_settings_refuse_nonfinite_scales() {
    for (minor, original) in [(0, 1.0_f64), (1, 1.25), (2, 2.5)] {
        let mut bytes = annotation_body(minor);
        let offset = bytes
            .windows(8)
            .position(|window| window == original.to_le_bytes())
            .expect("fixture contains the selected annotation scale");
        bytes[offset..offset + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(annotation_settings(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &bytes,
            0..bytes.len(),
            19,
            crate::settings::MillimeterScale::IDENTITY,
        )
        .is_err());
    }
}

#[test]
fn modern_render_settings_rejects_negative_minor() {
    let body = modern_body(-1);
    let bytes = crc_chunk(ArchiveVersion::V8, ANONYMOUS, &body);
    let error = render_settings(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        0..bytes.len(),
        0,
        ArchiveVersion::V8,
        crate::settings::MillimeterScale::IDENTITY,
    )
    .expect_err("negative modern minor");
    assert!(error
        .to_string()
        .contains("render-settings version is unsupported"));
}

#[test]
fn render_userdata_uses_shared_header_grammar_and_outer_suffix_boundaries() {
    let archive = ArchiveVersion::V8;
    let class_uuid = Uuid::from_wire((1_u8..=16).collect::<Vec<_>>().try_into().expect("UUID"));
    let item_uuid = Uuid::from_wire((17_u8..=32).collect::<Vec<_>>().try_into().expect("UUID"));
    let application_uuid =
        Uuid::from_wire((33_u8..=48).collect::<Vec<_>>().try_into().expect("UUID"));

    let mut header_body = class_uuid.to_wire().to_vec();
    header_body.extend(item_uuid.to_wire());
    header_body.extend(1_i32.to_le_bytes());
    for value in [1.0_f64; 16] {
        header_body.extend(value.to_le_bytes());
    }
    header_body.extend(application_uuid.to_wire());
    header_body.push(0);
    header_body.extend(60_i32.to_le_bytes());
    header_body.extend(202_400_i32.to_le_bytes());
    header_body.extend([0xde, 0xad]);
    let header = crc_chunk(archive, 0x0002_fff9, &header_body);
    let payload = anonymous_chunk(archive, 4, &[0x51, 0x52, 0xbe, 0xef]);
    let mut major_two_body = vec![0x2f];
    major_two_body.extend(header);
    major_two_body.extend(payload);
    major_two_body.extend([0xca, 0xfe]);
    let major_two = long_chunk(archive, CLASS_USERDATA, &major_two_body);

    let mut major_one_body = vec![0x10];
    major_one_body.extend(class_uuid.to_wire());
    major_one_body.extend(item_uuid.to_wire());
    major_one_body.extend(2_i32.to_le_bytes());
    major_one_body.extend([0_u8; 16 * 8]);
    major_one_body.extend(anonymous_chunk(archive, 0, &[0x61, 0x62]));
    let major_one = long_chunk(archive, CLASS_USERDATA, &major_one_body);

    let mut body = major_two;
    body.extend(long_chunk(archive, 0x4000_1234, &[0xaa, 0xbb]));
    body.extend(major_one);
    body.extend(short_chunk(archive, CLASS_END, 0));
    body.extend([0xfa, 0xce]);
    let (data, record) = metadata_record(0x2000_8136, body);
    let mut checksum_warnings = crate::loss::Diagnostics::new();
    let descriptor =
        render_userdata(&data, &record, archive, &mut checksum_warnings).expect("render userdata");
    assert!(checksum_warnings.is_empty());

    assert_eq!(descriptor.source, record.range);
    assert_eq!(descriptor.items.len(), 2);
    assert_eq!(descriptor.unknown_chunks.len(), 1);
    assert_eq!(descriptor.suffix, data.len() - 2..data.len());
    let modern = &descriptor.items[0];
    let UserdataDescriptor::Known(ClassUserdata {
        version,
        class_uuid: modern_class,
        item_uuid: modern_item,
        copy_count,
        application_uuid: modern_application,
        save_context,
        payload_range,
        ..
    }) = modern
    else {
        panic!("expected known userdata");
    };
    assert_eq!(*version, (2, 15));
    assert_eq!(*modern_class, class_uuid);
    assert_eq!(*modern_item, item_uuid);
    assert_eq!(*copy_count, 1);
    assert_eq!(*modern_application, Some(application_uuid));
    assert_eq!(
        save_context.map(|value| value.last_saved_as_goo),
        Some(false)
    );
    assert_eq!(save_context.map(|value| value.archive_version), Some(60));
    assert_eq!(
        save_context.map(|value| value.writer_version),
        Some(202_400)
    );
    assert!(!payload_range.is_empty());
    let legacy = &descriptor.items[1];
    let UserdataDescriptor::Known(ClassUserdata {
        version,
        copy_count,
        application_uuid,
        save_context,
        ..
    }) = legacy
    else {
        panic!("expected known userdata");
    };
    assert_eq!(*version, (1, 0));
    assert_eq!(*copy_count, 2);
    assert_eq!(*application_uuid, None);
    assert_eq!(save_context.map(|value| value.last_saved_as_goo), None);
    assert_eq!(save_context.map(|value| value.archive_version), None);
    assert_eq!(save_context.map(|value| value.writer_version), None);
}

#[test]
fn malformed_setting_record_charges_presentation_loss() {
    let archive = ArchiveVersion::V5;
    let bad_annotation = crc_chunk(archive, super::ANNOTATION_SETTINGS, &[0x10]);
    let bytes = crate::test_support::test_dump::minimal_document(
        "50",
        &[
            crate::test_support::test_dump::table(archive, 0x1000_0014, &[]),
            crate::test_support::test_dump::table(archive, SETTINGS_TABLE, &[bad_annotation]),
            crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("scan");
    crate::test_support::test_dump::set_test_units(&mut scan, 1.0);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let installed = install(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
        &scan,
        &mut ir,
    )
    .expect("install");
    assert!(
        !installed.losses.is_empty(),
        "expected coded loss for malformed setting record"
    );
}

#[test]
fn render_userdata_crc_mismatch_is_surfaced_by_install() {
    let archive = ArchiveVersion::V8;
    let class_uuid = Uuid::from_wire((1_u8..=16).collect::<Vec<_>>().try_into().expect("UUID"));
    let item_uuid = Uuid::from_wire((17_u8..=32).collect::<Vec<_>>().try_into().expect("UUID"));
    let mut header_body = class_uuid.to_wire().to_vec();
    header_body.extend(item_uuid.to_wire());
    header_body.extend(1_i32.to_le_bytes());
    for value in [1.0_f64; 16] {
        header_body.extend(value.to_le_bytes());
    }
    let mut header = crc_chunk(archive, 0x0002_fff9, &header_body);
    let last = header.len() - 1;
    header[last] ^= 1;
    let payload = anonymous_chunk(archive, 0, &[0x51, 0x52]);
    let mut item_body = vec![0x20];
    item_body.extend(header);
    item_body.extend(payload);
    let mut ru_body = long_chunk(archive, CLASS_USERDATA, &item_body);
    ru_body.extend(short_chunk(archive, CLASS_END, 0));
    let ru_record = crc_chunk(archive, super::RENDER_USERDATA, &ru_body);
    let bytes = crate::test_support::test_dump::minimal_document(
        "80",
        &[
            crate::test_support::test_dump::table(archive, 0x1000_0014, &[]),
            crate::test_support::test_dump::table(archive, SETTINGS_TABLE, &[ru_record]),
            crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("scan");
    crate::test_support::test_dump::set_test_units(&mut scan, 1.0);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let installed = install(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
        &scan,
        &mut ir,
    )
    .expect("install");
    assert!(
        installed
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::IntegrityFailure.kind()),
        "{:?}",
        installed.losses
    );
}

#[test]
fn malformed_render_userdata_before_render_settings_is_validated() {
    let archive = ArchiveVersion::V8;
    let bad_ru = crc_chunk(archive, super::RENDER_USERDATA, &[0xde, 0xad]);
    let bytes = crate::test_support::test_dump::minimal_document(
        "80",
        &[
            crate::test_support::test_dump::table(archive, 0x1000_0014, &[]),
            crate::test_support::test_dump::table(archive, SETTINGS_TABLE, &[bad_ru]),
            crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("scan");
    crate::test_support::test_dump::set_test_units(&mut scan, 1.0);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let installed = install(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
        &scan,
        &mut ir,
    )
    .expect("install");
    assert!(
        !installed.losses.is_empty(),
        "expected malformed RENDER_USERDATA loss even without preceding RENDER_SETTINGS"
    );
    let settings = &ir.native.namespace_any("rhino").unwrap().arenas()["setting_records"];
    assert!(
        settings
            .iter()
            .any(|rec| rec.field("parse_error").is_some()),
        "{settings:?}"
    );
}

#[test]
fn length_reports_nonfinite_at_first_byte() {
    let mut bytes = vec![0xa5; 3];
    let offset = bytes.len();
    bytes.extend(f64::NAN.to_le_bytes());
    let mut reader =
        crate::chunks::BoundedReader::new(&bytes, offset, bytes.len()).expect("reader");
    let scale = crate::test_support::millimeter_scale(1.0);
    let error = super::length(&mut reader, scale).expect_err("nonfinite length");
    assert!(
        matches!(
            error,
            crate::chunks::FramingError::Structural { offset: reported, .. } if reported == offset
        ),
        "expected offset {offset}, got {error:?}"
    );
}

#[test]
fn annotation_scale_reports_nonfinite_at_first_byte() {
    let mut bytes = vec![0xa5; 3];
    let offset = bytes.len();
    bytes.extend(f64::NAN.to_le_bytes());
    let mut reader =
        crate::chunks::BoundedReader::new(&bytes, offset, bytes.len()).expect("reader");
    let error = super::annotation_scale(&mut reader).expect_err("nonfinite annotation scale");
    assert!(
        matches!(
            error,
            crate::chunks::FramingError::Structural { offset: reported, .. } if reported == offset
        ),
        "expected offset {offset}, got {error:?}"
    );
}

fn bad_crc_class_userdata(archive: ArchiveVersion, seed: u8) -> Vec<u8> {
    let class_uuid = Uuid::from_wire([seed; 16]);
    let item_uuid = Uuid::from_wire([seed.wrapping_add(1); 16]);
    let mut header_body = class_uuid.to_wire().to_vec();
    header_body.extend(item_uuid.to_wire());
    header_body.extend(1_i32.to_le_bytes());
    for value in [1.0_f64; 16] {
        header_body.extend(value.to_le_bytes());
    }
    let mut header = crc_chunk(archive, 0x0002_fff9, &header_body);
    let last = header.len() - 1;
    header[last] ^= 1;
    let payload = anonymous_chunk(archive, 0, &[0x51, 0x52]);
    let mut item_body = vec![0x20];
    item_body.extend(header);
    item_body.extend(payload);
    long_chunk(archive, CLASS_USERDATA, &item_body)
}

#[test]
fn render_userdata_preserves_crc_warning_when_later_item_fails() {
    let archive = ArchiveVersion::V8;
    let mut ru_body = bad_crc_class_userdata(archive, 1);
    ru_body.extend(short_chunk(archive, CLASS_USERDATA, 0));
    ru_body.extend(short_chunk(archive, CLASS_END, 0));
    let ru_record = crc_chunk(archive, super::RENDER_USERDATA, &ru_body);
    let bytes = crate::test_support::test_dump::minimal_document(
        "80",
        &[
            crate::test_support::test_dump::table(archive, 0x1000_0014, &[]),
            crate::test_support::test_dump::table(archive, SETTINGS_TABLE, &[ru_record]),
            crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("scan");
    crate::test_support::test_dump::set_test_units(&mut scan, 1.0);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let installed = install(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
        &scan,
        &mut ir,
    )
    .expect("install");
    assert!(
        installed
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::IntegrityFailure.kind()),
        "{:?}",
        installed.losses
    );
}

#[test]
fn render_userdata_skips_malformed_item_and_keeps_valid_sibling() {
    let archive = ArchiveVersion::V8;
    let mut ru_body = long_chunk(archive, CLASS_USERDATA, &[0x10]);
    ru_body.extend(bad_crc_class_userdata(archive, 3));
    ru_body.extend(short_chunk(archive, CLASS_END, 0));
    let ru_record = crc_chunk(archive, super::RENDER_USERDATA, &ru_body);
    let record = crate::records::Record::long(
        super::RENDER_USERDATA,
        0..ru_record.len(),
        12..ru_record.len() - 4,
    );
    let mut warnings = crate::loss::Diagnostics::new();
    let parsed = render_userdata(&ru_record, &record, archive, &mut warnings)
        .expect("malformed sibling must not fail whole render userdata");
    assert_eq!(parsed.items.len(), 1);
    assert!(
        warnings
            .iter()
            .any(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure)),
        "{warnings:?}"
    );
}
