// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::IR_VERSION;

use crate::chunks::{parse_header, ArchiveVersion};
use crate::test_support::test_dump::{
    crc_chunk, crc_chunk_excluding, eof, header, long_chunk, minimal_document, object_record,
    object_record_with_payload, point_payload, short_chunk, table, POINT_CLASS,
};
use crate::RhinoCodec;

fn checksum_warning(
    data: &[u8],
    typecode: u32,
    offset: usize,
    parent_end: usize,
    archive: ArchiveVersion,
) -> Result<Option<String>, CodecError> {
    super::checksum_warning(data, typecode, offset, parent_end, archive)
}

#[test]
fn document_table_record_budget_rejects_compact_record_amplification() {
    let archive = ArchiveVersion::V5;
    let records = [
        long_chunk(archive, 0x7000_0001, &[]),
        long_chunk(archive, 0x7000_0002, &[]),
    ];
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[]),
            table(archive, 0x1000_0017, &records),
        ],
    );
    let error = crate::container::scan_with_test_record_limit(bytes, 1)
        .expect_err("record budget must fail before descriptor amplification");
    assert!(
        matches!(
            error,
            CodecError::ResourceLimit(limit)
                if limit.dimension == cadmpeg_core::error::resource::ResourceDimension::Entities
                    && limit.limit == 1
                    && limit.used == 1
                    && limit.operation == "document table record budget"
        ),
        "expected ResourceLimit, got {error:?}"
    );
}

#[test]
fn near_budget_user_table_keeps_count_without_record_descriptors() {
    let archive = ArchiveVersion::V5;
    let records = (0..127)
        .map(|index| long_chunk(archive, 0x7000_0000 + index, &[]))
        .collect::<Vec<_>>();
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[]),
            table(archive, 0x1000_0017, &records),
        ],
    );
    let scan =
        crate::container::scan_with_test_record_limit(bytes, 128).expect("near-budget user table");
    let user = scan.tables.last().expect("user table");
    assert_eq!(user.record_count, 127);
    assert!(user.records.is_empty());
    assert_eq!(scan.opaque_records.len(), 127);
}

#[track_caller]
fn inspect_objects(
    archive: ArchiveVersion,
    objects: &[Vec<u8>],
) -> cadmpeg_ir::container::ContainerSummary {
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, objects),
        ],
    );
    RhinoCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect("required invariant")
}

#[test]
pub(crate) fn scans_metadata_tables_and_reports_offsets() {
    let archive = ArchiveVersion::V5;
    let object = object_record(archive, 0x20, [0; 16]);
    let summary = inspect_objects(archive, &[object]);
    assert_eq!(summary.container_kind, "3dm-chunks");
    assert_eq!(summary.entries.len(), 4);
    assert!(summary
        .notes
        .iter()
        .any(|note| note == "archive version 50"));
    assert_eq!(
        summary.entries[2].attributes.get("record_count"),
        Some(&"1".to_string())
    );
    assert_eq!(
        summary.entries[2].attributes.get("object_typecode_0x20"),
        Some(&"1".to_string())
    );
}

#[track_caller]
fn assert_container_only_is_empty(version: &str) {
    let archive = parse_header(&header(version))
        .expect("required invariant")
        .archive_version;
    let bytes = minimal_document(
        version,
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[]),
        ],
    );
    let result = RhinoCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..Default::default()
            },
        )
        .expect("required invariant");
    assert_eq!(result.ir().ir_version(), IR_VERSION);
    assert!(result.ir().geometry.bodies.is_empty());
    assert!(result.ir().geometry.subds.is_empty());
    assert!(result.report().container_only());
    assert_eq!(result.report().format(), "rhino");
}

#[test]
fn container_only_returns_empty_current_ir_for_full_bands() {
    for version in ["50", "60", "70", "80", "90"] {
        assert_container_only_is_empty(version);
    }
}

