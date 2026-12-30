// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for CATIA V4 model files (`.model`, `.exp`) into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`CatiaV4Codec`] detects CATIA V4 80-byte-framed `.model` containers via
//! their EBCDIC header records and ASCII `CATIA   ` signature at offset `0x50`,
//! validates the framed control, data, and index chunks through the
//! `0xFFFF_FFFF` terminator records, extracts model, release, and capability
//! metadata, builds a bounded element inventory from the data section, and
//! reports pending geometry and index decoding as explicit losses.
//!
//! <!-- generated: capability catiav4 -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#catia-v4-model-and-exp)).
//! <!-- /generated: capability catiav4 -->

mod container;
mod decode;
mod dialect;
mod ebcdic;
mod loss;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only CATIA V4 `.model` / `.exp` codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct CatiaV4Codec;

impl CodecBackend for CatiaV4Codec {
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
