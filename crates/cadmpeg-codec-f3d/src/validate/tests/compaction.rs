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
    let namespace = ir
        .native
        .namespace_any("f3d")
        .expect("f3d native namespace");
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
        crate::validate::validate_native_with_source(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &ir,
            Some(&fidelity),
        )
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
    let namespace = ir
        .native
        .namespace_any("f3d")
        .expect("f3d native namespace");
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
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .arenas_mut()
        .retain(|name, _| !crate::native::F3dNative::is_never_linked_source_backed(name.as_str()));
    let ns_no_source = without_source
        .native
        .namespace_any("f3d")
        .expect("f3d native namespace");
    assert!(crate::native::F3dNative::is_namespace_compacted(
        ns_no_source
    ));
    let findings_no_source = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native_with_source(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &without_source,
            None,
        )
        .expect("validate without source image")
    });
    let findings_digest_only = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native_with_source(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &without_source,
            Some(&digest_only),
        )
        .expect("validate with digest-only source image")
    });
    let findings_with_source = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native_with_source(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &without_source,
            Some(&fidelity),
        )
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

#[test]
fn compacted_validation_with_source_image_still_rejects_invalid_sketch_relations() {
    let source = include_bytes!("../../../tests/golden/fixtures/design_sketch_constraints.f3d");
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(source.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("default F3D decode");
    let (mut ir, _, fidelity) = decoded.into_parts();
    assert!(crate::native::F3dNative::is_namespace_compacted(
        ir.native
            .namespace_any("f3d")
            .expect("f3d native namespace")
    ));

    let mutated_id = {
        let mut native = f3d_native_mut(&mut ir);
        let relation = native
            .sketch_relations
            .first_mut()
            .expect("retained sketch relation");
        relation.owner_entity_id = match relation.owner_entity_id {
            Some(_) => None,
            None => cadmpeg_core::text::NonBlankString::new("invalid-owner"),
        };
        relation.id.clone()
    };

    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native_with_source(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &ir,
            Some(&fidelity),
        )
        .expect("validate compacted native namespace with retained source image")
    });
    assert!(
        findings.iter().any(|finding| {
            finding.severity == cadmpeg_ir::report::Severity::Error
                && finding.check == cadmpeg_ir::report::check::Check::ReferentialIntegrity
                && finding.entity.as_deref() == Some(mutated_id.as_str())
                && finding.message.contains("invalid owner or byte frame")
        }),
        "expected sketch relation owner error on compacted CADIR with source_image, got {findings:#?}"
    );
}

#[test]
fn compacted_pipe_validation_without_source_image_loads_and_reports_surviving_findings() {
    let archive = crate::test_support::pipe::Fixture::new(Default::default()).archive();
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(archive.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("default Pipe F3D decode");
    let (mut ir, _, fidelity) = decoded.into_parts();
    let namespace = ir
        .native
        .namespace_any("f3d")
        .expect("f3d native namespace");
    assert!(
        crate::native::F3dNative::is_namespace_compacted(namespace),
        "default Pipe decode produces a compacted namespace"
    );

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

    let findings_with_source = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native_with_source(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &ir,
            Some(&fidelity),
        )
        .expect("validate Pipe with source image")
    });
    assert!(
        findings_with_source.iter().all(|f| {
            f.rule.as_str() != "f3d/validate.fusion-native-namespace-does-not-match"
        }),
        "expected Pipe validation with inline source_image to load compacted namespace, got {findings_with_source:#?}"
    );

    // Drop the record header referenced by a surviving parameter owner so we
    // verify surviving-arena checks still run when validating a compacted Pipe
    // document without a sidecar.
    let mutated_owner_id = {
        let mut native = f3d_native_mut(&mut ir);
        let owner = native
            .design_parameter_owners
            .first()
            .expect("retained parameter owner");
        let target_index = owner.record_index();
        let owner_id = owner.id().to_owned();
        native
            .design_record_headers
            .retain(|header| header.record_index != target_index);
        owner_id
    };

    for (label, source_opt) in [("none", None), ("digest-only", Some(&digest_only))] {
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native_with_source(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                &ir,
                source_opt,
            )
            .expect("validate Pipe without inline source image")
        });
        assert!(
            findings.iter().all(|f| {
                f.rule.as_str() != "f3d/validate.fusion-native-namespace-does-not-match"
            }),
            "expected Pipe validation ({label}) to load compacted namespace instead of failing arena shape, got {findings:#?}"
        );
        assert!(
            findings.iter().any(|f| {
                f.severity == cadmpeg_ir::report::Severity::Error
                    && f.entity.as_deref() == Some(mutated_owner_id.as_str())
            }),
            "expected surviving-arena finding for mutated parameter owner ({label}), got {findings:#?}"
        );
    }
}

