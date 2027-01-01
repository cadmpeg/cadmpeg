// SPDX-License-Identifier: Apache-2.0
//! Synthetic unit and integration tests for Autodesk Inventor Drawing (`.idw`)
//! and Presentation (`.ipn`) companion documents, `.ipt`/`.iam` non-regression,
//! and OLE2 CFB disambiguation against other CAD formats.

use cadmpeg_container::compound::CompoundClassId;
use cadmpeg_container::property_set::{DOCUMENT_SUMMARY_INFORMATION, SUMMARY_INFORMATION};
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, ResourceDimension,
};
use cadmpeg_core::dialect::Admission;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::DecodeFailure;
use cadmpeg_test_support::bytes::push_fields;

use crate::container::{
    INVENTOR_ASSEMBLY_CLASS, INVENTOR_DRAWING_CLASS, INVENTOR_PART_CLASS,
    INVENTOR_PRESENTATION_CLASS,
};
use crate::loss::InventorLossCode;
use crate::test_support::quoted_names;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, build_cfb, companion_rse_streams, primary_envelope_fixture,
    primary_envelope_fixture_with_amdc_design_version, CompanionSegmentSpec,
};
use crate::InventorCodec;

const FMTID_DESIGN_TRACKING: [u8; 16] = [
    0x0f, 0x3f, 0x85, 0x32, 0x44, 0x34, 0xd1, 0x11, 0x9e, 0x93, 0x00, 0x60, 0xb0, 0x3c, 0x1c, 0xa6,
];
const FMTID_DESIGN_TRACKING_CONTROL: [u8; 16] = [
    0x30, 0xfb, 0x61, 0xd8, 0x36, 0x31, 0xd1, 0x11, 0x9e, 0x92, 0x00, 0x60, 0xb0, 0x3c, 0x1c, 0xa6,
];

fn typed_lpwstr(value: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x001f_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    let units: Vec<u16> = value.encode_utf16().chain([0]).collect();
    bytes.extend_from_slice(
        &u32::try_from(units.len())
            .expect("utf16 count fits u32")
            .to_le_bytes(),
    );
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
    bytes
}

fn property_set_stream(fmtid: [u8; 16], entries: &[(u32, &str)]) -> Vec<u8> {
    let mut payloads: Vec<(u32, Vec<u8>)> = Vec::with_capacity(entries.len() + 1);
    let mut code_page = Vec::new();
    push_fields(&mut code_page, "u16:2 u16:0 u16:1200 u16:0");
    payloads.push((1, code_page));
    for &(id, value) in entries {
        payloads.push((id, typed_lpwstr(value)));
    }
    let dir_len = 8 + payloads.len() * 8;
    let mut offset = dir_len;
    let mut section = Vec::new();
    let total_size: usize = dir_len + payloads.iter().map(|(_, p)| p.len()).sum::<usize>();
    section.extend_from_slice(
        &u32::try_from(total_size)
            .expect("section size fits u32")
            .to_le_bytes(),
    );
    section.extend_from_slice(
        &u32::try_from(payloads.len())
            .expect("prop count fits u32")
            .to_le_bytes(),
    );
    for (id, payload) in &payloads {
        section.extend_from_slice(&id.to_le_bytes());
        section.extend_from_slice(
            &u32::try_from(offset)
                .expect("offset fits u32")
                .to_le_bytes(),
        );
        offset += payload.len();
    }
    for (_, payload) in &payloads {
        section.extend_from_slice(payload);
    }

    let mut stream = Vec::new();
    push_fields(&mut stream, "u16:0xfffe u16:0 u32:0x00020006 00*16 u32:1");
    stream.extend_from_slice(&fmtid);
    stream.extend_from_slice(&48_u32.to_le_bytes());
    stream.extend_from_slice(&section);
    stream
}

fn utf16le_bytes(texts: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for text in texts {
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&0_u16.to_le_bytes());
    }
    out
}

fn validate_neutral_and_native(decoded: cadmpeg_ir::codec::DecodeResult) {
    let (ir, _report, fidelity) = decoded.into_parts();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("validation context");
    let mut check = cadmpeg_check::validate::validate_neutral_with_source_fidelity(&ir, &fidelity)
        .expect("neutral validation");
    check.findings.extend(
        InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation"),
    );
    let errors: Vec<_> = check
        .findings
        .iter()
        .filter(|finding| finding.severity >= Severity::Error)
        .collect();
    assert!(errors.is_empty(), "validation errors: {errors:#?}");
}

