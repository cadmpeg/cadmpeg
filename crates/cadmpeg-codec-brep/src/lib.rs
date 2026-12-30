// SPDX-License-Identifier: Apache-2.0
//! Inspector, decoder, and text writer for standalone Open CASCADE `BRep`
//! (`.brep`, `.brp`) files into [`cadmpeg_ir::document::CadIr`].
//!
//! [`BrepCodec`] detects text (`CASCADE Topology V1..V3`, optionally preceded
//! by `DBRep_DrawableShape`) and binary (`Open CASCADE Topology V1..V4`)
//! streams, inspects header and table-section facts, and decodes exact B-rep
//! topology, analytic/NURBS/procedural geometry, parameter-space curves,
//! locations, and triangulations through `cadmpeg-brep`.
//!
//! [`BrepEncoder`] writes `CASCADE Topology V3` text files with every shown
//! placed body via a caller-supplied planner. `cadmpeg-registry` supplies the
//! planner of `cadmpeg-codec-freecad`.
//!
//! <!-- generated: capability brep -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#open-cascade-brep-brep-and-brp)).
//! <!-- /generated: capability brep -->

mod decode;
mod detect;
mod dialect;
mod encode;
mod inspect;
mod loss;

pub use encode::BrepEncoder;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ContainerSummary;

/// Codec for standalone Open CASCADE `BRep` (`.brep`, `.brp`) files.
#[derive(Debug, Default, Clone, Copy)]
pub struct BrepCodec;

impl CodecBackend for BrepCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(detect::confidence(prefix.window()))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        inspect::inspect(ctx, root)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, root)
    }
}

#[cfg(test)]
mod integration_tests;
