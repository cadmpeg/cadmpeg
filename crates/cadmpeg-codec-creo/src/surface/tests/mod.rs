// SPDX-License-Identifier: Apache-2.0
mod dump;
mod fillet;
mod inline;
mod planes;
mod positional;
mod rows;
mod ruled;
mod scan;

fn with_decode_ctx<T>(
    bytes: &[u8],
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> Result<T, cadmpeg_core::CodecError>,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        bytes,
        &cadmpeg_core::decode::DecodePolicy::desktop(),
        run,
    )
    .expect("run the surface fixture")
}

fn parameter_records(payload: &[u8]) -> Vec<super::SurfaceParameterRecord> {
    with_decode_ctx(payload, |ctx| super::parameter_records(ctx, payload))
}