fn synthetic_idw_bytes(schema: u32) -> Vec<u8> {
    idw_with(schema, vault_references(), Vec::new())
}

fn vault_references() -> Vec<u8> {
    utf16le_bytes(&[
        r"C:\Vault\Chassis\bracket.ipt",
        r"C:\Vault\Chassis\frame.iam",
    ])
}

fn idw_with(schema: u32, refs: Vec<u8>, extra: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    let dummy_rec = ([0x71; 16], vec![0_u8; 8]);
    let rse = companion_rse_streams(
        schema,
        &[
            CompanionSegmentSpec {
                display_name: "DlDocDcSegment",
                segment_id: [0x61; 16],
                type_name: "DlDocDcSegmentType",
                version: 19,
                records: std::slice::from_ref(&dummy_rec),
            },
            CompanionSegmentSpec {
                display_name: "DlSheetDcSegment",
                segment_id: [0x62; 16],
                type_name: "DlSheetDcSegmentType",
                version: 19,
                records: std::slice::from_ref(&dummy_rec),
            },
        ],
    );
    let summary = property_set_stream(
        SUMMARY_INFORMATION,
        &[
            (2, "Bracket Assembly Drawing"),
            (4, "Ada Lovelace"),
            (9, "Rev C"),
            (18, "Autodesk Inventor 2025"),
        ],
    );
    let doc_summary = property_set_stream(DOCUMENT_SUMMARY_INFORMATION, &[(2, "Mechanical")]);
    let design_tracking = property_set_stream(
        FMTID_DESIGN_TRACKING,
        &[
            (5, "DRW-10042"),
            (7, "Chassis Project"),
            (29, "Main mounting bracket production drawing"),
            (31, "{BBF9FDF1-52DC-11D0-8C04-0800090BE8EC}"),
            (32, "Drawing"),
            (67, "Inventor 2025.2"),
        ],
    );
    let control = property_set_stream(FMTID_DESIGN_TRACKING_CONTROL, &[(22, "29.2.21500.0")]);

    let mut owned: Vec<(String, Vec<u8>)> = rse;
    owned.push(("\u{5}SummaryInformation".to_owned(), summary));
    owned.push(("\u{5}DocumentSummaryInformation".to_owned(), doc_summary));
    owned.push((
        "\u{5}Design Tracking Properties".to_owned(),
        design_tracking,
    ));
    owned.push(("\u{5}Design Tracking Control".to_owned(), control));
    owned.push(("RSeStorage/RefdFiles/Ref0".to_owned(), refs));
    owned.extend(extra);
    let refs_slice: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    build_cfb(INVENTOR_DRAWING_CLASS, &refs_slice)
}

fn synthetic_ipn_bytes(schema: u32) -> Vec<u8> {
    let dummy_rec = ([0x81; 16], vec![0_u8; 8]);
    let rse = companion_rse_streams(
        schema,
        &[
            CompanionSegmentSpec {
                display_name: "DxDocDcSegment",
                segment_id: [0x71; 16],
                type_name: "DxDocDcSegmentType",
                version: 19,
                records: std::slice::from_ref(&dummy_rec),
            },
            CompanionSegmentSpec {
                display_name: "IpnStoryboardSegment",
                segment_id: [0x72; 16],
                type_name: "IpnStoryboardSegmentType",
                version: 19,
                records: std::slice::from_ref(&dummy_rec),
            },
        ],
    );
    let summary = property_set_stream(
        SUMMARY_INFORMATION,
        &[
            (2, "Gearbox Exploded View"),
            (4, "Grace Hopper"),
            (9, "Rev B"),
            (18, "Autodesk Inventor 2025"),
        ],
    );
    let design_tracking = property_set_stream(
        FMTID_DESIGN_TRACKING,
        &[
            (5, "IPN-20099"),
            (7, "Drivetrain Assembly"),
            (29, "Service manual exploded storyboard"),
            (31, "{76283A80-50DD-11D3-A7E3-00C04F79D7BC}"),
            (32, "Presentation"),
            (67, "Inventor 2025.2"),
        ],
    );
    let control = property_set_stream(FMTID_DESIGN_TRACKING_CONTROL, &[(22, "29.2.21500.0")]);
    let refs = utf16le_bytes(&[r"C:\Vault\Drivetrain\gearbox.iam"]);

    let mut owned: Vec<(String, Vec<u8>)> = rse;
    owned.push(("\u{5}SummaryInformation".to_owned(), summary));
    owned.push((
        "\u{5}Design Tracking Properties".to_owned(),
        design_tracking,
    ));
    owned.push(("\u{5}Design Tracking Control".to_owned(), control));
    owned.push(("RSeStorage/RefdFiles/Ref0".to_owned(), refs));
    let refs_slice: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    build_cfb(INVENTOR_PRESENTATION_CLASS, &refs_slice)
}

