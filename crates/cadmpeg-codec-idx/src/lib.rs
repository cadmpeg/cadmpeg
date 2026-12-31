// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for ECAD-MCAD `ProSTEP` iViP EDMD / IDX (`.idx`) XML
//! documents into [`cadmpeg_ir::CadIr`].
//!
//! [`IdxCodec`] detects `<EDMDDataSet>` XML documents (with optional UTF-8 BOM,
//! XML declarations, comments, and namespace prefixes), extracts header
//! metadata, global units, process instructions, product hierarchy, 2D/3D
//! placements, and 2D profile curves (`EDMDPolyLine`, `EDMDCircleCenter`,
//! `EDMDCircle3Point`, `EDMDArc`, `EDMDCompositeCurve`), and lowers extruded
//! board/component/cutout solids, wire profiles, product definitions,
//! occurrences, and attributes into CADIR v11 with explicit transfer losses.
//!
//! <!-- generated: capability idx -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#prostep-ivip-edmd--idx-idx)).
//! <!-- /generated: capability idx -->

mod container;
mod cutouts;
mod decode;
mod dialect;
mod loss;
mod lower;
mod stackup;
mod xml;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `ProSTEP` iViP EDMD / IDX codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct IdxCodec;

impl CodecBackend for IdxCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(container::detect(prefix.window()))
    }

    fn detect_whole_impl(
        &self,
        ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect_whole(ctx, input.view())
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
#[cfg(test)]
mod wave1_tests;