#[test]
fn v2_class_records_use_four_byte_chunks_and_container_only_stays_empty() {
    let archive = ArchiveVersion::V2;
    let point =
        object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0]));
    let mut units_payload = 100_i32.to_le_bytes().to_vec();
    units_payload.extend(2_i32.to_le_bytes());
    units_payload.extend(0.01_f64.to_le_bytes());
    units_payload.extend(0.1_f64.to_le_bytes());
    units_payload.extend(0.001_f64.to_le_bytes());
    let bytes = minimal_document(
        "2",
        &[
            table(archive, 0x1000_0014, &[]),
            table(
                archive,
                0x1000_0015,
                &[crc_chunk(archive, 0x2000_8031, &units_payload)],
            ),
            table(archive, 0x1000_0013, &[point]),
        ],
    );

    let container_only = RhinoCodec
        .decode(
            &mut Cursor::new(bytes.clone()),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..Default::default()
            },
        )
        .expect("V2 container-only decode");
    assert!(container_only.report().container_only());
    assert!(container_only.ir().geometry.points.is_empty());

    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("V2 class-record decode");
    assert_eq!(
        decoded.ir().geometry.points.len(),
        1,
        "{:?}",
        decoded.report()
    );
    assert_eq!(
        decoded.ir().geometry.points[0].position().get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
}

#[test]
fn archive_word_5_uses_the_four_byte_chunk_scan() {
    let archive = ArchiveVersion::LegacyV5;
    let bytes = minimal_document(
        "5",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[]),
        ],
    );
    let summary = RhinoCodec
        .inspect(&mut Cursor::new(bytes.clone()), &InspectOptions::default())
        .expect("archive word 5 uses the chunked scan");
    assert!(!summary.entries.is_empty());
    assert_eq!(
        summary
            .dialects()
            .as_ref()
            .expect("Rhino inspection reports dialect layers")
            .primary()
            .admission(),
        &cadmpeg_core::dialect::Admission::Admitted
    );

    let decoded = RhinoCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..Default::default()
            },
        )
        .expect("archive word 5 reaches chunked container decode");
    assert!(decoded.report().container_only());
    assert_eq!(
        decoded
            .report()
            .dialects()
            .as_ref()
            .expect("Rhino decode reports dialect layers")
            .primary()
            .admission(),
        &cadmpeg_core::dialect::Admission::Admitted
    );
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == crate::loss::RhinoLossCode::SourceDialectUnverified.kind() }));
}

#[test]
fn an_undeclared_archive_word_scans_and_reports_an_unverified_admission() {
    let archive = ArchiveVersion::from_word(100);
    let bytes = minimal_document(
        "100",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(
                archive,
                0x1000_0013,
                &[object_record(archive, 0x20, [0; 16])],
            ),
        ],
    );
    let summary = RhinoCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect("an undeclared word scans like the band it shares a grammar with");
    assert!(
        !summary.entries.is_empty(),
        "the scan reached the table sequence"
    );
    let matched = summary
        .dialects()
        .as_ref()
        .expect("Rhino inspection reports dialect layers")
        .primary();
    assert_eq!(
        matched.admission(),
        &cadmpeg_core::dialect::Admission::Residual
    );
    assert_eq!(matched.declared()["archive_version"], "100");
}

#[test]
fn an_undeclared_word_over_broken_framing_fails_structurally() {
    let error = RhinoCodec
        .decode(&mut Cursor::new(header("100")), &DecodeOptions::default())
        .expect_err("a header with no chunk sequence cannot be framed");
    assert!(
        !matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(CodecError::NotImplemented(_))
        ),
        "the residual row is attempted, so its failure is structural: {error}"
    );
}

#[test]
fn missing_introductory_comment_keeps_framed_objects() {
    let archive = ArchiveVersion::V5;
    let mut bytes = header("50");
    bytes.extend(table(archive, 0x1000_0014, &[]));
    bytes.extend(table(archive, 0x1000_0015, &[]));
    bytes.extend(table(
        archive,
        0x1000_0013,
        &[object_record(archive, 0x20, [0; 16])],
    ));
    let end = bytes.len() + eof(archive, 0).len();
    bytes.extend(eof(archive, end));
    let scan = crate::container::scan_owned(bytes).expect("comment is not needed to frame objects");
    assert_eq!(scan.objects.len(), 1);
    assert!(scan
        .warnings
        .iter()
        .any(|warning| warning.contains("introductory comment is absent")));
}

#[test]
fn missing_end_of_file_and_wrong_table_order_remain_fatal() {
    let archive = ArchiveVersion::V5;
    let mut missing = header("50");
    missing.extend(long_chunk(archive, 1, b"comment"));
    missing.extend(long_chunk(archive, 0x1000_0014, &[]));
    assert!(matches!(
        RhinoCodec.inspect(&mut Cursor::new(missing), &InspectOptions::default()),
        Err(CodecError::Malformed(_))
    ));

    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0014, &[]),
        ],
    );
    assert!(matches!(
        RhinoCodec.inspect(&mut Cursor::new(bytes), &InspectOptions::default()),
        Err(CodecError::Malformed(_))
    ));
}

