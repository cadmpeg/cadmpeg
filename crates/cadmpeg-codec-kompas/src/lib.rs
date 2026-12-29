// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for ASCON KOMPAS-3D part (`.m3d`), assembly (`.a3d`),
//! and drawing (`.cdw`) containers into [`cadmpeg_ir::CadIr`].
//!
//! [`KompasCodec`] detects both modern KOMPAS-3D v17+ ZIP packages carrying
//! `MetaInfo` / `MetaProductInfo` manifests and legacy KOMPAS-3D OLE2 Compound
//! File Binary (CFBF) containers, classifies part/assembly/drawing dialects,
//! extracts XML and OLE2 document metadata and external assembly/drawing
//! references, inventories embedded C3D / model / sheet / preview streams, and
//! emits explicit typed `kompas/*` losses for opaque C3D B-rep geometry,
//! parametric feature trees, sketches, and 2D drawing views and annotations.
//!
//! <!-- generated: capability kompas -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#ascon-kompas-3d-m3d-a3d-and-cdw)).
//! <!-- /generated: capability kompas -->

mod container;
mod decode;
mod dialect;
mod loss;
mod ole2;
mod xml;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only ASCON KOMPAS-3D codec for `.m3d`, `.a3d`, and `.cdw` containers.
#[derive(Debug, Default, Clone, Copy)]
pub struct KompasCodec;

impl CodecBackend for KompasCodec {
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
