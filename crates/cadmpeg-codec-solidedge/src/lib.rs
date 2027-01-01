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
mod axis_source;
mod body_records;
mod body_targets;
mod brep;
mod carrier;
mod chart;
mod collection;
mod combine;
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
mod dynamic_attrs;
mod embedded;
mod extent_proofs;
mod extents;
mod face_names;
mod family;
mod feature_list;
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
mod part_groups;
mod partition;
mod parts_lite;
mod patterns;
mod placement;
mod polyline;
mod proxy;
mod psm;
mod reference_planes;
mod selection;
mod settings;
mod sheet_metal;
mod sketches;
mod slots;
mod sp_curve;
mod spatial_sketch;
mod stored_body;
mod sweeps;
mod thread;
mod trace;
mod units;
mod variables;

use cadmpeg_core::decode::{utf16le, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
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

/// The rows from `start` for `count` items of `stride` bytes, and the offset
/// after them.
pub(crate) fn rows_at(
    bytes: &[u8],
    start: usize,
    count: usize,
    stride: usize,
) -> Option<(&[u8], usize)> {
    let end = start.checked_add(count.checked_mul(stride)?)?;
    Some((bytes.get(start..end)?, end))
}

/// The rows from `start` that the `u32` at `count_at` counts, each `stride`
/// bytes long, and the offset after them.
pub(crate) fn counted_rows(
    bytes: &[u8],
    count_at: usize,
    start: usize,
    stride: usize,
) -> Option<(&[u8], usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    rows_at(bytes, start, count, stride)
}

/// The [`counted_rows`] that follow their count at `at`.
pub(crate) fn counted_span(bytes: &[u8], at: usize, stride: usize) -> Option<(&[u8], usize)> {
    counted_rows(bytes, at, at.checked_add(4)?, stride)
}

/// The counted `u32` words at `at` and the offset after them.
pub(crate) fn counted_words<C: FromIterator<u32>>(bytes: &[u8], at: usize) -> Option<(C, usize)> {
    let (words, end) = counted_span(bytes, at, 4)?;
    let words = words
        .chunks_exact(4)
        .map(|word| View::u32_le_at(word, 0))
        .collect::<Option<C>>()?;
    Some((words, end))
}

/// The UTF-16LE text at `at`, counted in code units, and the offset after it.
pub(crate) fn counted_utf16(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let mut view = View::over_retained(bytes.get(at..)?);
    let text = cadmpeg_core::decode::utf16le_counted(&mut view).ok()?;
    Some((text, at.checked_add(view.position())?))
}

/// The UTF-16LE text from `start`, counted in bytes by the `u32` at `count_at`,
/// and the offset after it.
pub(crate) fn counted_utf16_bytes(
    bytes: &[u8],
    count_at: usize,
    start: usize,
) -> Option<(String, usize)> {
    let (raw, end) = counted_rows(bytes, count_at, start, 1)?;
    Some((utf16le(raw)?, end))
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
