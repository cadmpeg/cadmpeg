// SPDX-License-Identifier: Apache-2.0
//! Read and write codec for ISO 23952 Quality Information Framework (`.qif`)
//! XML documents into and from [`cadmpeg_ir::CadIr`].
//!
//! [`QifCodec`] detects `<QIFDocument>` XML files, classifies QIF 2.0 / 2.1 /
//! 3.0 dialects, extracts header metadata, `FileUnits` conversions, product
//! hierarchy (`PartSet`, `AssemblySet`, `ComponentSet`, assembly paths,
//! transforms), ASCII `SurfaceMesh` / `FaceMesh` tessellations, point clouds,
//! and typed QIF 3.0 inspection records (datums, DRFs, features,
//! characteristics, measurement resources, rules, plans, results, statistics,
//! external references, and signature metadata) into the `qif` native
//! namespace, runs offline validation diagnostics, and writes deterministic
//! QIF 3.0 XML back out.
//!
//! <!-- generated: capability qif -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#quality-information-framework-qif)).
//! <!-- /generated: capability qif -->

mod appearances;
mod binary_mesh;
mod brep_lower;
mod brep_xml;
mod container;
mod decode;
mod dialect;
mod encode;
mod ids;
mod loss;
mod model;
mod pmi_lower;
mod validate;
mod views;
mod xml;
mod xml_exchange;
mod xml_util;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// ISO 23952 Quality Information Framework (`QIF`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct QifCodec;

impl CodecBackend for QifCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(container::detect(prefix))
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
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, token, root)
    }
}

impl EncoderBackend for QifCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "QIF";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(encode::TARGETS, Some(0));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        encode::encode(ctx, token, input, &target)
    }
}

#[cfg(test)]
mod brep_pmi_tests;
#[cfg(test)]
mod exchange_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wave2_tests;
