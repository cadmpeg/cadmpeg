// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Solid Edge part (`.par`), sheet-metal (`.psm`), and
//! assembly (`.asm`) compound documents into [`cadmpeg_ir::CadIr`].
//!
//! [`SolidEdgeCodec`] detects Solid Edge compound containers, enumerates their
//! streams, and decodes primary Parasolid partitions from part and sheet-metal
//! files into B-rep topology, analytic carriers, and NURBS.
//!
//! <!-- generated: capability solidedge -->
//! Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solid-edge-par-psm-and-asm)).
//! <!-- /generated: capability solidedge -->

mod assembly;
mod body_records;
mod body_targets;
mod brep;
mod chart;
mod construction_features;
mod container;
mod coord_system;
mod decode;
mod dialect;
mod dimension;
mod display;
mod draft_move;
mod drawing;
mod dressup;
mod embedded;
mod extent_proofs;
mod extents;
mod face_names;
mod family;
mod features;
mod geometry;
mod helix;
mod intersection;
mod isocurve;
mod layout;
mod lofts;
mod loss;
mod material;
mod packed;
mod partition;
mod parts_lite;
mod patterns;
mod proxy;
mod psm;
mod reference_planes;
mod settings;
mod sheet_metal;
mod sketches;
mod sp_curve;
mod spatial_sketch;
mod stored_body;
mod sweeps;
mod thread;
mod trace;
mod variables;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Solid Edge document codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct SolidEdgeCodec;

impl CodecBackend for SolidEdgeCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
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
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, token, root)
    }
}

mod scale;

/// The payload slice and end offset of a `u32`-counted span of `stride`-byte
/// elements starting at `at`.
pub(crate) fn counted_span(bytes: &[u8], at: usize, stride: usize) -> Option<(&[u8], usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    let start = at.checked_add(4)?;
    let end = start.checked_add(count.checked_mul(stride)?)?;
    Some((bytes.get(start..end)?, end))
}

#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
