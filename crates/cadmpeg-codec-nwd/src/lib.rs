// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Autodesk Navisworks document (`.nwd`) and cache
//! (`.nwc`) containers into [`cadmpeg_ir::CadIr`].
//!
//! [`NwdCodec`] detects Autodesk Navisworks `#LcUStream` binary streams
//! (PRONOM `fmt/857`..`fmt/860`), explicit `NavisWorks`/`Navisworks` labeled
//! binary headers, and Navisworks-specific Compound File Binary (OLE2)
//! wrappers while rejecting unrelated binary, ZIP, and OLE2 containers;
//! parses container header and version tokens, section/stream boundaries, and
//! bounded embedded zlib/deflate streams under [`cadmpeg_core::decode::WorkBudget`];
//! extracts document publish metadata and read-only protection/expiry flags;
//! and reports explicit typed losses for opaque scene graphs, tessellated
//! geometry, viewpoints, clash tests, and property tables.
//!
//! <!-- generated: capability nwd -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autodesk-navisworks-nwd-and-nwc)).
//! <!-- /generated: capability nwd -->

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

/// Read-only Autodesk Navisworks (`.nwd`, `.nwc`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct NwdCodec;

impl CodecBackend for NwdCodec {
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
        header::detect(ctx, input.view())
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
