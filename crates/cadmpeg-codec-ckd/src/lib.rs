// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Kubotek `KeyCreator` / CADKEY (`.ckd`) containers into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`CkdCodec`] detects `KeyCreator` / CADKEY OLE2 Compound File Binary (CFBF)
//! containers and explicit CADKEY / `KeyCreator` binary `.ckd` headers while
//! strictly disambiguating against `SolidWorks`, Inventor, Alibre, `IronCAD`,
//! Solid Edge, Revit, Navisworks, `MicroStation` DGN v8, generic Office OLE2,
//! ZIP archives, and unrelated binary or prose files; extracts container and
//! stream inventory, OLE2 `SummaryInformation` and binary header metadata, and
//! bounded embedded ACIS SAT/SAB segment probes under
//! [`cadmpeg_core::decode::WorkBudget`]; and emits explicit typed `ckd/*`
//! losses for opaque `KeyCreator` entity tables, embedded ACIS B-rep body
//! lowering, layers/levels, layouts/drawings, and notes.
//!
//! <!-- generated: capability ckd -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#kubotek-keycreator--cadkey-ckd)).
//! <!-- /generated: capability ckd -->

mod acis;
mod container;
mod decode;
mod dialect;
mod loss;
mod metadata;

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only Kubotek `KeyCreator` / CADKEY (`.ckd`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct CkdCodec;

impl CodecBackend for CkdCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
    }

    fn detect_whole_impl(
        &self,
        ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, input.view())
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
mod test_support;
