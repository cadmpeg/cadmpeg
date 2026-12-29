// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `AutoCAD` DWG drawing files (`.dwg`) into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`DwgCodec`] detects `AutoCAD` pre-R13 legacy drawings (`AC1.40`, `AC2.10`,
//! `AC1003`, `AC1004`, `AC1006`, `AC1009`) and R13 through R2018+ DWG headers
//! (`AC1012` through `AC1032`), opens legacy fixed-table and R13+ flat, paged,
//! and Reed-Solomon containers, reads header variables, tables, classes, handle
//! maps (with second-header fallback on R13–R2000), framed object records, and
//! `AcDb:AcDsPrototype_1b` storage into a unified drawing database, and maps
//! geometry, solids, structure, annotations, appearances, media, and proxies
//! into neutral CADIR with explicit losses for unread or unmapped records.
//!
//! <!-- generated: capability dwg -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autocad-dwg)).
//! <!-- /generated: capability dwg -->

mod acds;
mod bits;
mod checksum;
mod compress;
mod container;
mod database;
mod decode;
mod dialect;
mod dispatch;
mod entities;
mod ids;
mod legacy;
mod looks;
mod loss;
mod metadata;
mod model;
mod owners;
mod proxy;
mod record;
mod space;
mod structure;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `AutoCAD` `.dwg` drawing codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct DwgCodec;

impl CodecBackend for DwgCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(decode::detect(prefix))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        decode::inspect(ctx, root)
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
