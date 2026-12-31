// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Bentley `MicroStation` DGN (`.dgn`) design files into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`DgnCodec`] detects V7 Intergraph Standard File Format (ISFF) element
//! streams by their Type 9 Terminal Control Block (TCB) header and V8
//! Compound File Binary (CFB) containers by their `Dgn~H` / `Dgn^H` /
//! `Dgn~Mf` / `Dgn-Md` directory entries without colliding with other CFB CAD
//! formats. It inspects container layout, extracts V7 working units and global
//! origin, decodes and lowers standard V7 ISFF color tables, levels, graphic
//! elements (lines, line strings, shapes, parametric curves, ellipses, arcs,
//! text, text nodes, complex chains/shapes, cells, point strings, truncated
//! cones, B-spline curves and surfaces, and 3D surface/solid complexes), decompresses bounded V8
//! header and model-header streams, reads OLE summary metadata and `CF_DIB`
//! thumbnails, and reports explicit pending losses for unsupported or
//! undecoded graphic elements and model tables.
//!
//! <!-- generated: capability dgn -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#bentley-microstation-dgn)).
//! <!-- /generated: capability dgn -->

mod decode;
mod dialect;
mod loss;
mod v7;
mod v7_elements;
mod v7_lower;
mod v7_solid_lower;
mod v7_surface;
mod v7_surface_lower;
mod v8;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Bentley `MicroStation` DGN (`.dgn`) V7 and V8 codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct DgnCodec;

impl CodecBackend for DgnCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        decode::detect(ctx, prefix)
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        decode::inspect(ctx, root)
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
#[cfg(test)]
mod v7_tests;
#[cfg(test)]
mod v7_wave2_tests;
