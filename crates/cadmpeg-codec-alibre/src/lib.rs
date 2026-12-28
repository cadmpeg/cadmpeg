// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Alibre Design part (`.AD_PRT`), sheet-metal
//! (`.AD_SMP`), and assembly (`.AD_ASM`) files into [`cadmpeg_ir::CadIr`].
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

use cadmpeg_container::compound::CompoundPrefixProbe;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

use dialect::registry_ids::FORMAT;

/// Read-only Alibre Design part codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct AlibreCodec;

impl CodecBackend for AlibreCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        let probe = CompoundPrefixProbe::inspect(ctx, View::over_retained(prefix.window()))?;
        let CompoundPrefixProbe::DirectoryEvidence { paths, .. } = probe else {
            return Ok(Confidence::No);
        };
        Ok(
            if container::document_kind(|path| paths.has(path)).is_some() {
                Confidence::High
            } else {
                Confidence::No
            },
        )
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let container = container::AlibreContainer::open(ctx, root)?;
        if container.kind() == container::DocumentKind::Assembly {
            return container.summary(dialect::classify_assembly(), None);
        }
        let sab = container.stream(ctx, container::SAB_STREAM)?;
        let kernel = dialect::kernel_stream(sab.window());
        let classification = dialect::classify(kernel.as_ref());
        container.summary(classification, kernel.as_ref())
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
        }
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
