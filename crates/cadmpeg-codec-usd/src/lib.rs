// SPDX-License-Identifier: Apache-2.0
//! Read and write `OpenUSD` layers (`.usda`, `.usdc`) and packages (`.usdz`)
//! through [`cadmpeg_ir::CadIr`].
//!
//! [`UsdCodec`] detects USDA text, USDC binary (versions 0.0.1 through 0.15.0),
//! and USDZ archives from their leading bytes, composes the root layer stack
//! (sublayers, selected variants, references, payloads, inherits, specializes,
//! and instancing), and converts prims, meshes, NURBS patches/curves, and
//! `UsdPreviewSurface` materials into millimetre-normalized IR. External layer
//! references remain external prototypes. Encode writes USDA, USDC 0.8.0, or
//! USDZ.
//!
//! <!-- generated: capability usd -->
//! Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#openusd-layers)).
//! <!-- /generated: capability usd -->

mod brep;
mod color;
mod decode;
mod detect;
mod dialect;
mod ids;
mod inspect;
mod joint;
mod layers;
/// Byte-offset constants generated from `docs/layouts/usd.toml`.
mod layout;
mod loss;
mod model;
mod schema;
mod stage;
mod text;
mod usdc;
mod usdz;
mod writer;

#[doc(hidden)]
pub mod fuzz;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, NativeDemand, Product, View};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::ContainerSummary;

const TARGETS: &[TargetDescriptor] = &[
    TargetDescriptor {
        id: dialect::registry_ids::USD_USDA_1_0,
        aliases: &["usda", "1.0"],
    },
    TargetDescriptor {
        id: dialect::registry_ids::USD_USDA_1_1,
        aliases: &["1.1"],
    },
    TargetDescriptor {
        id: dialect::registry_ids::USD_USDA_1_2,
        aliases: &["1.2"],
    },
    TargetDescriptor {
        id: dialect::registry_ids::USD_USDA_1_3,
        aliases: &["1.3"],
    },
    TargetDescriptor {
        id: dialect::registry_ids::USD_USDZ,
        aliases: &["usdz"],
    },
    TargetDescriptor {
        id: dialect::registry_ids::USD_USDC_0_8_0,
        aliases: &["usdc", "0.8.0"],
    },
];

const TARGET_VERSIONS: [&str; 6] = ["1.0", "1.1", "1.2", "1.3", "1.0", "1.0"];

/// Codec for `OpenUSD` layers.
#[derive(Debug, Default, Clone, Copy)]
pub struct UsdCodec;

impl CodecBackend for UsdCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        if usdz::detect(ctx, prefix.window())? {
            return Ok(Confidence::High);
        }
        Ok(detect::confidence(prefix.window()))
    }

    fn is_package(members: &[&str]) -> bool {
        members.iter().any(|name| usdz::is_layer_name(name))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        inspect::inspect(ctx, root)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        let mut decoded = decode::decode(ctx, root)?;
        decoded.ir.state_root_definition(
            ctx,
            crate::ids::stage(),
            cadmpeg_ir::products::ExternalDocument::default(),
        )?;
        Ok(decoded)
    }
}

impl EncoderBackend for UsdCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "USD";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design)
        .without(Product::StoredStates)
        .without(Product::ModelingHistory)
        .with_native(NativeDemand::None);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    const APPLIES_DEACTIVATION: bool = true;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(TARGETS, Some(0));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        let packaged = target
            .synthesized_row()
            .is_some_and(|(_, entry)| entry.id == dialect::registry_ids::USD_USDZ);
        let binary = target
            .synthesized_row()
            .is_some_and(|(_, entry)| entry.id == dialect::registry_ids::USD_USDC_0_8_0);
        let spool = (!packaged && !binary).then_some(input.spool).flatten();
        let start = std::time::Instant::now();
        let (mut body, members, stored) =
            writer::plan(ctx, input, &target, packaged, binary, spool)?;
        let planned = start.elapsed();
        if binary {
            let text = std::str::from_utf8(&body.bytes).unwrap_or_default();
            let again = std::time::Instant::now();
            std::hint::black_box(writer::replay(text));
            let made = again.elapsed();
            let (bytes, left_out) = crate_layer(ctx, &body.bytes, stored)?;
            #[allow(clippy::print_stderr)]
            {
                eprintln!(
                    "SHARE text_bytes={} plan={planned:?} remake={made:?} color_micros={}",
                    body.bytes.len(),
                    writer::LOOKED.swap(0, std::sync::atomic::Ordering::Relaxed)
                );
            }
            body.bytes = bytes;
            body.losses
                .extend(cadmpeg_ir::codec::write::value_unwritable(
                    "USDC",
                    "leaves out the fields whose value has no USDC 0.8.0 form",
                    left_out,
                ));
            let metres = input
                .scene
                .meters_per_unit
                .map_or(1.0, cadmpeg_ir::scalar::PositiveReal::get);
            body.notes = vec![format!(
                "USDC 0.8.0 binary layer, {}",
                writer::units_note(metres)
            )];
        }
        if packaged {
            let (bytes, losses) = usdz::package_layer(&body.bytes, &members);
            body.bytes = bytes;
            body.losses.extend(losses);
            body.notes
                .push(format!("USDZ package, root layer {}", usdz::ROOT_MEMBER));
        }
        Ok(body)
    }
}

fn crate_layer(
    ctx: &DecodeContext<'_>,
    text: &[u8],
    stored: Vec<text::syntax::Value>,
) -> Result<(Vec<u8>, Vec<String>), CodecError> {
    let start = std::time::Instant::now();
    let layer = text::grammar::parse_written_layer(ctx, text, stored).inspect_err(|error| {
        debug_assert!(
            matches!(error, CodecError::ResourceLimit(_)),
            "the written layer parses: {error}"
        );
    })?;
    if let Some(limit) = ctx.resource_refusal() {
        return Err(CodecError::ResourceLimit(limit));
    }
    let parsed = start.elapsed();
    let start = std::time::Instant::now();
    let out = usdc::write::write(&layer);
    let written = start.elapsed();
    #[allow(clippy::print_stderr)]
    {
        eprintln!("SHARE parse={parsed:?} write={written:?}");
    }
    out
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
pub(crate) mod test_support;