fn external_paths(decoded: &cadmpeg_ir::codec::DecodeResult) -> Vec<&str> {
    decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .filter_map(|def| match &def.storage {
            Storage::External(doc) => doc
                .path
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            _ => None,
        })
        .collect()
}

#[test]
fn a_long_reference_stream_states_the_models_after_its_first_bytes() {
    let mut refs = vec![0_u8; 2 << 20];
    refs.extend(utf16le_bytes(&[r"C:\Vault\late.ipt"]));
    refs.extend_from_slice(b"D:\\ascii name.IAM  \0.ipt\0notes.txt\0");
    let decoded = InventorCodec
        .decode(
            &mut std::io::Cursor::new(&idw_with(31, refs, Vec::new())),
            &DecodeOptions::default(),
        )
        .expect("idw decode");
    assert_eq!(
        external_paths(&decoded),
        [r"C:\Vault\late.ipt", r"D:\ascii name.IAM"]
    );
}

/// The external models, the names that the note of each
/// `reference.name-assumed` loss quotes, and the number of
/// `reference.name-unread` losses.
fn reference_names(refs: Vec<u8>) -> (Vec<String>, Vec<Vec<String>>, usize) {
    let decoded = InventorCodec
        .decode(
            &mut std::io::Cursor::new(&idw_with(31, refs, Vec::new())),
            &DecodeOptions::default(),
        )
        .expect("idw decode");
    let losses = |code: InventorLossCode| {
        let losses = decoded.report().losses.iter();
        losses.filter(move |loss| loss.code == code.kind())
    };
    let assumed = losses(InventorLossCode::ReferenceNameAssumed)
        .map(|loss| quoted_names(&loss.message))
        .collect();
    let unread = losses(InventorLossCode::ReferenceNameUnread).count();
    let models = external_paths(&decoded)
        .into_iter()
        .map(str::to_owned)
        .collect();
    validate_neutral_and_native(decoded);
    (models, assumed, unread)
}

#[test]
fn a_reference_name_that_can_start_or_end_elsewhere_is_reported() {
    let (models, assumed, unread) = reference_names(utf16le_bytes(&["part.ipt", "frame.iam"]));
    assert_eq!(models, ["part.ipt", "frame.iam"]);
    assert_eq!((assumed.len(), unread), (0, 0));

    let (models, assumed, unread) =
        reference_names(utf16le_bytes(&["Gehäuse.ipt", "R&D.iam", "part.ipt"]));
    assert_eq!(models, ["use.ipt", "D.iam", "part.ipt"]);
    assert_eq!((assumed, unread), (vec![models[..2].to_vec()], 0));

    let (models, assumed, unread) =
        reference_names(utf16le_bytes(&["Gehäuseä.ipt", "筐体.iam", "part.ipt"]));
    assert_eq!(models, ["part.ipt"]);
    assert_eq!((assumed.len(), unread), (0, 1));

    let (models, assumed, unread) =
        reference_names(utf16le_bytes(&["ä&USE.ipt", "part.ipt", "use.ipt"]));
    assert_eq!(models, ["USE.ipt", "part.ipt"]);
    assert_eq!((assumed.len(), unread), (0, 0));
}

/// The u16 count of the name is 49, which is `1`. In the name, `(` is 40 and has
/// 40 characters after it.
#[test]
fn the_note_of_an_assumed_reference_name_holds_the_stored_name() {
    let stored = format!("plate000({:a<36}.ipt", "");
    assert_eq!(stored.len(), 49);
    let (models, assumed, unread) = reference_names(utf16le_bytes(&[&format!("1{stored}")]));
    assert_eq!(models, [format!("1{stored}")]);
    assert_eq!((assumed.len(), unread), (1, 0));
    assert!(assumed[0].contains(&stored), "{assumed:?}");
}

