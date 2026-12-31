// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for PTC Creo Elements/Direct (formerly `CoCreate` /
//! `OneSpace Designer` / `SolidDesigner`) packages, bundles, and part/assembly
//! content containers (`.pkg`, `.bdl`, `.sdpc`, `.sdac`) into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`CoCreateCodec`] detects plain, GZIP-compressed, Unix `compress` LZW, and
//! ZIP-wrapped Creo Elements/Direct package (`cocreate:pkg`), bundle
//! (`cocreate:bdl`), part content (`cocreate:sdpc`), and assembly content
//! (`cocreate:sdac`) containers; parses headers, version/release tags,
//! `contents` member directories, and structured hierarchy/transform metadata
//! under [`cadmpeg_core::decode::WorkBudget`]; and reports explicit typed
//! `cocreate/*` losses for opaque `SolidDesigner` B-rep geometry, assembly
//! relations, direct-modeling/feature records, drawings, and previews.
//!
//! <!-- generated: capability cocreate -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#ptc-creo-elementsdirect-pkg-bdl-sdpc-and-sdac)).
//! <!-- /generated: capability cocreate -->

mod container;
mod decode;
mod dialect;
mod loss;
mod lzw;
mod stream;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only PTC Creo Elements/Direct (`CoCreate` / `OneSpace Designer`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct CoCreateCodec;

impl CodecBackend for CoCreateCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
    }

    fn is_package(members: &[&str]) -> bool {
        container::is_package(members)
    }

    fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
        container::is_package_member(name, start)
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
