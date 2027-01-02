// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::scan::{ManualClock, ScanLimits, StopReason};

fn scan_with_defaults(source: &[u8]) -> cadmpeg_core::scan::DesignScan {
    crate::scan_design(
        View::over_retained(source),
        ScanLimits::default(),
        &ManualClock::default(),
    )
}

#[test]
fn scan_registry_unrecognized_input_keeps_census_unstarted() {
    let scan = scan_with_defaults(b"unrecognized source");
    assert_eq!(scan.stop_reason, Some(StopReason::Unrecognized));
    assert!(scan.census.is_none());
    // The 19 bytes are read for the prefix and again for the whole input.
    assert_eq!(scan.bytes_read, 38);
}

#[test]
fn scan_registry_cancellation_precedes_detection() {
    let clock = ManualClock::default();
    clock.cancel();
    let scan = crate::scan_design(
        View::over_retained(b"source"),
        ScanLimits::default(),
        &clock,
    );
    assert_eq!(scan.stop_reason, Some(StopReason::Cancelled));
    assert_eq!(scan.bytes_read, 0);
}

#[cfg(feature = "step")]
#[test]
fn scan_design_as_selects_the_named_reader() {
    let forced = crate::forced_input("step").expect("registry loads");
    let crate::ForcedInput::Codec(step) = forced.expect("step name") else {
        panic!("step is a native reader");
    };
    let scan = crate::scan_design_as(
        View::over_retained(b"unrecognized source"),
        ScanLimits::default(),
        &ManualClock::default(),
        step,
    );
    assert_eq!(scan.format.as_deref(), Some("step"));
    assert!(matches!(scan.stop_reason, Some(StopReason::Unsupported(_))));
    assert!(scan.census.is_none());
}

#[cfg(feature = "step")]
#[test]
fn scan_registry_unsupported_reader_does_not_decode() {
    let bytes = b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA; deliberately unreadable geometry";
    let scan = scan_with_defaults(bytes);
    assert_eq!(scan.format.as_deref(), Some("step"));
    assert!(matches!(scan.stop_reason, Some(StopReason::Unsupported(_))));
    assert!(scan.census.is_none());
    assert_eq!(scan.bytes_read, u64::try_from(bytes.len()).unwrap());
}

#[test]
fn scan_registry_unclaimed_compound_is_unrecognized() {
    let bytes = cadmpeg_test_support::compound::compound_fixture();
    let scan = scan_with_defaults(&bytes);
    assert_eq!(scan.stop_reason, Some(StopReason::Unrecognized));
    assert!(scan.census.is_none());
}

#[test]
fn scan_registry_neutral_reader_is_unsupported() {
    let scan = scan_with_defaults(b"{}");
    assert_eq!(scan.format.as_deref(), Some("cadir"));
    assert!(matches!(scan.stop_reason, Some(StopReason::Unsupported(_))));
    assert!(scan.census.is_none());
}

#[cfg(feature = "fcstd")]
fn compressed_listing(name: &str, xml: &[u8]) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file(
            name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .expect("member");
    archive.write_all(xml).expect("XML");
    archive.finish().expect("directory").into_inner()
}

#[cfg(feature = "fcstd")]
#[test]
fn scan_registry_freecad_detection_uses_listing_without_expansion() {
    let mut xml = br#"<Document SchemaVersion="4">"#.to_vec();
    xml.extend_from_slice(&[b' '; 4096]);
    xml.extend_from_slice(b"</Document>");
    scan_compressed_listing_without_payload("Document.xml", &xml, "fcstd");
}

#[cfg(feature = "fcstd")]
fn scan_compressed_listing_without_payload(name: &str, xml: &[u8], format: &str) {
    let source = compressed_listing(name, xml);
    let scan = |source_bytes| {
        crate::scan_design(
            View::over_retained(&source),
            ScanLimits {
                source_bytes,
                expanded_bytes: 0,
                ..ScanLimits::default()
            },
            &ManualClock::default(),
        )
    };
    let named = scan(ScanLimits::default().source_bytes);
    assert_eq!(named.format.as_deref(), Some(format));
    assert!(matches!(
        named.stop_reason,
        Some(StopReason::Unsupported(_))
    ));
    assert!(named.census.is_none());
    let refused = scan(64);
    assert_eq!(refused.format, None);
    assert_eq!(refused.stop_reason, Some(StopReason::SourceBytes));
}

#[cfg(feature = "fcstd")]
#[test]
fn scan_registry_prefixed_zip_detection_keeps_payload_unexpanded() {
    let mut source = b"executable prefix".to_vec();
    source.extend(compressed_listing(
        "Document.xml",
        br#"<Document SchemaVersion="4"/>"#,
    ));
    let scan = crate::scan_design(
        View::over_retained(&source),
        ScanLimits {
            expanded_bytes: 0,
            ..ScanLimits::default()
        },
        &ManualClock::default(),
    );
    assert_eq!(scan.format.as_deref(), Some("fcstd"));
    assert!(matches!(scan.stop_reason, Some(StopReason::Unsupported(_))));
    assert!(scan.census.is_none());
}

#[test]
fn a_zip_scan_names_the_format_that_the_loader_resolves() {
    let catalog = crate::InputCatalog::with_builtins();
    for names in [
        &["eModel"][..],
        &["document.json", "container.json"],
        &["ISO-10303.p21"],
        &["layers/root.usdc"],
        &["Breps.BlobParts/a.smbh"],
        &["document.json"],
        &["container.json", "readme.txt"],
    ] {
        let members: Vec<(&str, &[u8])> =
            names.iter().map(|name| (*name, &b"payload"[..])).collect();
        let source = cadmpeg_test_support::zip_fixture::stored_archive(&members);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, prefix) =
            DecodeContext::from_root_bytes(&source, &arena, &policy).expect("context");
        let loaded = match catalog.resolve_seekable_source(
            &ctx,
            prefix,
            &mut std::io::Cursor::new(&source),
            None,
        ) {
            Ok(crate::ResolvedSource::Native { codec, .. }) => Some(codec.id().as_str().to_owned()),
            _ => None,
        };
        ctx.finish_session().expect("session");
        assert_eq!(scan_with_defaults(&source).format, loaded, "{names:?}");
    }
}

#[cfg(feature = "step")]
#[test]
fn scan_design_as_cancellation_precedes_unsupported() {
    let forced = crate::forced_input("step").expect("registry loads");
    let crate::ForcedInput::Codec(step) = forced.expect("step name") else {
        panic!("step is a native reader");
    };
    let clock = ManualClock::default();
    clock.cancel();
    let scan = crate::scan_design_as(
        View::over_retained(b"source"),
        ScanLimits::default(),
        &clock,
        step,
    );
    assert_eq!(scan.format.as_deref(), Some("step"));
    assert_eq!(scan.stop_reason, Some(StopReason::Cancelled));
    assert_eq!(scan.bytes_read, 0);
}