/// A name has 131 characters. In the crafted names, each character whose
/// position allows it equals the number of characters after it, so a name has
/// more than 5000 bytes of readings.
#[test]
fn the_readings_of_reference_names_are_charged_as_retained_bytes() {
    let crafted: String = (5..=122_u8)
        .rev()
        .map(|rest| match char::from(rest) {
            ch if ch.is_ascii_alphanumeric() || r"_-./\: ()".contains(ch) => ch,
            _ => 'a',
        })
        .collect();
    let plain = "_".repeat(crafted.len());
    let decode = |stem: &str| {
        let names: Vec<String> = (0..300).map(|n| format!("{n:07}x{stem}a.ipt")).collect();
        let refs = names.join("\0").into_bytes();
        let mut options = DecodeOptions::default();
        options.policy.limits.max_retained_bytes = 1 << 20;
        InventorCodec.decode(
            &mut std::io::Cursor::new(&idw_with(31, refs, Vec::new())),
            &options,
        )
    };
    let decoded = decode(&plain).expect("the names fit the limit");
    assert_eq!(external_paths(&decoded).len(), 300);
    assert!(matches!(
        decode(&crafted),
        Err(DecodeFailure::Codec(CodecError::ResourceLimit(limit)))
            if limit.dimension == ResourceDimension::RetainedBytes
                && limit.operation == "retain Inventor reference name"
    ));
}

/// The u32 value 50 after the text is `2` and a NUL unit, and the value 58 is `:`.
#[test]
fn a_reference_name_with_a_value_directly_after_it_is_unread() {
    let texts = [
        ("part.ipt2", 1),
        ("Gehäuse.ipt2", 1),
        ("part.ipt:", 1),
        ("part.ipt:12", 0),
    ];
    for (text, expected) in texts {
        let (models, assumed, unread) = reference_names(utf16le_bytes(&[text]));
        assert_eq!((models.len(), assumed.len()), (0, 0), "{text}");
        assert_eq!(unread, expected, "{text}");
    }
}

#[test]
fn a_reference_stream_that_does_not_open_is_given_up_by_name() {
    let mut bytes = synthetic_idw_bytes(31);
    cadmpeg_test_support::compound::break_stream_chain(&mut bytes, "Ref0");
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("idw decode");
    assert!(external_paths(&decoded).is_empty());
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss
                    .provenance
                    .as_ref()
                    .and_then(|provenance| provenance.source_stream())
                    .is_some_and(|stream| stream.as_str() == "inventor:RSeStorage/RefdFiles/Ref0")
        }),
        "{:#?}",
        decoded.report().losses
    );
}

#[test]
fn property_sets_that_disagree_on_the_category_are_reported() {
    let second = property_set_stream(DOCUMENT_SUMMARY_INFORMATION, &[(2, "Electrical")]);
    let bytes = idw_with(
        31,
        vault_references(),
        vec![("\u{5}SecondSummary".to_owned(), second)],
    );
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("idw decode");
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::InventorLossCode::MetadataPropertyConflict.kind()
    }));
}

