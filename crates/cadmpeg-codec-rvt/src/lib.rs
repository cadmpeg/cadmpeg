// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Autodesk Revit project (`.rvt`) and family (`.rfa`)
//! compound files into [`cadmpeg_ir::CadIr`].
//!
//! [`RvtCodec`] detects Autodesk Revit Compound File Binary (CFB) containers,
//! distinguishes project (`.rvt`) and family (`.rfa`) documents, inspects
//! their streams, extracts bounded metadata from `BasicFileInfo`,
//! `ProjectInformation` / `PartAtom`, and `TransmissionData`, extracts the
//! embedded PNG preview from `RevitPreview4.0`, and reports pending losses for
//! undecoded model partitions, global tables, and external references.
//!
//! <!-- generated: capability rvt -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autodesk-revit-rvt-and-rfa)).
//! <!-- /generated: capability rvt -->

mod basic_file_info;
mod container;
mod decode;
mod dialect;
mod loss;
mod metadata;
mod preview;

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
