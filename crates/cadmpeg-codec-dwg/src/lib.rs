// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `AutoCAD` DWG drawing files (`.dwg`) into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`DwgCodec`] detects `AutoCAD` R13 through R2018+ DWG headers (`AC1012`
//! through `AC1032`), inspects section locators and paged section directories
//! (including R2004/R2010/R2013/R2018 masked headers and R2007 Reed-Solomon
//! system pages), extracts preview and summary/application metadata under
//! decode resource ceilings, and reports pending object database and embedded
//! ACIS data-storage decoding as explicit losses.
//!
//! <!-- generated: capability dwg -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autocad-dwg)).
//! <!-- /generated: capability dwg -->

mod checksum;
mod compress;
mod container;
mod decode;
mod dialect;
mod loss;
mod metadata;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `AutoCAD` `.dwg` drawing codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct DwgCodec;

impl CodecBackend for DwgCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(container::detect(prefix))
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
