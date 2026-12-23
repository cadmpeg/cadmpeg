// SPDX-License-Identifier: Apache-2.0
//! Owner tests over already acquired input, with complete session finalization.

use cadmpeg_core::decode::{Companions, DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions, DecodeResult};

/// Runs full decoding on a borrowed root so parser limits exclude input acquisition.
pub fn full(
    codec: &dyn Codec,
    bytes: &[u8],
    policy: &DecodePolicy,
) -> Result<DecodeResult, DecodeFailure> {
    at_depth(codec, bytes, policy, DecodeDepth::Design)
}

/// Runs decoding at `depth` on a borrowed root so parser limits exclude input
/// acquisition.
pub fn at_depth(
    codec: &dyn Codec,
    bytes: &[u8],
    policy: &DecodePolicy,
    depth: DecodeDepth,
) -> Result<DecodeResult, DecodeFailure> {
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes_at(bytes, &arena, policy, depth)?;
    let result = codec.decode_with_context(
        &ctx,
        root,
        &cadmpeg_ir::report::strictness::Strictness::default(),
        cadmpeg_ir::codec::ContentDigest::Record,
    );
    ctx.finish_session()?;
    result
}

/// The id of the primary dialect that the decoded source states.
///
/// # Panics
///
/// Panics when the decode states no dialect.
#[track_caller]
pub fn primary_dialect(result: &DecodeResult) -> &str {
    result
        .ir()
        .source
        .as_ref()
        .and_then(|source| source.dialect())
        .map(|matched| matched.dialect().as_str())
        .expect("the decoded source states a dialect")
}

/// Runs the codec's decode with `depth` as its demand.
pub fn demanding(
    codec: &dyn Codec,
    bytes: &[u8],
    depth: DecodeDepth,
) -> Result<DecodeResult, DecodeFailure> {
    codec.decode(
        &mut std::io::Cursor::new(bytes),
        &DecodeOptions {
            demand: depth.into(),
            ..DecodeOptions::default()
        },
    )
}

/// Runs full decoding with the companion files `files`.
pub fn with_companions(
    codec: &dyn Codec,
    bytes: &[u8],
    files: &dyn Companions,
) -> Result<DecodeResult, DecodeFailure> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy)?;
    let ctx = ctx.with_companions(files);
    let result = codec.decode_with_context(
        &ctx,
        root,
        &cadmpeg_ir::report::strictness::Strictness::default(),
        cadmpeg_ir::codec::ContentDigest::Record,
    );
    ctx.finish_session()?;
    result
}

/// Find a codec charge and repeat its refusal with a normal policy ceiling.
///
/// `skip` selects a later reachable boundary of the same operation. The final
/// ceiling remains in `options` so a caller can inspect or repeat the refusal.
///
/// # Panics
///
/// Panics if the dimension is unsupported, the charge is absent, or the normal
/// policy replay differs from the probe.
pub fn resource_refusal_at(
    codec: &dyn Codec,
    bytes: &[u8],
    options: &mut DecodeOptions,
    dimension: cadmpeg_core::decode::ResourceDimension,
    operation: &str,
    skip: usize,
) -> cadmpeg_core::decode::ResourceLimit {
    use cadmpeg_core::decode::ResourceDimension;
    use cadmpeg_core::CodecError;

    let error = crate::refusal::resource_limit_at_nth(dimension, operation, skip, |cap| {
        match dimension {
            ResourceDimension::RetainedBytes => options.policy.limits.max_retained_bytes = cap,
            ResourceDimension::Entities => options.policy.limits.max_entities = cap,
            ResourceDimension::RecursionDepth => options.policy.limits.max_recursion_depth = cap,
            _ => panic!("unsupported codec test dimension"),
        }
        codec
            .decode(&mut std::io::Cursor::new(bytes), options)
            .map_err(|failure| match failure {
                DecodeFailure::Codec(error) => error,
                other => panic!("expected codec resource refusal: {other:?}"),
            })
    });
    match error {
        CodecError::ResourceLimit(limit) => limit,
        other => panic!("expected resource refusal: {other:?}"),
    }
}