#[test]
fn f3z_member_retaining_standalone_only_arena_stays_compacted() {
    crate::test_support::with_decode_context(|ctx| {
        let mut member_only = cadmpeg_ir::NativeNamespace::default();
        member_only
            .set_arena(
                ctx,
                "body_visibilities",
                &[cadmpeg_core::json!({
                    "id": "f3d:member-a@body:visibility#0"
                })],
            )
            .expect("insert member standalone-only record");
        assert!(crate::native::F3dNative::is_namespace_compacted(
            &member_only
        ));
        assert!(crate::validate::has_compacted_member(&member_only));

        let mut with_root = member_only.clone();
        with_root
            .set_arena(
                ctx,
                "body_visibilities",
                &[
                    cadmpeg_core::json!({
                        "id": "f3d:member-a@body:visibility#0"
                    }),
                    cadmpeg_core::json!({
                        "id": "f3d:body:visibility#0"
                    }),
                ],
            )
            .expect("insert root standalone-only record");
        assert!(!crate::native::F3dNative::is_namespace_compacted(
            &with_root
        ));
        assert!(crate::validate::has_compacted_member(&with_root));

        let mut mixed_members = member_only;
        mixed_members
            .set_arena(
                ctx,
                "cam_parameters",
                &[cadmpeg_core::json!({
                    "id": "f3d:member-b@cam:parameter#0"
                })],
            )
            .expect("insert non-standalone never-linked member record");
        assert!(!crate::native::F3dNative::is_namespace_compacted(
            &mixed_members
        ));
        assert!(crate::validate::has_compacted_member(&mixed_members));
    });
}

#[test]
fn compacted_validation_selective_load_matches_full_load_findings() {
    let source = include_bytes!("../../../tests/golden/fixtures/design_sketch_constraints.f3d");
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(source.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("default F3D decode");
    let (mut ir, _, _fidelity) = decoded.into_parts();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let check_equal = |ir: &cadmpeg_ir::CadIr| {
        crate::test_support::with_decode_context(|ctx| {
            let namespace = ir.native.own(token).expect("f3d native namespace");
            let full = crate::native::F3dNative::load_with_options(ctx, namespace, true)
                .expect("full load");
            let selective = crate::native::F3dNative::load_for_compacted_validation(ctx, namespace)
                .expect("selective load");
            let from_full = crate::validate::validate_loaded(ctx, token, ir, &full, true)
                .expect("validate full");
            let from_selective = crate::validate::validate_loaded(ctx, token, ir, &selective, true)
                .expect("validate selective");
            assert_eq!(from_selective, from_full);
            from_selective
        })
    };
    let clean = check_equal(&ir);
    assert!(clean
        .iter()
        .all(|f| f.severity != cadmpeg_ir::report::Severity::Error));

    {
        let mut native = f3d_native_mut(&mut ir);
        let mut duplicate = native
            .design_entity_headers
            .first()
            .expect("retained entity header")
            .clone();
        duplicate.id.push_str("-selective-dup");
        duplicate.entity_id = crate::records::identity::DesignEntityId::from_parts(
            "selective-dup",
            duplicate.entity_id.suffix(),
        );
        native.design_entity_headers.push(duplicate);
    }
    let with_error = check_equal(&ir);
    assert!(with_error
        .iter()
        .any(|f| f.severity == cadmpeg_ir::report::Severity::Error));
}
