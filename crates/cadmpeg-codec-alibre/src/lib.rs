// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Alibre Design part (`.AD_PRT`) and sheet-metal
//! (`.AD_SMP`) files into [`cadmpeg_ir::CadIr`].
//!
//! [`AlibreCodec`] detects Alibre Microsoft Compound Files from the `SAB_DATA`
//! and `STEP_DATA` directory streams. `SAB_DATA` holds a Spatial ACIS binary
//! stream decoded through `cadmpeg-asm` into neutral B-rep geometry. `STEP_DATA`
//! holds a STEP Part 21 feature model decoded into an ordered design timeline
//! of datums, sketches, features, and parameters.
//!
//! <!-- generated: capability alibre -->
//! Support: L4 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#alibre-design-ad_prt)).
//! <!-- /generated: capability alibre -->

mod autograph;
mod container;
mod coverage;
mod decode;
mod design;
mod dialect;
#[doc(hidden)]
pub mod fuzz;
mod history;
mod loss;
mod part21;
mod selections;

use cadmpeg_container::compound::CompoundPrefixProbe;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::ContainerSummary;

use dialect::registry_ids::FORMAT;

/// Read-only Alibre Design part codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct AlibreCodec;

impl CodecBackend for AlibreCodec {
    const FORMAT: FormatId = FormatId::new(FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        let probe = CompoundPrefixProbe::inspect(ctx, View::over_retained(prefix.window()))?;
        let CompoundPrefixProbe::DirectoryEvidence { paths, .. } = probe else {
            return Ok(Confidence::No);
        };
        Ok(if container::has_alibre_evidence(&paths) {
            Confidence::High
        } else {
            Confidence::No
        })
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let container = container::AlibreContainer::open(ctx, root)?;
        let sab = container.stream(ctx, container::SAB_STREAM)?;
        let kernel = dialect::kernel_stream(sab.window());
        let classification = dialect::classify(kernel.as_ref());
        container.summary(classification, kernel.as_ref())
    }

    fn decode_impl(&self, ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
        decode::decode(ctx, root)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
