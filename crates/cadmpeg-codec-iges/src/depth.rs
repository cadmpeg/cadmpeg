// SPDX-License-Identifier: Apache-2.0
//! The decode depths that deliver native arenas.

use cadmpeg_core::decode::DecodeContext;

pub(crate) fn delivers_native_arenas(ctx: &DecodeContext<'_>) -> bool {
    ctx.depth() != cadmpeg_core::decode::DecodeDepth::Geometry
}
