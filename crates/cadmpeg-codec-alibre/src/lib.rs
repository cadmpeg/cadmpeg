// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Alibre Design part (`.AD_PRT`), sheet-metal
//! (`.AD_SMP`), assembly (`.AD_ASM`), and drawing (`.AD_DRW`) files into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`AlibreCodec`] detects Alibre Microsoft Compound Files from the `SAB_DATA`
//! and `STEP_DATA` directory streams. `SAB_DATA` holds a Spatial ACIS binary
//! stream decoded through `cadmpeg-asm` into neutral B-rep geometry. `STEP_DATA`
//! holds a STEP Part 21 feature model decoded into an ordered design timeline
//! of datums, sketches, features, and parameters.
//! An assembly (`.AD_ASM`) is a compound file with the `CONSTITUENTS` and
//! `STEP_DATA` streams and no `SAB_DATA` stream. Its `STEP_DATA` text lists the
//! placed components, and each component file beside the assembly decodes as a
//! part or a subassembly into a product definition that the occurrences place.
//! A drawing (`.AD_DRW`) is a compound file without `SAB_DATA` carrying Alibre
//! drawing workspace markers; its container summary, document metadata, sheet
//! and template records, and external model references decode into CADIR with
//! explicit losses for unmodeled 2D sheets, views, dimensions, and annotations.
//!
//! <!-- generated: capability alibre -->
//! Support: L4 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#alibre-design-ad_prt-and-ad_asm)).
//! <!-- /generated: capability alibre -->

mod assembly;
mod autograph;
mod configurations;
mod constraint_check;
mod container;
mod coverage;
mod decode;
mod design;
mod dialect;
mod dimension_check;
mod drawing;
mod equation;
mod expand;
mod faces;
mod frame;
#[doc(hidden)]
pub mod fuzz;
mod history;
mod hole_stream;
mod ids;
mod light_config;
mod loft_shape;
mod loss;
mod merge;
mod nested;
mod operands;
mod parameter_stream;
mod parameters;
mod part21;
mod presentation;
mod properties;
mod radius_law;
mod references;
mod selections;
mod sketch;
mod stored_body;
mod sweep_shape;
mod units;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

use dialect::registry_ids::FORMAT;

/// Read-only Alibre Design part, assembly, and drawing codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct AlibreCodec;

impl CodecBackend for AlibreCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect_prefix(ctx, prefix)
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let container = container::AlibreContainer::open(ctx, root)?;
        match container.kind() {
            container::DocumentKind::Assembly => {
                container.summary(dialect::classify_assembly(), None)
            }
            container::DocumentKind::Drawing => {
                let notes = drawing::inspect_notes(ctx, &container)?;
                container.summary_with_notes(dialect::classify_drawing(), None, notes)
            }
            container::DocumentKind::Part => {
                let sab = container.stream(ctx, container::SAB_STREAM)?;
                let kernel = dialect::kernel_stream(sab.window());
                let classification = dialect::classify(sab.window(), kernel.as_ref());
                container.summary(classification, kernel.as_ref())
            }
        }
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        let container = container::AlibreContainer::open(ctx, root)?;
        match container.kind() {
            container::DocumentKind::Part => {
                decode::decode_part(ctx, token, root, &container, &mut nested::Facts::default())
            }
            container::DocumentKind::Assembly => expand::decode_assembly(
                ctx,
                token,
                root,
                &container,
                None,
                &mut expand::Expansion::default(),
                &mut nested::Facts::default(),
            ),
            container::DocumentKind::Drawing => drawing::decode_drawing(ctx, root, &container),
        }
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
