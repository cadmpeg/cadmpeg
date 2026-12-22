// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimits};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{target::TargetDomain, EncodeInput, EncoderBackend};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;

use super::stored_losses;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::writer::SourceInput;
use crate::{SemanticFidelity, SemanticPath, SldprtCodec, Written};

/// The losses of a part written as stored name the records that differ from
/// the source, and a decode the session refuses refuses the write.
#[test]
fn stored_losses_name_the_records_that_differ_from_the_source() {
    let image = sldprt_with_body(&triangle_body());
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(&image), &DecodeOptions::default())
        .unwrap();
    let mut edited = decoded.ir().clone();
    let at = edited.geometry.points[0].position().get();
    edited.geometry.points[0]
        .set_position(FinitePoint3::new(Point3::new(at.x + 1.0, at.y, at.z)).unwrap());
    let moved = edited.geometry.points[0].id.as_str().to_owned();

    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits::desktop(),
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let losses = stored_losses(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
        &edited,
        &SourceInput::new(&image),
        "the test",
    )
    .unwrap();
    assert!(
        losses.iter().any(|loss| loss.message.contains(&moved)),
        "{losses:?}"
    );

    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 1,
            ..ResourceLimits::desktop()
        },
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    assert!(matches!(
        stored_losses(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            &edited,
            &SourceInput::new(&image),
            "the test"
        ),
        Err(CodecError::ResourceLimit(_))
    ));
}

fn versioned_part() -> CadIr {
    let mut ir = cadmpeg_test_support::design::cube_with_extrusion();
    ir.source = Some(SourceMeta::classified(
        DialectLayers::of(crate::dialect::SldprtDialect::classify(Some("11000"))),
        std::collections::BTreeMap::new(),
    ));
    ir
}

#[test]
fn a_synthesis_that_misses_the_source_dialect_runs_once_without_a_sidecar() {
    use cadmpeg_core::decode::test_support::{charged_at, service_decode_context};
    use cadmpeg_core::decode::ResourceDimension::RecursionDepth;

    let ir = versioned_part();
    let input = EncodeInput::new(&ir, None);
    let resolved = SldprtCodec::TARGET
        .resolve(&ir, input.target, <SldprtCodec as EncoderBackend>::FORMAT)
        .unwrap();
    let ctx = service_decode_context();
    let ((_, expected), once) = charged_at(RecursionDepth, "IR neutral validation", || {
        super::write_first(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            input,
            &resolved,
            None,
        )
        .unwrap()
    });
    let ((written, bytes, declined), work) =
        charged_at(RecursionDepth, "IR neutral validation", || {
            super::write(
                &ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
                input,
                &resolved,
                None,
            )
            .unwrap()
        });
    assert!(once > 0);
    assert_eq!(work, once);
    assert_eq!(bytes, expected);
    assert!(matches!(
        written,
        Written::Semantic {
            path: SemanticPath::Synthesized,
            fidelity: SemanticFidelity::NotConsumed,
            history_dropped: Some(dropped),
            ..
        } if !dropped.sidecar
    ));
    assert_eq!(
        declined.as_deref(),
        Some("the write onto the retained source lands on dialect sldprt:unknown, not the source's sldprt:sw-version-pre-12000")
    );
}

#[test]
fn a_retry_that_exhausts_the_stale_mark_budget_still_refuses() {
    let mut ir = versioned_part();
    ir.design.scopes[0].current.clear();
    let input = EncodeInput::new(&ir, None);
    let resolved = SldprtCodec::TARGET
        .resolve(&ir, input.target, <SldprtCodec as EncoderBackend>::FORMAT)
        .unwrap();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    super::write_first(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
        input,
        &resolved,
        None,
    )
    .unwrap();
    let once = ctx.usage().decompressed;
    assert!(once > 0);
    policy.limits.max_decompressed_bytes_total = once;
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let Err(CodecError::ResourceLimit(limit)) = super::write(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
        input,
        &resolved,
        None,
    ) else {
        panic!("the retry must refuse at the stale mark");
    };
    assert_eq!(limit.used, once);
    assert_eq!(limit.operation, "SLDPRT stale configuration mark");
    assert_eq!(ctx.resource_refusal(), Some(limit));

    let ctx = DecodeContext::new(&arena, &DecodePolicy::service(), DecodeDepth::Design);
    let (_, trace) = ctx.record_trace(|| {
        super::write(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            input,
            &resolved,
            None,
        )
        .unwrap()
    });
    let replay = DecodeContext::new(&arena, &DecodePolicy::service(), DecodeDepth::Design);
    assert!(replay.accept_trace(&trace));
    assert_eq!(replay.usage().decompressed, 2 * once);
}