#[test]
fn requires_settings_and_object_tables() {
    let archive = ArchiveVersion::V5;
    for tables in [
        vec![
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0013, &[]),
        ],
        vec![
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
        ],
    ] {
        let bytes = minimal_document("50", &tables);
        assert!(matches!(
            RhinoCodec.inspect(&mut Cursor::new(bytes), &InspectOptions::default()),
            Err(CodecError::Malformed(message))
                if message.contains("settings and object tables")
        ));
    }
}

#[test]
fn inspection_charges_the_losses_of_a_container_only_decode() {
    let archive = ArchiveVersion::V5;
    let mut bad_object = object_record(archive, 0x08, [0; 16]);
    let crc_offset = bad_object.len() - 1;
    bad_object[crc_offset] ^= 1;
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[bad_object]),
        ],
    );
    let summary = RhinoCodec
        .inspect(&mut Cursor::new(bytes.clone()), &InspectOptions::default())
        .expect("inspect the archive");
    let decoded = RhinoCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode the container");
    assert!(summary
        .losses
        .iter()
        .any(|loss| loss.message.contains("CRC mismatch")));
    assert_eq!(summary.losses, decoded.report().losses);
    assert_eq!(summary.notes, decoded.report().notes);
}

/// The checksum warning of a record of `body` whose checksum excludes the
/// `children` ranges.
fn excluded_checksum_warning(
    archive: ArchiveVersion,
    typecode: u32,
    body: &[u8],
    children: &[std::ops::Range<usize>],
) -> Result<Option<String>, cadmpeg_core::CodecError> {
    let record = crc_chunk_excluding(archive, typecode, body, children);
    checksum_warning(&record, typecode, 0, record.len(), archive)
}

#[test]
fn negative_view_list_count_is_reported_by_checksum_warning() {
    let archive = ArchiveVersion::V5;
    let body = (-1_i32).to_le_bytes();
    let record = crc_chunk(archive, 0x2000_8035, &body);

    let warning = checksum_warning(&record, 0x2000_8035, 0, record.len(), archive)
        .expect("negative view-list checksum framing");
    let warning = warning.expect("negative child count must remain observable");
    assert!(warning.contains("checksum child framing"));
    assert!(warning.contains("negative view-list child count"));
}

#[test]
fn compressed_preview_crc_tracks_noncontiguous_palette_and_image_buffers() {
    let archive = ArchiveVersion::V5;
    let mut body = Vec::new();
    body.extend(40_i32.to_le_bytes());
    body.extend(1_i32.to_le_bytes());
    body.extend(1_i32.to_le_bytes());
    body.extend(1_i16.to_le_bytes());
    body.extend(1_i16.to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    body.extend(4_i32.to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    body.extend(8_u32.to_le_bytes());
    body.extend(0x1122_3344_u32.to_le_bytes());
    body.push(0);
    body.extend([0xaa; 8]);
    body.extend(4_u32.to_le_bytes());
    body.extend(0x5566_7788_u32.to_le_bytes());
    body.push(1);
    let child_start = body.len();
    body.extend(crc_chunk(archive, 0x4000_8000, &[0xde, 0xad, 0xbe, 0xef]));
    let child_range = child_start..body.len();
    assert_eq!(
        excluded_checksum_warning(
            archive,
            0x2000_8025,
            &body,
            std::slice::from_ref(&child_range)
        )
        .expect("non-contiguous preview checksum framing"),
        None
    );
}

#[test]
fn user_table_uuid_direct_suffixes_are_checked_without_child_headers() {
    for archive in [ArchiveVersion::V4, ArchiveVersion::V5, ArchiveVersion::V8] {
        for suffix_len in 0..=20 {
            let mut body = vec![0x41; 16];
            body.extend(std::iter::repeat_n(0xbe, suffix_len));
            let mut record = crc_chunk(archive, 0x2000_8080, &body);
            assert_eq!(
                checksum_warning(&record, 0x2000_8080, 0, record.len(), archive)
                    .expect("bounded direct suffix"),
                None,
                "archive={archive:?} suffix_len={suffix_len}"
            );
            let last = record.len() - 1;
            record[last] ^= 1;
            let warning = checksum_warning(&record, 0x2000_8080, 0, record.len(), archive)
                .expect("bounded checksum mismatch")
                .expect("direct bytes must remain covered by the checksum");
            assert!(warning.starts_with("CRC mismatch"), "{warning}");
        }
    }
}

#[test]
fn user_table_uuid_known_child_header_cannot_be_discarded_after_framing_failure() {
    for archive in [ArchiveVersion::V4, ArchiveVersion::V5, ArchiveVersion::V8] {
        let length_width = if archive.uses_eight_byte_values() {
            8
        } else {
            4
        };
        for length in [Vec::new(), vec![0xff; length_width], vec![0; length_width]] {
            let body = [
                vec![0x41; 16],
                0x2000_8082_u32.to_le_bytes().to_vec(),
                length,
            ]
            .concat();
            let record = crc_chunk(archive, 0x2000_8080, &body);
            let warning = checksum_warning(&record, 0x2000_8080, 0, record.len(), archive)
                .expect("outer boundary remains recoverable")
                .expect("recognized child framing failure must remain visible");
            assert!(warning.starts_with("checksum child framing"), "{warning}");
        }
    }
}

#[test]
fn obsolete_layerset_occupies_the_layer_group_compatibility_slot() {
    let archive = ArchiveVersion::V5;
    let valid = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0011, &[]),
            table(archive, 0x1000_0024, &[]),
            table(archive, 0x1000_0018, &[]),
            table(archive, 0x1000_0013, &[]),
        ],
    );
    assert!(RhinoCodec
        .inspect(&mut Cursor::new(valid), &InspectOptions::default())
        .is_ok());

    let invalid = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0024, &[]),
            table(archive, 0x1000_0011, &[]),
            table(archive, 0x1000_0013, &[]),
        ],
    );
    assert!(matches!(
        RhinoCodec.inspect(&mut Cursor::new(invalid), &InspectOptions::default()),
        Err(CodecError::Malformed(_))
    ));
}

