// SPDX-License-Identifier: Apache-2.0

use super::validate_native;
use crate::drawing::MetadataReference;
use crate::native::MetaSectionRecord;
use crate::records::MetaSectionNumber;
use cadmpeg_core::decode::View;
use cadmpeg_ir::native::NativeNamespace;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn reference(ordinal: u32, tag: u8) -> Result<MetadataReference, cadmpeg_core::CodecError> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&7_u16.to_le_bytes());
    payload.push(tag);
    payload.extend_from_slice(if tag == 3 { &[0; 8] } else { &[0; 16] });
    let entry = crate::records::references::Entry::read(&mut View::over_retained(&payload))?;
    Ok(MetadataReference {
        id: format!("inventor:drawing:metadata-reference#generated-{ordinal}"),
        segment_token: cadmpeg_ir::identity_key!("generated"),
        ordinal,
        payload: payload.into(),
        entry,
    })
}

fn section(records: &[MetadataReference]) -> Result<MetaSectionRecord, std::num::TryFromIntError> {
    let bytes = records
        .iter()
        .flat_map(|record| record.payload.iter().copied())
        .collect::<Vec<_>>();
    Ok(MetaSectionRecord {
        long_references: Vec::new(),
        untyped_payload: None,
        id: "inventor:rse:meta-section#generated-9".into(),
        token: "generated".into(),
        number: MetaSectionNumber::Nine,
        discriminator: u32::try_from(records.len())?,
        payload_len: cadmpeg_core::decode::u64_from_index(bytes.len()),
        payload_sha256: cadmpeg_ir::hash::sha256_hex(&bytes),
        type_indexes: Vec::new(),
    })
}

fn reference_findings(
    records: &[MetadataReference],
    section: &MetaSectionRecord,
) -> Result<usize, cadmpeg_core::CodecError> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut namespace = NativeNamespace::default();
    namespace.set_arena(&ctx, "drawing_metadata_references", records)?;
    let findings = validate_native(
        &ctx,
        &namespace,
        &[],
        &[],
        &[],
        std::slice::from_ref(section),
    )?;
    Ok(findings.len())
}

#[test]
fn every_metadata_reference_form_validates_against_its_section_bytes() -> TestResult {
    for tag in [1, 2, 3] {
        let records = [reference(0, tag)?];
        assert!(records[0].valid()?);
        assert_eq!(reference_findings(&records, &section(&records)?)?, 0);
        let source = section(&records)?;
        let mut changed = records.clone();
        changed[0].entry.key = 8;
        assert!(reference_findings(&changed, &source)? > 0);
        changed = records.clone();
        changed[0].payload[0] = 8;
        changed[0].entry =
            crate::records::references::Entry::read(&mut View::over_retained(&changed[0].payload))?;
        assert!(changed[0].valid()?);
        assert!(reference_findings(&changed, &source)? > 0);
    }
    Ok(())
}

#[test]
fn metadata_reference_ordinals_counts_and_lengths_must_close() -> TestResult {
    let records = [reference(0, 1)?, reference(1, 3)?];
    let source = section(&records)?;
    assert_eq!(
        reference_findings(&[records[1].clone(), records[0].clone()], &source)?,
        0
    );
    let mut changed = records.clone();
    changed[1].ordinal = 0;
    changed[1].id = changed[0].id.clone();
    assert!(reference_findings(&changed, &source)? > 0);
    assert!(reference_findings(&records[..1], &source)? > 0);
    let mut wrong = source.clone();
    wrong.payload_len += 1;
    assert!(reference_findings(&records, &wrong)? > 0);
    Ok(())
}

fn drawing_meta(kind: &str, seg_id: &str) -> crate::native::SegmentMetaRecord {
    crate::native::SegmentMetaRecord {
        id: "inventor:rse:segment-meta#seg".into(),
        token: "seg".into(),
        version: 8,
        kind: kind.into(),
        display_name: "Sheet".into(),
        segment_id: seg_id.into(),
        header_values: [0, 0, 0, 0, 0x0302, 22, 0, 0],
        state_words: [0; 3],
        created: String::new(),
        modified: String::new(),
        body_form: 1,
        expanded_body_len: 0,
        expanded_body_sha256: String::new(),
        table_prefix: [0; 7],
        block_count: 0,
        type_count: 0,
        terminal_id: String::new(),
    }
}

fn drawing_registry(kind: &str, seg_id: &str) -> crate::native::SegmentRegistryRecord {
    crate::native::SegmentRegistryRecord {
        id: "inventor:rse:segment-registry#0".into(),
        ordinal: 0,
        display_name: "Sheet".into(),
        segment_id: seg_id.into(),
        revision_id: String::new(),
        type_name: kind.into(),
        object_count: 0,
        node_count: 0,
    }
}

#[test]
fn drawing_document_with_only_app_segment_needs_no_drawing_arenas() -> TestResult {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let namespace = NativeNamespace::default();
    let seg_id = "1".repeat(32);
    let findings = validate_native(
        &ctx,
        &namespace,
        &[],
        &[drawing_meta("AppSegmentType", &seg_id)],
        &[drawing_registry("AppSegmentType", &seg_id)],
        &[],
    )?;
    assert!(
        findings.is_empty(),
        "AppSegmentType alone must not require drawing_* arenas, got {findings:?}"
    );
    Ok(())
}

#[test]
fn non_drawing_document_with_sheet_segment_requires_drawing_arenas() -> TestResult {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let namespace = NativeNamespace::default();
    let seg_id = "2".repeat(32);
    let findings = validate_native(
        &ctx,
        &namespace,
        &[],
        &[drawing_meta("DlSheetDcSegmentType", &seg_id)],
        &[drawing_registry("DlSheetDcSegmentType", &seg_id)],
        &[],
    )?;
    assert_eq!(findings.len(), 1, "expected missing drawing_* finding");
    Ok(())
}
