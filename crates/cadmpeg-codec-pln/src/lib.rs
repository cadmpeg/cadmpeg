// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Graphisoft `ArchiCAD` project (`.pln`) and archive
//! (`.pla`) files into [`cadmpeg_ir::CadIr`].
//!
//! [`PlnCodec`] detects modern `ROF FDB ` containers (`ArchiCAD` 17+) and
//! legacy `MM`/`mm`/`WW` `ArchiCAD` containers (`ArchiCAD` 6–9), walks the
//! 16-byte-aligned `BL` block stream and QuickLZ-compressed super-blocks under
//! decode resource ceilings, inventories embedded preview assets, and reports
//! pending object-database and geometry decoding as explicit losses.
//!
//! <!-- generated: capability pln -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#graphisoft-archicad-pln-and-pla)).
//! <!-- /generated: capability pln -->

mod container;
mod decode;
mod dialect;
mod loss;
mod metadata;
mod quicklz;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Graphisoft `ArchiCAD` `.pln` / `.pla` codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct PlnCodec;

impl CodecBackend for PlnCodec {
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
