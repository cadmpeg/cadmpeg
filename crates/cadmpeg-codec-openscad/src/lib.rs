// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for `OpenSCAD` `.csg` (evaluated CSG tree) and `.scad`
//! (parametric script) files into [`cadmpeg_ir::CadIr`].
//!
//! [`OpenScadCodec`] detects `OpenSCAD` `.csg` and `.scad` text streams while
//! rejecting unrelated CAD and markup formats, parses top-level parameter
//! assignments, `module`/`function` declarations, `include`/`use` references,
//! control flow, and CSG call trees under bounded resource ceilings, lowers
//! parameters into CADIR design parameters, rigid primitives and booleans into
//! design features, valid `polyhedron` meshes into CADIR tessellations, and
//! external references into external assets, while reporting assumed units,
//! unevaluated procedural constructs, pending operations, and syntax/mesh
//! diagnostics as explicit losses.
//!
//! <!-- generated: capability openscad -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#openscad-csg-and-scad)).
//! <!-- /generated: capability openscad -->

mod ast;
mod csg2d;
mod decode;
mod decode_meta;
mod dialect;
mod eval;
mod extrude_mesh;
mod hull;
mod lexer;
mod loss;
mod lower_2d;
mod parser;
mod sketch;
mod transform;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only `OpenSCAD` (`.csg`, `.scad`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct OpenScadCodec;

impl CodecBackend for OpenScadCodec {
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
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, token, root)
    }
}

#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod wave2_tests;
