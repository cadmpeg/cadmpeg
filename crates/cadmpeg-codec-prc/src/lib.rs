// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for ISO 14739-1 PRC (`.prc`) streams and 3D PDF (`.pdf`)
//! documents carrying embedded PRC streams into [`cadmpeg_ir::CadIr`].
//!
//! [`PrcCodec`] detects standalone PRC streams and 3D PDF containers carrying
//! embedded PRC payloads, rejects ordinary 2D PDFs and non-PRC 3D PDFs,
//! inspects PRC file headers, file structures, and compressed section tables,
//! decodes `ModelFileData`, `FileStructureGlobals`, `FileStructureTree`,
//! `FileStructureTessellation`, and exact B-rep bodies in
//! `FileStructureGeometry` (`306`) into neutral IR, and reports pending losses
//! for compressed B-rep, non-empty `FileStructureExtraGeometry` (`307`), and
//! unsupported entities.
//!
//! <!-- generated: capability prc -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#prc-and-3d-pdf-prc-and-pdf)).
//! <!-- /generated: capability prc -->

mod bitstream;
mod brep_lower;
mod container;
mod decode;
mod dialect;
mod geometry;
mod globals;
mod loss;
mod lower;
mod pdf;
mod prc;
#[cfg(test)]
mod review;
mod tessellation;
mod tree;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only ISO 14739-1 PRC and 3D PDF codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct PrcCodec;

impl CodecBackend for PrcCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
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
mod brep_test_support;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wave290_tests;
#[cfg(test)]
mod wave2_tests;
