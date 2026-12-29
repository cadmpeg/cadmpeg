// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for C3D Labs geometric modeling kernel standalone model
//! streams (`.c3d`) into [`cadmpeg_ir::CadIr`].
//!
//! [`C3dCodec`] detects standalone C3D Labs binary (`c3d:binary`), ASCII
//! (`c3d:ascii`), and ZIP-wrapped (`c3d:zip`) model streams while strictly
//! rejecting unrelated binary, biomechanics `.c3d`, ZIP, OLE2/CFB, STEP,
//! Parasolid, ACIS, and `OpenCASCADE` containers; refuses unrecognized or
//! unsupported C3D framing variants under `c3d:unknown`; parses stream
//! headers, kernel version/build tags, endianness/encoding flags, and bounded
//! section, object-class, and embedded zlib stream inventories under
//! [`cadmpeg_core::decode::WorkBudget`]; extracts header and model metadata
//! into CADIR v11 [`cadmpeg_ir::SourceMeta`] and [`ContainerSummary`]; and
//! emits explicit typed `c3d/*` losses for opaque C3D B-rep topology
//! (`MbSolid`/`MbFace`/`MbSurface`), curves, meshes, assemblies
//! (`MbAssembly`/`MbInstance`), and attributes.
//!
//! <!-- generated: capability c3d -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#c3d-labs-geometric-kernel-c3d)).
//! <!-- /generated: capability c3d -->

mod decode;
mod dialect;
mod header;
mod loss;
mod streams;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only C3D Labs geometric modeling kernel (`.c3d`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct C3dCodec;

impl CodecBackend for C3dCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        header::detect(ctx, prefix)
    }

    fn detect_whole_impl(
        &self,
        ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        header::detect_whole(ctx, input.view())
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
mod integration_tests;
#[cfg(test)]
mod test_support;
