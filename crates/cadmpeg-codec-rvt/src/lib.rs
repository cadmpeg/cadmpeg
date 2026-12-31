// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Autodesk Revit project (`.rvt`) and family (`.rfa`)
//! compound files into [`cadmpeg_ir::CadIr`].
//!
//! [`RvtCodec`] detects Autodesk Revit Compound File Binary (CFB) containers,
//! distinguishes project (`.rvt`) and family (`.rfa`) documents, reads
//! `BasicFileInfo`, `ProjectInformation` / `PartAtom`, `TransmissionData`,
//! `RevitPreview4.0`, `Contents`, `Formats/Latest`, `Global/*` tables, and
//! `Partitions/*` element and geometry object graphs with checksum verification
//! and embedded family document decoding.
//!
//! <!-- generated: capability rvt -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autodesk-revit-rvt-and-rfa)).
//! <!-- /generated: capability rvt -->

mod basic_file_info;
mod building;
mod container;
mod decode;
mod dialect;
mod dispatch;
mod document;
mod elem_table;
mod embedded;
mod es_catalog;
mod family;
mod geometry;
mod ids;
mod looks;
mod loss;
mod metadata;
mod model;
mod pages;
mod params;
mod partitions;
mod preview;
mod reader;
mod recovery;
mod release;
mod schema;
mod space;
mod structure;
mod value;
mod views;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Autodesk Revit (`.rvt`, `.rfa`) compound file codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct RvtCodec;

impl CodecBackend for RvtCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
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