#[test]
fn optional_properties_tables_do_not_control_independent_objects() {
    for (version, archive) in [
        ("4", ArchiveVersion::V4),
        ("50", ArchiveVersion::V5),
        ("80", ArchiveVersion::V8),
    ] {
        let properties = table(archive, 0x1000_0014, &[]);
        let units = crate::test_support::test_dump::units_record(archive, 2);
        let settings = table(archive, 0x1000_0015, std::slice::from_ref(&units));
        let objects = table(
            archive,
            0x1000_0013,
            &[object_record_with_payload(
                archive,
                1,
                POINT_CLASS,
                &point_payload([1., 2., 3.]),
            )],
        );
        let baseline = minimal_document(
            version,
            &[properties.clone(), settings.clone(), objects.clone()],
        );
        let expected = RhinoCodec
            .decode(&mut Cursor::new(baseline), &DecodeOptions::default())
            .expect("baseline point");
        assert_eq!(expected.ir().geometry.points.len(), 1, "{version}");
        for tables in [
            vec![settings.clone(), objects.clone()],
            vec![
                properties.clone(),
                properties.clone(),
                settings.clone(),
                objects.clone(),
            ],
            vec![settings.clone(), properties.clone(), objects.clone()],
            vec![settings.clone(), objects.clone(), properties.clone()],
        ] {
            let bytes = minimal_document(version, &tables);
            let decoded = RhinoCodec
                .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
                .expect("framed optional tables");
            let canonical =
                json::to_string(&(&expected.ir().geometry, &expected.ir().model)).expect("model");
            let actual =
                json::to_string(&(&decoded.ir().geometry, &decoded.ir().model)).expect("model");
            let expected_offset = expected.ir().geometry.points[0]
                .id
                .as_str()
                .rsplit_once("offset-")
                .expect("source offset")
                .1;
            let actual_offset = decoded.ir().geometry.points[0]
                .id
                .as_str()
                .rsplit_once("offset-")
                .expect("source offset")
                .1;
            assert_eq!(
                actual.replace(&format!("offset-{actual_offset}"), "offset-SOURCE"),
                canonical.replace(&format!("offset-{expected_offset}"), "offset-SOURCE")
            );
            assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
                .expect("validation")
                .is_ok());
        }
        let notes = crc_chunk(archive, 0x2000_8022, &[]);
        let bytes = minimal_document(
            version,
            &[
                properties,
                table(archive, 0x1000_0015, &[units, notes]),
                objects,
            ],
        );
        let decoded = RhinoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("misplaced metadata is opaque");
        let canonical =
            json::to_string(&(&expected.ir().geometry, &expected.ir().model)).expect("model");
        let actual =
            json::to_string(&(&decoded.ir().geometry, &decoded.ir().model)).expect("model");
        let expected_offset = expected.ir().geometry.points[0]
            .id
            .as_str()
            .rsplit_once("offset-")
            .expect("source offset")
            .1;
        let actual_offset = decoded.ir().geometry.points[0]
            .id
            .as_str()
            .rsplit_once("offset-")
            .expect("source offset")
            .1;
        assert_eq!(
            actual.replace(&format!("offset-{actual_offset}"), "offset-SOURCE"),
            canonical.replace(&format!("offset-{expected_offset}"), "offset-SOURCE")
        );
        let scan = super::scan_owned(minimal_document(
            version,
            &[
                table(archive, 0x1000_0014, &[]),
                table(
                    archive,
                    0x1000_0014,
                    &[short_chunk(archive, 0xa000_0026, 201_000_000)],
                ),
                settings,
                table(archive, 0x1000_0013, &[]),
            ],
        ))
        .expect("duplicate properties");
        assert_eq!(scan.metadata.properties.writer_version, None);
        assert!(!scan.opaque_records.is_empty());
    }
}

