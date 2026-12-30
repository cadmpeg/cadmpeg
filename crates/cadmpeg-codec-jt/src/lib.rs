// SPDX-License-Identifier: Apache-2.0
//! Read-only inspector and decoder for standalone Siemens JT (`.jt`, ISO 14306)
//! files into [`cadmpeg_ir::document::CadIr`].
//!
//! [`JtCodec`] detects JT 8.x, 9.x, and 10.x files by their 80-byte
//! `Version <major>.<minor>` header, byte order, zero reserved field, and table
//! of contents, inspects every data segment with its type and compression
//! envelope (uncompressed, ZLIB, or LZMA), and decodes logical scene-graph
//! structure, external partition links, transforms, materials, and JT 9
//! topologically compressed tri-strip meshes through `cadmpeg-jt`.
//!
//! <!-- generated: capability jt -->
//! Support: L1 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#siemens-jt-jt)).
//! <!-- /generated: capability jt -->

mod decode;
mod detect;
mod dialect;
mod inspect;
mod loss;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ContainerSummary;

/// Read-only codec for standalone Siemens JT (`.jt`, ISO 14306) files.
#[derive(Debug, Default, Clone, Copy)]
pub struct JtCodec;

impl CodecBackend for JtCodec {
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
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
pub(crate) mod test_support;
