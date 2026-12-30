// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Plasticity CAD documents (`.plasticity`) into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`PlasticityCodec`] detects the 18-byte `plasticity` chunked binary header,
//! inspects `JSON`, `BIN\0`, and optional `THMB` chunks, parses the JSON scene
//! manifest (metadata, units, hierarchy, materials, and buffer views), and
//! decodes embedded Parasolid neutral-binary transmit streams through
//! [`cadmpeg_parasolid::xt::driver`].
//!
//! <!-- generated: capability plasticity -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#plasticity-plasticity)).
//! <!-- /generated: capability plasticity -->

mod bodies;
mod container;
mod decode;
mod dialect;
mod loss;
mod manifest;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Plasticity `.plasticity` document codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct PlasticityCodec;

impl CodecBackend for PlasticityCodec {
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
