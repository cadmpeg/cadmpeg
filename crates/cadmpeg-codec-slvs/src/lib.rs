// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `SolveSpace` `.slvs` parametric CAD files into
//! [`cadmpeg_ir::CadIr`].
//!
//! [`SlvsCodec`] detects the binary-prefixed `SolveSpaceREVa` text header,
//! frames `Group`, `Param`, `Request`, `Entity`, `Constraint`, `Style`,
//! `Surface`, and `Curve` records under decode resource ceilings, lowers
//! cached rational Bézier `Surface` and `Curve` records (plus `is_exact=0`
//! `CurvePt` polylines) into trimmed B-rep topology with shared edges,
//! vertices, and `radial_next` rings, lowers verified parametric groups,
//! sketches, constraints, parameters, and styles into neutral design and
//! presentation records, extracts external link references, and reports
//! unverified, malformed, or unsupported records as explicit pending losses.
//!
//! <!-- generated: capability slvs -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solvespace-slvs)).
//! <!-- /generated: capability slvs -->

mod brep;
mod decode;
mod design;
mod dialect;
mod loss;
mod parser;
mod style;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `SolveSpace` `.slvs` codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct SlvsCodec;

impl CodecBackend for SlvsCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(parser::detect(prefix))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        parser::summary(ctx, root)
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
mod brep_tests;
#[cfg(test)]
mod design_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