pub(crate) fn assert_part_given_up<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    fidelity: &cadmpeg_ir::SourceFidelity,
    losses: &'a [cadmpeg_ir::report::loss::LossNote],
    (kind, offset): (&str, usize),
    link: Option<&str>,
    keeper: &str,
    cause: cadmpeg_ir::unknown::part::Cause,
) -> &'a cadmpeg_ir::report::loss::LossNote {
    let head = format!("part {kind} stream=\"\" offset={offset} ");
    let charges = losses
        .iter()
        .filter(|loss| {
            cadmpeg_ir::unknown::part::gives_up(&loss.code) && loss.message.starts_with(&head)
        })
        .collect::<Vec<_>>();
    assert_eq!(charges.len(), 1, "{losses:?}");
    assert_eq!(charges[0].code, cause.kind(), "{losses:?}");
    let stub = charges[0]
        .message
        .split_once(" record=")
        .and_then(|(_, rest)| rest.split_once(": "))
        .map(|(stub, _)| stub)
        .expect("the charge names its stub");
    let unknowns = &ir
        .native
        .namespace_any("rhino")
        .expect("Rhino namespace")
        .arenas()["unknowns"];
    let record = unknowns
        .iter()
        .find(|record| record.id() == stub)
        .expect("the document holds the stub");
    let links = link.into_iter().collect::<Vec<_>>();
    assert_eq!(record.field("links"), Some(cadmpeg_core::json!(links)));
    let retained = fidelity
        .retained_record(stub)
        .expect("the part's digest is retained");
    assert_eq!(
        retained.offset(),
        cadmpeg_core::decode::u64_from_index(offset)
    );
    assert!(retained.data().is_none());
    assert!(fidelity
        .retained_record(keeper)
        .is_some_and(|keeper| keeper.data().is_some()));
    charges[0]
}

fn give_up_invented(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
) -> cadmpeg_ir::unknown::part::GivenUpPart {
    super::give_up_retained(
        ctx,
        data,
        super::TABLE_RECORD_PART,
        0..data.len(),
        None,
        cadmpeg_ir::unknown::part::Cause::Undecoded,
        "invented record",
    )
    .expect("give up the record")
}

fn commit_one_part(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    part: cadmpeg_ir::unknown::part::GivenUpPart,
) -> (
    cadmpeg_ir::report::loss::LossNote,
    cadmpeg_ir::SourceFidelity,
) {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut fidelity =
        cadmpeg_ir::SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]));
    let mut losses = Vec::new();
    super::commit_given_up(ctx, data, &mut ir, &mut fidelity, vec![part], &mut losses)
        .expect("commit the part");
    let [loss] = <[_; 1]>::try_from(losses).expect("one charge");
    (loss, fidelity)
}

#[test]
fn a_given_up_record_past_the_caller_ceiling_keeps_its_digest() {
    let data = vec![0x5a_u8; 4096];
    let charge = |max_retained_bytes: u64| {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_retained_bytes = max_retained_bytes;
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("empty root");
        let part = give_up_invented(&ctx, &data);
        let stub = part.id().as_str().to_owned();
        let (loss, fidelity) = commit_one_part(&ctx, &data, part);
        let retained = fidelity
            .retained_record(&stub)
            .expect("the part is retained")
            .data()
            .map(<[u8]>::to_vec);
        (loss.message, retained)
    };
    let (message, retained) = charge(2048);
    assert!(message.contains("max_retained_bytes"), "{message}");
    assert_eq!(retained, None);
    let (message, retained) = charge(1 << 20);
    assert!(!message.contains("max_retained_bytes"), "{message}");
    assert_eq!(retained, Some(data.clone()));
}

