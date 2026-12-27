// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `SketchUp` model files (`.skp`, `.skb`) into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`SkpCodec`] detects both classic MFC binary (`skp:classic`) and VFF
//! ZIP-packaged (`skp:vff`) `SketchUp` files, inspects their container framing,
//! extracts header metadata and embedded PNG preview thumbnails, and reports
//! pending decoding for model geometry and appearances.
//!
//! <!-- generated: capability skp -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#sketchup-skp)).
//! <!-- /generated: capability skp -->

mod classic;
mod container;
mod decode;
mod dialect;
mod loss;
mod mfc;
mod thumbnail;
mod vff;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `SketchUp` (`.skp`, `.skb`) model codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct SkpCodec;

impl CodecBackend for SkpCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(container::detect(prefix))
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
