// SPDX-License-Identifier: Apache-2.0
//! Validation tests for source-image-compacted Fusion native namespaces.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::native_fixture::f3d_native_mut;
use crate::F3dCodec;

#[test]
fn compacted_validation_with_source_image_still_rejects_surviving_errors() {
    let source = include_bytes!("../../../tests/golden/fixtures/design_sketch_constraints.f3d");
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(source.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("default F3D decode");
    let (mut ir, _, fidelity) = decoded.into_parts();
    assert!(
        fidelity
            .retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
            .and_then(|record| record.data())
            .is_some(),
        "default decode retains inline source_image"
    );
    let namespace = ir.native.namespace("f3d").expect("f3d native namespace");
    assert!(
        crate::native::F3dNative::is_namespace_compacted(namespace),
        "default decode produces a compacted namespace"
    );

    let duplicate_id = {
        let mut native = f3d_native_mut(&mut ir);
        let mut duplicate = native
            .design_entity_headers
            .first()
            .expect("retained Design entity header")
            .clone();
        duplicate.id.push_str("-duplicate");
        duplicate.entity_id = crate::records::identity::DesignEntityId::from_parts(
            "duplicate",
            duplicate.entity_id.suffix(),
        );
        let id = duplicate.entity_id.clone();
        native.design_entity_headers.push(duplicate);
        id
    };

    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native_with_source(ctx, &ir, Some(&fidelity))
            .expect("validate compacted native namespace with retained source image")
    });
    assert!(
        findings.iter().any(|finding| {
            finding.severity == cadmpeg_ir::report::Severity::Error
                && finding.check == cadmpeg_ir::report::check::Check::NativeLinks
                && finding.entity.as_deref() == Some(duplicate_id.as_str())
                && finding.message.contains("entity suffix is duplicated")
        }),
        "expected duplicate entity suffix error on compacted CADIR with source_image, got {findings:#?}"
    );
}

#[test]
fn compacted_validation_requires_inline_source_image_to_skip_omitted_checks() {
    let source = include_bytes!("../../../tests/golden/fixtures/design_sketch_constraints.f3d");
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(source.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("default F3D decode");
    let (ir, _, fidelity) = decoded.into_parts();
    let namespace = ir.native.namespace("f3d").expect("f3d native namespace");
    assert!(crate::native::F3dNative::is_namespace_compacted(namespace));

    // None and Digest-only stubs do not grant compaction skips.
    assert!(!crate::validate::has_retained_source_image(None));
    assert!(crate::validate::has_retained_source_image(Some(&fidelity)));
    let mut digest_only = fidelity.clone();
    let sha = digest_only
        .retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
        .expect("source_image")
        .sha256();
    let len = digest_only
        .retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
        .expect("source_image")
        .byte_len();
    digest_only.remove_retained_record(crate::ids::FILE_SOURCE_IMAGE_ID);
    digest_only
        .insert_retained_record(
            cadmpeg_ir::ids::UnknownId::try_from(crate::ids::FILE_SOURCE_IMAGE_ID.to_owned())
                .expect("source image id"),
            cadmpeg_ir::source_fidelity::RetainedSourceRecord::from_bytes(
                "file:source-image",
                0,
                cadmpeg_ir::source_fidelity::RetainedBytes::Digest {
                    byte_len: len,
                    sha256: cadmpeg_ir::hash::digest::Sha256Digest::try_from(sha)
                        .expect("sha256 digest"),
                },
            )
            .expect("digest-only record"),
        )
        .expect("insert digest-only record");
    assert!(!crate::validate::has_retained_source_image(Some(
        &digest_only
    )));

    // Mutate a compacted namespace that omits never-linked source-backed arenas:
    // with inline source_image, validate_native_with_source skips omitted-arena
    // checks; without source_image (or with a digest-only stub), it runs all checks.
    let mut without_source = ir;
    without_source
        .native
        .namespace_mut(cadmpeg_ir::codec_id!("f3d"))
        .arenas_mut()
        .retain(|name, _| !crate::native::F3dNative::is_never_linked_source_backed(name.as_str()));
    let ns_no_source = without_source
        .native
        .namespace("f3d")
        .expect("f3d native namespace");
    assert!(crate::native::F3dNative::is_namespace_compacted(
        ns_no_source
    ));
    let findings_no_source = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native_with_source(ctx, &without_source, None)
            .expect("validate without source image")
    });
    let findings_digest_only = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native_with_source(ctx, &without_source, Some(&digest_only))
            .expect("validate with digest-only source image")
    });
    let findings_with_source = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native_with_source(ctx, &without_source, Some(&fidelity))
            .expect("validate with source image")
    });
    assert_eq!(findings_no_source, findings_digest_only);
    assert!(
        findings_no_source
            .iter()
            .any(|f| f.severity == cadmpeg_ir::report::Severity::Error),
        "expected error when omitted arenas are validated without source_image, got {findings_no_source:#?}"
    );
    assert!(
        findings_with_source
            .iter()
            .all(|f| f.severity != cadmpeg_ir::report::Severity::Error),
        "expected no error when omitted arenas are skipped with inline source_image, got {findings_with_source:#?}"
    );
}