#[test]
fn a_given_up_record_that_outgrows_the_remaining_ceiling_names_it() {
    let data = vec![0x5a_u8; 4096];
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = 8192;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty root");
    let part = give_up_invented(&ctx, &data);
    ctx.retain_bytes(6144, "other retained content")
        .expect("the other content fits");
    let stub = part.id().as_str().to_owned();
    let (loss, fidelity) = commit_one_part(&ctx, &data, part);
    let retained = fidelity
        .retained_record(&stub)
        .expect("the part is retained");
    assert!(retained.data().is_none());
    assert!(
        loss.message.contains("max_retained_bytes"),
        "{}",
        loss.message
    );
}

#[test]
fn a_record_of_another_stream_does_not_cover_a_given_up_record() {
    let data = vec![0x5a_u8; 64];
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty root");
    let part = give_up_invented(&ctx, &data);
    let stub = part.id().as_str().to_owned();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut fidelity =
        cadmpeg_ir::SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]));
    let other = cadmpeg_ir::StreamName::try_from("other".to_owned()).expect("a stream name");
    fidelity
        .insert_retained_record(
            cadmpeg_ir::ids::UnknownId::mint("rhino:source:other#0".to_owned())
                .expect("the id parses"),
            cadmpeg_ir::RetainedSourceRecord::whole(other, vec![0_u8; 64]),
        )
        .expect("retain the other stream");
    super::commit_given_up(
        &ctx,
        &data,
        &mut ir,
        &mut fidelity,
        vec![part],
        &mut Vec::new(),
    )
    .expect("commit the part");
    assert_eq!(
        fidelity
            .retained_record(&stub)
            .expect("the part is retained")
            .data(),
        Some(data.as_slice())
    );
}

#[test]
fn truncated_late_user_table_preserves_earlier_objects_table() {
    let archive = ArchiveVersion::V5;
    let object =
        object_record_with_payload(archive, 8, POINT_CLASS, &point_payload([1.0, 2.0, 3.0]));
    let mut base = header("50");
    base.extend(table(archive, 0x1000_0014, &[]));
    base.extend(table(archive, 0x1000_0015, &[]));
    base.extend(table(archive, 0x1000_0013, &[object]));

    let check = |bytes: Vec<u8>, tables: usize, opaque: usize, tail_nonempty: bool, case: &str| {
        let len = bytes.len();
        let scan =
            crate::container::scan_owned(bytes).unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(scan.objects.len(), 1, "{case}");
        assert_eq!(scan.tables.len(), tables, "{case}");
        assert_eq!(scan.opaque_records.len(), opaque, "{case}");
        assert!(
            scan.warnings
                .iter()
                .any(|w| w.code == Some(crate::loss::RhinoLossCode::ContainerScanDiagnostic)),
            "{case}: {:?}",
            scan.warnings
        );
        assert_eq!(scan.given_up.len(), 1, "{case}");
        let retained = scan.given_up[0].retained();
        assert_eq!(
            retained.end_offset(),
            cadmpeg_core::decode::u64_from_index(len),
            "{case}"
        );
        assert_eq!(retained.byte_len() > 0, tail_nonempty, "{case}");
    };

    // 1. A record cut in a late table (after a valid record in that same table):
    // declare the outer table body to stop at the truncated file end so child
    // framing fails instead of outer table framing.
    let good_child = long_chunk(archive, 0x7000_0001, &[1_u8; 8]);
    let cut_child = long_chunk(archive, 0x7000_0002, &[0_u8; 64]);
    let mut user_body = good_child.clone();
    user_body.extend(&cut_child[..cut_child.len() - 40]);
    let mut with_cut_child = base.clone();
    with_cut_child.extend(long_chunk(archive, 0x1000_0017, &user_body));
    check(with_cut_child, 4, 1, true, "cut child in late user table");

    // 2. A cut outer table header.
    let mut with_cut_header = base.clone();
    let full_user = table(archive, 0x1000_0017, &[good_child]);
    with_cut_header.extend(&full_user[..full_user.len() - 10]);
    check(with_cut_header, 3, 0, true, "cut late table header");

    // 3. No end-of-file chunk.
    check(base, 3, 0, false, "missing EOF chunk");
}
