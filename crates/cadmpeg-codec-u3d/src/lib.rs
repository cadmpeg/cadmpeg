// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for ECMA-363 Universal 3D (`.u3d`) streams and 3D PDF
//! (`.pdf`) documents carrying embedded U3D streams into [`cadmpeg_ir::CadIr`].
//!
//! [`U3dCodec`] detects standalone U3D streams and 3D PDF containers carrying
//! embedded U3D payloads, rejects ordinary 2D PDFs and PRC-only 3D PDFs,
//! inspects ECMA-363 file headers, modifier chains, block inventories, and
//! metadata sections, decodes scene hierarchy and uncompressed base meshes
//! where present, and reports typed losses for compressed continuations and
//! unsupported blocks.
//!
//! <!-- generated: capability u3d -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#universal-3d-and-3d-pdf-u3d-and-pdf)).
//! <!-- /generated: capability u3d -->

mod bitstream;
mod container;
mod decode;
mod dialect;
mod loss;
mod pdf;
mod pdf_views;
#[cfg(test)]
mod review;
mod texture;
mod u3d;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only ECMA-363 Universal 3D and 3D PDF codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct U3dCodec;

impl CodecBackend for U3dCodec {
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
mod integration_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wave1_tests;
#[cfg(test)]
mod wave2_tests;
