// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for ZW3D (`.z3`, `.z3prt`, `.z3asm`) and legacy VX
//! CAD/CAM container files into [`cadmpeg_ir::CadIr`].
//!
//! [`Zw3dCodec`] detects 768-byte asterisk-padded `Z3` and legacy `VX`
//! preambles as well as `Z3******` variant headers, extracts printable ASCII
//! preamble fields, inventories known section markers and well-formed embedded
//! PNG/BMP preview images under decode resource ceilings, and reports pending
//! object-directory, metadata, preview, and Overdrive body decoding as
//! explicit losses.
//!
//! <!-- generated: capability zw3d -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#zw3d-z3-z3prt-and-z3asm)).
//! <!-- /generated: capability zw3d -->

mod container;
mod decode;
mod dialect;
mod loss;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only ZW3D (`.z3`, `.z3prt`, `.z3asm`) container codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct Zw3dCodec;

impl CodecBackend for Zw3dCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(container::detect(prefix))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        container::summary(ctx, root)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, root)
    }
}

#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
