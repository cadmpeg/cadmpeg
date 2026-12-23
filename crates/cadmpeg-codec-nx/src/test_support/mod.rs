// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic byte-fixture builders for the crate's `#[cfg(test)]` suites.
//!
//! Helpers hand-build `.prt` byte images and embedded-stream payloads.
//! Native projection fixtures use checked source tokens.

use cadmpeg_core::decode::test_support::with_decode_context_over;

pub(crate) mod deltas_stream;
pub(crate) mod final_member_registry;
pub(crate) mod move_face;
pub(crate) mod native_references;
pub(crate) mod rmfastload;
pub(crate) mod studio_surface;
pub(crate) mod test_bytes;
pub(crate) mod test_cfb;
pub(crate) mod test_deltas;
pub(crate) mod test_om;
pub(crate) mod test_prt;
pub(crate) mod test_streams;
pub(crate) mod test_wire;

pub(crate) fn with_decode_context<T>(
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        &[],
        &cadmpeg_core::decode::DecodePolicy::service(),
        f,
    )
}

pub(crate) fn extract_streams(bytes: &[u8]) -> Vec<crate::parasolid::Stream> {
    with_decode_context_over(
        bytes,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(bytes);
            let container =
                crate::container::scan_bytes(bytes.to_vec()).expect("test SPLMSSTR container");
            crate::parasolid::extract_streams(ctx, root, &container)
                .expect("test Parasolid streams")
        },
    )
}

pub(crate) mod blend_history;

pub(crate) mod sweep_history;
