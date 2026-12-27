// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `Autodesk Alias` `.wire` model files into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`WireCodec`] detects `Alias PowerAnimator` and `Alias Studio` headers at
//! offset `0x0C`, inspects the leading prefix, product banner, version slice,
//! and trailing body region, records parsed header metadata in
//! [`cadmpeg_ir::provenance::SourceMeta`], and reports unverified prefix,
//! metadata/preview, and body geometry decoding as explicit losses.
//!
//! <!-- generated: capability wire -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autodesk-alias-wire)).
//! <!-- /generated: capability wire -->

mod container;
mod decode;
mod dialect;
mod loss;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `Autodesk Alias` `.wire` model codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct WireCodec;

impl CodecBackend for WireCodec {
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