#[test]
fn idw_drawing_detects_inspects_decodes_and_validates() {
    let bytes = synthetic_idw_bytes(31);
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &bytes),
        Confidence::High
    );

    let summary = InventorCodec
        .inspect(
            &mut std::io::Cursor::new(&bytes),
            &InspectOptions::default(),
        )
        .expect("idw inspect");
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "inventor:idw");
    assert_eq!(primary.admission(), &Admission::Admitted);
    assert_eq!(
        primary.declared().get("document_kind").map(String::as_str),
        Some("drawing")
    );
    assert_eq!(
        primary.declared().get("root_clsid").map(String::as_str),
        Some("{bbf9fdf1-52dc-11d0-8c04-0800090be8ec}")
    );
    assert!(summary.notes.iter().any(|note| note.contains(".idw")));

    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("idw decode");
    assert_eq!(summary.dialects(), decoded.report().dialects());
    let source = decoded.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.attributes["document_kind"], "drawing");
    assert_eq!(source.attributes["title"], "Bracket Assembly Drawing");
    assert_eq!(source.attributes["author"], "Ada Lovelace");
    assert_eq!(source.attributes["revision"], "Rev C");
    assert_eq!(source.attributes["part_number"], "DRW-10042");
    assert_eq!(source.attributes["project"], "Chassis Project");
    assert_eq!(
        source.attributes["description"],
        "Main mounting bracket production drawing"
    );
    assert_eq!(
        source.attributes["creating_application"],
        "Autodesk Inventor 2025"
    );
    assert_eq!(source.attributes["last_updated_with"], "Inventor 2025.2");
    assert_eq!(source.attributes["build_version"], "29.2.21500.0");
    assert_eq!(source.attributes["created_by_version"], "24.2.1");
    assert_eq!(source.attributes["saved_by_version"], "25.2.1");
    assert_eq!(
        source.attributes["root_clsid"],
        "{bbf9fdf1-52dc-11d0-8c04-0800090be8ec}"
    );
    assert_eq!(source.attributes["drawing_segment_count"], "2");
    assert!(source.attributes["referenced_models"].contains("bracket.ipt"));
    assert!(source.attributes["referenced_models"].contains("frame.iam"));

    assert_eq!(
        external_paths(&decoded),
        vec![
            r"C:\Vault\Chassis\bracket.ipt",
            r"C:\Vault\Chassis\frame.iam"
        ]
    );

    let losses = &decoded.report().losses;
    assert!(
        losses
            .iter()
            .any(|l| l.code == InventorLossCode::DrawingViewsNotTransferred.kind()),
        "expected DrawingViewsNotTransferred: {losses:#?}"
    );
    assert!(
        losses
            .iter()
            .any(|l| l.code == InventorLossCode::DrawingModelsExternal.kind()),
        "expected DrawingModelsExternal: {losses:#?}"
    );
    assert!(
        losses
            .iter()
            .all(|l| l.code != InventorLossCode::GeometryKernelCarrierNotTransferred.kind()),
        "idw must not emit blocking part-carrier loss: {losses:#?}"
    );
    assert!(
        losses
            .iter()
            .all(|l| l.code != InventorLossCode::SourceDialectUnverified.kind()),
        "admitted idw must not emit SourceDialectUnverified: {losses:#?}"
    );

    validate_neutral_and_native(decoded);

    let depth_summary = cadmpeg_test_support::depth::assert_geometry_agrees_with_full(
        &InventorCodec,
        &[("idw", bytes)],
    );
    assert_eq!(depth_summary.cut, 1);
}

#[test]
fn ipn_presentation_detects_inspects_decodes_and_validates() {
    let bytes = synthetic_ipn_bytes(31);
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &bytes),
        Confidence::High
    );

    let summary = InventorCodec
        .inspect(
            &mut std::io::Cursor::new(&bytes),
            &InspectOptions::default(),
        )
        .expect("ipn inspect");
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "inventor:ipn");
    assert_eq!(primary.admission(), &Admission::Admitted);
    assert_eq!(
        primary.declared().get("document_kind").map(String::as_str),
        Some("presentation")
    );
    assert_eq!(
        primary.declared().get("root_clsid").map(String::as_str),
        Some("{76283a80-50dd-11d3-a7e3-00c04f79d7bc}")
    );
    assert!(summary.notes.iter().any(|note| note.contains(".ipn")));

    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("ipn decode");
    assert_eq!(summary.dialects(), decoded.report().dialects());
    let source = decoded.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.attributes["document_kind"], "presentation");
    assert_eq!(source.attributes["title"], "Gearbox Exploded View");
    assert_eq!(source.attributes["author"], "Grace Hopper");
    assert_eq!(source.attributes["revision"], "Rev B");
    assert_eq!(source.attributes["part_number"], "IPN-20099");
    assert_eq!(source.attributes["project"], "Drivetrain Assembly");
    assert_eq!(
        source.attributes["description"],
        "Service manual exploded storyboard"
    );
    assert_eq!(source.attributes["created_by_version"], "24.2.1");
    assert_eq!(source.attributes["saved_by_version"], "25.2.1");
    assert_eq!(source.attributes["presentation_segment_count"], "2");
    assert_eq!(
        source.attributes["referenced_models"],
        r"C:\Vault\Drivetrain\gearbox.iam"
    );

    let external_paths: Vec<&str> = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .filter_map(|def| match &def.storage {
            Storage::External(doc) => doc
                .path
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            _ => None,
        })
        .collect();
    assert_eq!(external_paths, vec![r"C:\Vault\Drivetrain\gearbox.iam"]);

    let losses = &decoded.report().losses;
    assert!(
        losses
            .iter()
            .any(|l| l.code == InventorLossCode::PresentationTweaksNotTransferred.kind()),
        "expected PresentationTweaksNotTransferred: {losses:#?}"
    );
    assert!(
        losses
            .iter()
            .any(|l| l.code == InventorLossCode::PresentationModelsExternal.kind()),
        "expected PresentationModelsExternal: {losses:#?}"
    );
    assert!(
        losses
            .iter()
            .all(|l| l.code != InventorLossCode::GeometryKernelCarrierNotTransferred.kind()),
        "ipn must not emit blocking part-carrier loss: {losses:#?}"
    );
    assert!(
        losses
            .iter()
            .all(|l| l.code != InventorLossCode::SourceDialectUnverified.kind()),
        "admitted ipn must not emit SourceDialectUnverified: {losses:#?}"
    );

    validate_neutral_and_native(decoded);

    let depth_summary = cadmpeg_test_support::depth::assert_geometry_agrees_with_full(
        &InventorCodec,
        &[("ipn", bytes)],
    );
    assert_eq!(depth_summary.cut, 1);
}

