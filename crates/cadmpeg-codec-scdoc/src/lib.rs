// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Ansys `SpaceClaim` and Discovery OPC packages
//! (`.scdoc`, `.scdocx`, `.dsco`) into [`cadmpeg_ir::CadIr`].
//!
//! [`ScdocCodec`] detects `SpaceClaim` and Discovery ZIP packages carrying
//! `SpaceClaim/document.xml`, classifies archive entries, extracts bounded XML
//! document metadata, version history, unit settings, entity counts, preview
//! image probes, and embedded ACIS `.sab` / Parasolid `.x_b` / `facets.bin`
//! stream inventories, and reports explicit pending losses for geometry,
//! tessellation, assembly placements, named selections, and Discovery
//! simulation payloads.
//!
//! <!-- generated: capability scdoc -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#ansys-spaceclaim-and-discovery)).
//! <!-- /generated: capability scdoc -->

mod container;
mod decode;
mod dialect;
mod geometry;
mod loss;
mod xml;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Ansys `SpaceClaim` and Discovery codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct ScdocCodec;

impl CodecBackend for ScdocCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
    }

    fn is_package(members: &[&str]) -> bool {
        members.iter().any(|name| container::is_document_name(name))
    }

    fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
        container::is_document_name(name) && start.is_some_and(xml::looks_like_document_prefix)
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
