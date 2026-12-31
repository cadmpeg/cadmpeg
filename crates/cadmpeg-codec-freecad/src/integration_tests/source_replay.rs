// SPDX-License-Identifier: Apache-2.0
//! The write of a document that nobody edited returns its source file, and no
//! other write states that it does.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, ContentDigest, DecodeOptions, DecodeResult};
use cadmpeg_ir::hash::sha256_hex;
use cadmpeg_ir::report::export::{ExportReport, WritePath};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::{CadIr, SourceFidelity};
use cadmpeg_test_support::roundtrip::verbatim_replay_holds;
use cadmpeg_test_support::zip_fixture::{self, RawEntry};

use crate::framing::ARCHIVE_FRAMING_ID;
use crate::test_support::test_archive::{archive_entries, entry_payloads, streaming_archive};
use crate::test_support::{cached_full_decode, corpus_fixtures};
use crate::FcstdCodec;

const END_OFFSET: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/end_offset.FCStd"
));
/// The feature of `END_OFFSET` whose operands the decoder does not read in full.
const UNREAD_FEATURE: &str = "fcstd:design:feature#Tilted";
const EMPTY_DOCUMENT: &str = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="0"/><ObjectData Count="0"/></Document>"#;

fn decode(bytes: &[u8]) -> DecodeResult {
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn write(input: EncodeInput<'_>) -> (ExportReport, Vec<u8>) {
    let mut bytes = Vec::new();
    let report = FcstdCodec
        .plan(input)
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("the document is written");
    (report, bytes)
}

fn names_the_unread_operands(report: &ExportReport) -> bool {
    report.losses.iter().any(|loss| {
        loss.code.namespace() == "export"
            && loss.code.local_code() == "value.unwritable"
            && loss.message.contains(UNREAD_FEATURE)
    })
}

#[test]
fn an_unedited_file_with_unread_operands_is_written_without_a_loss() {
    let decoded = decode(END_OFFSET);
    assert!(decoded
        .ir()
        .design
        .features
        .iter()
        .any(|feature| feature.id.as_str() == UNREAD_FEATURE && feature.unstated.is_some()));
    verbatim_replay_holds(&FcstdCodec, "end_offset", END_OFFSET);

    let strictness = Strictness {
        floor: Some(Severity::Warning),
        ..Strictness::default()
    };
    let mut input = EncodeInput::of_decode(&decoded);
    input.strictness = &strictness;
    let (report, bytes) = write(input);
    assert!(matches!(
        report.write_path(),
        WritePath::VerbatimReplay { .. }
    ));
    assert_eq!(sha256_hex(&bytes), sha256_hex(END_OFFSET));
}

#[test]
fn every_unedited_fixture_is_written_as_its_source_file() {
    for path in corpus_fixtures() {
        let source = std::fs::read(&path).expect("fixture bytes");
        let decoded = cached_full_decode(&source).expect("the fixture decodes");
        let (report, bytes) = write(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ));
        assert!(
            matches!(report.write_path(), WritePath::VerbatimReplay { .. }),
            "{}: {}",
            path.display(),
            report.write_path()
        );
        assert_eq!(
            sha256_hex(&bytes),
            sha256_hex(&source),
            "{}",
            path.display()
        );
    }
}

/// The record framing of an archive and a member that no entry record holds
/// are content of the source file too.
#[test]
fn an_archive_of_another_layout_is_written_as_it_is() {
    const BZIP2: u16 = 12;
    let document = EMPTY_DOCUMENT.as_bytes();
    for (label, source) in [
        (
            "stored members",
            archive_entries(&[("notes.txt", b"notes"), ("Document.xml", document)]),
        ),
        ("data descriptors", streaming_archive(EMPTY_DOCUMENT)),
        (
            "a member that does not decompress",
            zip_fixture::archive(&[
                RawEntry::stored("Document.xml", document),
                RawEntry::compressed("thumbnails/Thumbnail.png", BZIP2, b"BZh9", b"thumbnail"),
            ]),
        ),
    ] {
        verbatim_replay_holds(&FcstdCodec, label, &source);
    }
}

#[test]
fn a_document_read_with_its_sidecar_is_written_as_the_source_file() {
    let decoded = decode(END_OFFSET);
    let json = cadmpeg_core::serde_erase::json::to_string(decoded.ir()).expect("serialize CADIR");
    let (mut ir, _, fidelity) = CadIr::read(json.as_bytes(), &cadmpeg_ir::ReadOptions::default())
        .expect("read CADIR")
        .with_sidecar(decoded.source_fidelity().clone())
        .expect("reconcile sidecar");
    let (report, bytes) = write(EncodeInput::new(&ir, Some(&fidelity)));
    assert!(matches!(
        report.write_path(),
        WritePath::VerbatimReplay { .. }
    ));
    assert_eq!(sha256_hex(&bytes), sha256_hex(END_OFFSET));

    ir.design.features[0].name = Some("renamed after decode".to_owned());
    let (report, _) = write(EncodeInput::new(&ir, Some(&fidelity)));
    assert!(!matches!(
        report.write_path(),
        WritePath::VerbatimReplay { .. }
    ));
    let (report, _) = write(EncodeInput::new(decoded.ir(), None));
    assert!(matches!(report.write_path(), WritePath::Patched { .. }));
}

