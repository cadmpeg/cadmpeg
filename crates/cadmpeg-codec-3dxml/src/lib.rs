// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Dassault Systèmes `3DXML` (`.3dxml`)
//! archives and standalone `Model_3dxml` documents into [`cadmpeg_ir::CadIr`].
//!
//! [`ThreeDxmlCodec`] detects `3DXML` ZIP packages (`Manifest.xml`) and
//! standalone documents, follows the references between the documents of a
//! package, reads the product structure, tessellated and binary
//! representations, materials and default views, and reports what it does not
//! read as typed losses.
//!
//! <!-- generated: capability 3dxml -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#3dxml-3dxml)).
//! <!-- /generated: capability 3dxml -->

mod appearance;
mod binary;
mod container;
mod decode;
mod dialect;
mod documents;
mod exact;
mod loss;
mod material_xml;
mod materials;
mod mesh;
mod numbers;
mod osm;
mod package;
mod structure;
mod tessellation;
mod view_records;
mod view_stage;
mod xml;
mod xml_util;

pub use exact::PartDecoder;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Dassault Systèmes `3DXML` codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct ThreeDxmlCodec;

impl CodecBackend for ThreeDxmlCodec {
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
        decode::decode(ctx, root, None)
    }
}

/// [`ThreeDxmlCodec`] with a reader for the `CATPart` documents that an export
/// with authoring data stores. The caller supplies the reader, because a format
/// codec does not depend on another format codec.
#[derive(Debug, Clone, Copy)]
pub struct ThreeDxmlPartsCodec(pub PartDecoder);

impl CodecBackend for ThreeDxmlPartsCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        ThreeDxmlCodec.detect_impl(ctx, prefix)
    }

    fn is_package(members: &[&str]) -> bool {
        ThreeDxmlCodec::is_package(members)
    }

    fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
        ThreeDxmlCodec::is_package_member(name, start)
    }

    fn detect_whole_impl(
        &self,
        ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        ThreeDxmlCodec.detect_whole_impl(ctx, input)
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        ThreeDxmlCodec.inspect_impl(ctx, root)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, root, Some(self.0))
    }
}

#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod tessellation_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wave2_tests;
