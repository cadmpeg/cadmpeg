// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `Vectorworks` binary document files (`.vwx`) into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`VwxCodec`] detects `Vectorworks` outer document headers, inspects
//! document-header and body-stream framing (uncompressed or `Snappy`-framed
//! blocks), parses document settings and tables over a depth-first record tree
//! under decode resource ceilings, and inventories embedded `Parasolid`
//! transmit streams while reporting pending geometry and scene decoding as
//! explicit losses.
//!
//! <!-- generated: capability vwx -->
//! Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#vectorworks-vwx)).
//! <!-- /generated: capability vwx -->

mod container;
mod curves;
mod decode;
mod dialect;
mod loss;
mod records;
mod shapes;
mod sheets;
mod snappy;
mod solids;
mod structure;
mod tables;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `Vectorworks` binary document codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct VwxCodec;

impl CodecBackend for VwxCodec {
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
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, token, root)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