#[test]
fn idw_and_ipn_with_foreign_rse_schema_keep_companion_dialect_unverified() {
    for (bytes, expected_id) in [
        (synthetic_idw_bytes(12), "inventor:idw"),
        (synthetic_ipn_bytes(12), "inventor:ipn"),
    ] {
        let decoded = InventorCodec
            .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
            .expect("foreign-schema companion decodes");
        let primary = decoded.report().dialects().expect("dialects").primary();
        assert_eq!(primary.dialect().as_str(), expected_id);
        assert!(matches!(primary.admission(), Admission::Unverified { .. }));
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|l| l.code == InventorLossCode::SourceDialectUnverified.kind()));
    }
}

#[test]
fn companion_detection_and_classification_work_via_clsid_properties_and_stream_markers() {
    // 1. Minimal .idw with drawing root CLSID + Design Tracking Properties (no RSeStorage).
    let idw_props = property_set_stream(FMTID_DESIGN_TRACKING, &[(5, "D-01"), (29, "Minimal IDW")]);
    let minimal_idw = build_cfb(
        INVENTOR_DRAWING_CLASS,
        &[("\u{5}Design Tracking Properties", &idw_props)],
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &minimal_idw),
        Confidence::High
    );
    let decoded_idw = InventorCodec
        .decode(
            &mut std::io::Cursor::new(&minimal_idw),
            &DecodeOptions::default(),
        )
        .expect("minimal idw decodes");
    assert_eq!(
        decoded_idw
            .report()
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "inventor:idw"
    );

    // 2. Minimal .ipn with presentation root CLSID + Presentation stream (no RSeStorage).
    let minimal_ipn = build_cfb(
        INVENTOR_PRESENTATION_CLASS,
        &[("Presentation/Storyboards", b"synthetic")],
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &minimal_ipn),
        Confidence::High
    );
    let decoded_ipn = InventorCodec
        .decode(
            &mut std::io::Cursor::new(&minimal_ipn),
            &DecodeOptions::default(),
        )
        .expect("minimal ipn decodes");
    assert_eq!(
        decoded_ipn
            .report()
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "inventor:ipn"
    );

    // 3. Zero CLSID + RSeStorage + Design Tracking Document Subtype GUID selects ipn.
    let ipn_subtype = property_set_stream(
        FMTID_DESIGN_TRACKING,
        &[(31, "{76283A80-50DD-11D3-A7E3-00C04F79D7BC}")],
    );
    let subtype_ipn = build_cfb(
        CompoundClassId::from_guid(0, 0, 0, [0; 8]),
        &[
            ("RSeStorage/Placeholder", b"rse"),
            ("\u{5}Design Tracking Properties", &ipn_subtype),
        ],
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &subtype_ipn),
        Confidence::High
    );
    let decoded_subtype = InventorCodec
        .decode(
            &mut std::io::Cursor::new(&subtype_ipn),
            &DecodeOptions::default(),
        )
        .expect("subtype ipn decodes");
    assert_eq!(
        decoded_subtype
            .report()
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "inventor:ipn"
    );

    // 4. Zero CLSID + RSeStorage/DLDoc stream marker selects idw.
    let marker_idw = build_cfb(
        CompoundClassId::from_guid(0, 0, 0, [0; 8]),
        &[("RSeStorage/DLDoc", b"drawing")],
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &marker_idw),
        Confidence::High
    );
    let decoded_marker = InventorCodec
        .decode(
            &mut std::io::Cursor::new(&marker_idw),
            &DecodeOptions::default(),
        )
        .expect("marker idw decodes");
    assert_eq!(
        decoded_marker
            .report()
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "inventor:idw"
    );
}