/// The codec digest covers no native property, so it does not show this edit.
#[test]
fn an_edited_property_ends_the_replay_and_keeps_the_losses() {
    let decoded = decode(END_OFFSET);
    let mut edited = decoded.ir().clone();
    FcstdCodec
        .set_property_value_attribute(
            &mut edited,
            crate::FcstdPropertyOwner::Document,
            "Label",
            0,
            "value",
            "edited after decode",
        )
        .expect("the label is editable");
    let (report, bytes) = write(EncodeInput::new(&edited, Some(decoded.source_fidelity())));
    assert!(matches!(report.write_path(), WritePath::Patched { .. }));
    assert!(names_the_unread_operands(&report));
    let document = String::from_utf8(entry_payloads(&bytes)["Document.xml"].clone())
        .expect("Document.xml is UTF-8");
    assert!(document.contains("edited after decode"));
}

/// Each source here is one that the kept bytes no longer give back.
#[test]
fn a_source_that_cannot_be_put_together_is_patched_with_its_losses() {
    let decoded = decode(END_OFFSET);
    let framing = decoded
        .source_fidelity()
        .retained_record(ARCHIVE_FRAMING_ID)
        .and_then(cadmpeg_ir::RetainedSourceRecord::data)
        .expect("the decode keeps the archive framing")
        .to_vec();
    let with_framing = |bytes: Option<Vec<u8>>| {
        let mut fidelity = decoded.source_fidelity().clone();
        fidelity
            .remove_retained_record(ARCHIVE_FRAMING_ID)
            .expect("the framing record");
        if let Some(bytes) = bytes {
            fidelity
                .insert_retained_record(
                    ARCHIVE_FRAMING_ID.to_owned().try_into().expect("record id"),
                    cadmpeg_ir::RetainedSourceRecord::whole("fcstd", bytes),
                )
                .expect("a new record id");
        }
        fidelity
    };
    let mut changed = framing.clone();
    changed[10] ^= 1;
    let mut longer = framing.clone();
    longer.push(0);
    let shorter = framing[1..].to_vec();
    let sources: [SourceFidelity; 4] = [
        with_framing(None),
        with_framing(Some(changed)),
        with_framing(Some(longer)),
        with_framing(Some(shorter)),
    ];
    for fidelity in &sources {
        let (report, bytes) = write(EncodeInput::new(decoded.ir(), Some(fidelity)));
        assert!(matches!(report.write_path(), WritePath::Patched { .. }));
        assert!(names_the_unread_operands(&report));
        assert_eq!(entry_payloads(&bytes), entry_payloads(END_OFFSET));
    }
}

#[test]
fn another_schema_than_the_source_has_is_no_replay() {
    let source = archive_entries(&[(
        "Document.xml",
        br#"<Document SchemaVersion="2" ProgramVersion="0.13"><Features Count="0"/><FeatureData Count="0"/></Document>"#,
    )]);
    let decoded = decode(&source);
    let fidelity = Some(decoded.source_fidelity());
    let (report, bytes) = write(EncodeInput::new(decoded.ir(), fidelity));
    assert!(matches!(
        report.write_path(),
        WritePath::VerbatimReplay { .. }
    ));
    assert_eq!(bytes, source);
    let (report, _) = write(
        EncodeInput::new(decoded.ir(), fidelity)
            .with_target(TargetRequest::Explicit("fcstd:schema-4")),
    );
    assert!(matches!(report.write_path(), WritePath::Patched { .. }));
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "target.request-displaced"));
}

/// A caller that writes what it decoded may record no digest.
#[test]
fn a_decode_without_digests_is_replayed_until_it_is_edited() {
    let policy = DecodePolicy::default();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(END_OFFSET, &arena, &policy).expect("root");
    let mut decoded = FcstdCodec
        .decode_with_context(&ctx, root, &Strictness::default(), ContentDigest::Omit)
        .expect("decode");
    let (report, bytes) = write(EncodeInput::of_decode(&decoded));
    assert!(matches!(
        report.write_path(),
        WritePath::VerbatimReplay { .. }
    ));
    assert_eq!(sha256_hex(&bytes), sha256_hex(END_OFFSET));

    let _ = decoded.ir_mut();
    let (report, _) = write(EncodeInput::of_decode(&decoded));
    assert!(matches!(report.write_path(), WritePath::Patched { .. }));
    assert!(names_the_unread_operands(&report));
}
