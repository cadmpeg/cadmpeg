// SPDX-License-Identifier: Apache-2.0
#[test]
fn xml_scrub_preserves_every_other_stream_byte() {
    let xml = br#"<Properties xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><property name="Finish" pid="2"><v:lpstr>Blue</v:lpstr></property></Properties>"#;
    let mut padded = xml.to_vec();
    padded.resize(4096, b' ');
    let source =
        crate::test_support::container::compound_with_stream("ISolidWorksInformation", &padded);
    let (output, report) = crate::scrub::scrub(&source).unwrap();
    let start = source
        .windows(4)
        .position(|bytes| bytes == b"Blue")
        .unwrap();
    assert_eq!(&output[start..start + 4], b"    ");
    assert_eq!(&output[..start], &source[..start]);
    assert_eq!(&output[start + 4..], &source[start + 4..]);
    assert_eq!(report.changed.len(), 1);
    assert!(!report.clean);
}

#[test]
fn reference_and_preview_carriers_stay_unchecked() {
    for name in ["ExternalReferences", "Preview"] {
        let source =
            crate::test_support::container::compound_with_stream(name, b"C:/models/part.sldprt");
        let (output, report) = crate::scrub::scrub(&source).unwrap();
        assert_eq!(output, source);
        assert!(!report.clean);
        assert!(report.unchecked.iter().any(|entry| entry.starts_with(name)));
    }
}

#[test]
fn scrub_with_policy_enforces_caller_input_limit() {
    let source =
        crate::test_support::container::compound_with_stream("Preview", b"C:/models/part.sldprt");
    let policy = cadmpeg_core::decode::DecodePolicy {
        limits: cadmpeg_core::decode::ResourceLimits {
            max_input_bytes: 8,
            ..cadmpeg_core::decode::ResourceLimits::service()
        },
    };
    let err = crate::scrub::scrub_with_policy(&source, &policy).unwrap_err();
    assert!(
        matches!(
            err,
            cadmpeg_core::CodecError::ResourceLimit(info)
                if info.dimension == cadmpeg_core::decode::ResourceDimension::InputBytes
                    && info.limit == 8
        ),
        "{err}"
    );
}
