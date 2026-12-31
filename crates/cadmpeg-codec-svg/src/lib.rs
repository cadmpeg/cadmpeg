// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for W3C Scalable Vector Graphics 1.1 / 2.0 (`.svg`) 2D
//! CAD and sketch exchange files into [`cadmpeg_ir::CadIr`].
//!
//! [`SvgCodec`] detects `<svg>` XML documents (including XML declarations,
//! DOCTYPE declarations, comments, and `svg:` namespace prefixes) while
//! rejecting non-SVG XML formats, parses physical units (`mm`, `cm`, `in`,
//! `pt`, `pc`, `px` at 96 DPI), `viewBox` / `preserveAspectRatio`, nested `<g>`
//! groups with full 2D `transform` lists, bounded `<defs>` / `<use>` expansion
//! with cycle detection, basic shapes (`<line>`, `<rect>` with `rx`/`ry`,
//! `<circle>`, `<ellipse>`, `<polyline>`, `<polygon>`), and full W3C `<path>`
//! geometry (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `S/s`, `Q/q`, `T/t`, `A/a`,
//! `Z/z`), bounded CSS `<style>` cascade and numeric/core color resolution
//! into `Appearance`, `AppearanceBinding`, and `PresentationLayer` records,
//! `<text>`/`<tspan>` lowering into `EntityForm::Text`, and `fill-rule`
//! (`nonzero` / `evenodd`) outer/hole loop classification, with explicit typed
//! losses for unprojected styling, paint servers, filters, `<textPath>`,
//! raster images, and scripts.
//!
//! <!-- generated: capability svg -->
//! Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#scalable-vector-graphics-svg)).
//! <!-- /generated: capability svg -->

mod css;
mod decode;
mod dialect;
mod loops;
mod loss;
mod parse;
mod path;
mod text;
mod textpath;
mod transform;
mod units;
mod xml_scan;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only W3C SVG 1.1 / 2.0 (`.svg`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct SvgCodec;

impl CodecBackend for SvgCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(parse::detect(prefix))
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
mod test_support;
#[cfg(test)]
mod wave1_tests;
#[cfg(test)]
mod wave2_tests;
