// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `AutoCAD` DXF drawing files (`.dxf`) into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`DxfCodec`] detects ASCII DXF and binary DXF (both legacy 1-byte group
//! codes and R13+ 2-byte little-endian group codes) across `AC1006` through
//! `AC1032` plus headerless DXF drawings. It scans section framing, extracts
//! `HEADER` version/codepage/unit metadata, inventories `CLASSES`, `TABLES`,
//! `BLOCKS`, `ENTITIES`, `OBJECTS`, `THUMBNAILIMAGE`, and `ACDSDATA`, lowers
//! embedded ACIS SAT and `ACDSDATA` binary SAB payloads through `cadmpeg-asm`,
//! lowers core 2D/3D entities (including `HATCH`, `DIMENSION`, `LEADER`, `RAY`,
//! and `XLINE`), and reports unreadable or unlowered items as explicit losses.
//!
//! <!-- generated: capability dxf -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autocad-dxf)).
//! <!-- /generated: capability dxf -->

mod acis;
mod acis_lower;
mod acis_scale;
mod codepage;
mod decode;
mod dialect;
mod dimstyle;
mod entity_parse;
mod hatch_parse;
mod loss;
mod lower;
mod lower_extra;
mod mleader;
mod model;
mod mtext;
mod palette;
mod sections;
mod space;
mod spline;
mod stream;
mod tolerance;
mod viewport;
mod wave3_lower;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `AutoCAD` `.dxf` drawing codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct DxfCodec;

impl CodecBackend for DxfCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(stream::detect(prefix))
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
mod lower_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wave2_tests;
#[cfg(test)]
mod wave3_tests;