#[test]
fn ipt_and_iam_classification_and_container_only_depth_do_not_regress() {
    let ipt = primary_envelope_fixture();
    let ipt_decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&ipt), &DecodeOptions::default())
        .expect("ipt decodes");
    assert_eq!(
        ipt_decoded
            .report()
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "inventor:cfb3-rse31-meta8"
    );
    assert_eq!(
        ipt_decoded
            .ir()
            .source
            .as_ref()
            .expect("source metadata")
            .attributes["document_kind"],
        "part"
    );

    let iam = primary_envelope_fixture_with_amdc_design_version(
        &acis_sphere_kernel_stream(21_800),
        &[([0x39; 16], vec![0x27; 24])],
        18,
    );
    let iam_decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&iam), &DecodeOptions::default())
        .expect("iam decodes");
    assert_eq!(
        iam_decoded
            .report()
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "inventor:cfb3-rse31-meta8"
    );
    assert_eq!(
        iam_decoded
            .ir()
            .source
            .as_ref()
            .expect("source metadata")
            .attributes["document_kind"],
        "assembly"
    );

    // Container-only decode on .idw omits non-container drawing losses and external definitions.
    let idw = synthetic_idw_bytes(31);
    let container_only = InventorCodec
        .decode(
            &mut std::io::Cursor::new(&idw),
            &DecodeOptions {
                demand: DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("idw container-only decodes");
    assert!(container_only.report().container_only());
    assert!(container_only.ir().model.product_definitions.is_empty());
    assert!(container_only
        .report()
        .losses
        .iter()
        .all(|l| l.code != InventorLossCode::DrawingViewsNotTransferred.kind()));
}

#[test]
fn ole2_disambiguation_rejects_solidworks_solidedge_ironcad_alibre_and_generic_cfb() {
    let zero_clsid = CompoundClassId::from_guid(0, 0, 0, [0; 8]);
    let solidedge_clsid = CompoundClassId::from_guid(
        0x23c5_2e80,
        0x4698,
        0x11ce,
        [0xb3, 0x07, 0x08, 0x00, 0x36, 0x3a, 0x1e, 0x02],
    );
    let ironcad_clsid = CompoundClassId::from_guid(
        0x0002_c52b,
        0x0000,
        0x0000,
        [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    );

    let solidworks = build_cfb(
        zero_clsid,
        &[
            ("ISolidWorksInformation", b"sw"),
            ("Header2", b"hdr"),
            ("DWG/DWG_HEADER", b"dwg"),
            ("SheetPreviews/SheetNames", b"sheets"),
        ],
    );
    let solidedge = build_cfb(
        solidedge_clsid,
        &[
            ("JSitesList", b"sites"),
            ("PSMroots", b"roots"),
            ("JDraftViewerInfo/JDraftDocumentInfo", b"dft"),
        ],
    );
    let ironcad = build_cfb(
        ironcad_clsid,
        &[
            ("Shape Data", b"shape"),
            ("Document Data", b"doc"),
            ("Brep Data", b"brep"),
        ],
    );
    let alibre = build_cfb(
        zero_clsid,
        &[("AlibreData", b"alibre"), ("Design", b"acis")],
    );
    let generic_office = build_cfb(
        zero_clsid,
        &[
            ("\u{5}SummaryInformation", b"summary"),
            ("WordDocument", b"doc"),
        ],
    );
    // Part/Assembly CLSID without RSeStorage is also rejected (only RSeStorage or
    // corroborated companion drawing/presentation CLSID is accepted).
    let orphan_part_clsid = build_cfb(INVENTOR_PART_CLASS, &[("WordDocument", b"not-inventor")]);
    let orphan_asm_clsid = build_cfb(
        INVENTOR_ASSEMBLY_CLASS,
        &[("WordDocument", b"not-inventor")],
    );

    for (label, bytes) in [
        ("SolidWorks", &solidworks),
        ("Solid Edge", &solidedge),
        ("IronCAD", &ironcad),
        ("Alibre", &alibre),
        ("Generic Office", &generic_office),
        ("Orphan Part CLSID", &orphan_part_clsid),
        ("Orphan Assembly CLSID", &orphan_asm_clsid),
    ] {
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&InventorCodec, bytes),
            Confidence::No,
            "{label} CFB must not be detected as Inventor"
        );
    }
}
