// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for DIN 66301 `VDA-FS` 1.0 and 2.0 (`.vda`) ASCII
//! free-form geometry files into [`cadmpeg_ir::CadIr`].
//!
//! [`VdaCodec`] detects fixed/80-column `VDA-FS` ASCII files (`HEADER / n`,
//! geometric entities, `$$` comments, and `END`), parses `HEADER`, `POINT`,
//! `PSET`, `MDI`, `CIRCLE`, `CURVE`, `SURF`, `CONS`, `FACE`, `TOP`, `GROUP`,
//! `SET`, `TMAT`, `TLIST`, `TRANS`, `COPY`, and `BEGINSET`/`ENDSET` blocks,
//! converts piecewise polynomial `CURVE` segments and tensor-product `SURF`
//! patches exactly from power basis into B-spline / NURBS carriers, and lowers
//! curves, surfaces, points, point clouds, groups, transforms, and header
//! metadata into neutral CADIR v11 with explicit typed losses for untrimmed or
//! unsupported constructs.
//!
//! <!-- generated: capability vda -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#vda-fs-vda)).
//! <!-- /generated: capability vda -->

mod decode;
mod detect;
mod dialect;
mod ids;
mod loss;
mod parser;
mod polynomial;
mod trim;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only DIN 66301 `VDA-FS` 1.0 and 2.0 (`.vda`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct VdaCodec;

impl CodecBackend for VdaCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(detect::detect(prefix.window()))
    }

    fn detect_whole_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(detect::detect_whole(input.view().window()))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        decode::inspect(ctx, root)
    }

    fn classify_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<Option<DialectLayers>, CodecError> {
        decode::classify(ctx, root).map(Some)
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
mod trim_tests;
