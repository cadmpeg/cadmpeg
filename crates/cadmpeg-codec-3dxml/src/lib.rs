// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Dassault Systèmes `3DXML` (`.3dxml`) archives,
//! authored `3DXML` v4.x/v5.x packages, `CATIA V6` / `3DEXPERIENCE` `.3dxc`
//! exchange packages, and standalone `XML` documents into [`cadmpeg_ir::CadIr`].
//!
//! [`ThreeDxmlCodec`] detects `3DXML` ZIP packages (`Manifest.xml`),
//! `3DEXPERIENCE` `.3dxc` exchange packages (`Manifest.xml` / `3dxc.xml` /
//! `3DXCManifest.xml`), and standalone `Model_3dxml` documents, classifies
//! embedded representation payloads (`.3drep`, `.cgr`, `.CATPart`, `.CATShape`,
//! `.3dxml`, binary authoring streams), extracts package metadata and
//! `VPMReference` / `VPMInstance` / `Reference3D` / `Instance3D` product
//! structure into `CADIR`, and reports explicit typed losses for opaque
//! authored B-rep, feature, tessellation, and material streams.
//!
//! <!-- generated: capability 3dxml -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#3dxml-3dxml)).
//! <!-- /generated: capability 3dxml -->

mod container;
mod decode;
mod dialect;
mod loss;
mod material_xml;
mod materials;
mod tessellation;
mod views;
mod xml;
mod xml_util;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Dassault Systèmes `3DXML` and `3DEXPERIENCE` `.3dxc` codec.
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
        decode::decode(ctx, root)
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
