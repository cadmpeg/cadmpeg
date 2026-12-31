// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for ECAD↔MCAD Intermediate Data Format (IDF 2.0 / 3.0 /
//! 4.0) board (`.emn`) and library (`.emp`) ASCII files into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`IdfCodec`] detects `.HEADER`-framed `BOARD_FILE`, `PANEL_FILE`, and
//! `LIBRARY_FILE` documents, parses board/panel/other/route/place outlines,
//! keepouts, placement regions, drilled holes, component placements, notes,
//! and `.ELECTRICAL`/`.MECHANICAL` library footprints, converts units (`MM`,
//! `THOU`, `TNM`) into canonical millimeters, lowers 2D outline loops, drilled
//! holes, and component placements into CADIR v11 sketches, product
//! definitions, occurrences, and source attributes, and emits explicit losses
//! for pending 3D extrusion and unmodeled ECAD-only semantics.
//!
//! <!-- generated: capability idf -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#intermediate-data-format-emn-and-emp)).
//! <!-- /generated: capability idf -->

mod brep;
mod decode;
mod dialect;
mod loss;
mod lower;
mod parser;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only ECAD↔MCAD IDF (`.emn`, `.emp`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct IdfCodec;

impl CodecBackend for IdfCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(parser::detect(prefix))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        decode::summary(ctx, root)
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
mod brep_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
