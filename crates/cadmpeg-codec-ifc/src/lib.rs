// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for ISO 16739 Industry Foundation Classes (`.ifc`,
//! `.ifczip`) exchange files into [`cadmpeg_ir::CadIr`].
//!
//! [`IfcCodec`] detects ISO 10303-21 Part 21 clear-text streams that declare
//! an `IFC*` schema identifier, opens `.ifczip` packages under decode resource
//! ceilings, refuses `ifcXML` alternate encodings as
//! [`cadmpeg_core::CodecError::UnsupportedDialect`], extracts Part 21 header
//! metadata (`FILE_DESCRIPTION`, `FILE_NAME`, `FILE_SCHEMA`), normalizes
//! units, projects spatial hierarchies, relative placements, tessellated,
//! faceted, extruded, and mapped geometry, property sets, quantities,
//! materials, and surface styles into CADIR, and reports unsupported items
//! and malformed syntax as explicit losses.
//!
//! <!-- generated: capability ifc -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#industry-foundation-classes-ifc-and-ifczip)).
//! <!-- /generated: capability ifc -->

mod annotations;
mod brep;
mod clipping;
mod container;
mod csg;
mod csg_brep;
mod curves;
mod decode;
mod dialect;
mod exact_extrude;
mod facet_mesh;
mod geom_math;
mod geometry;
mod loss;
mod materials_styles;
mod nurbs_eval;
mod openings;
mod parse;
mod pcurves;
mod project;
mod tapered;
mod units;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Read-only ISO 16739 IFC (`.ifc`, `.ifczip`) codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct IfcCodec;

impl CodecBackend for IfcCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        container::detect(ctx, prefix)
    }

    fn is_package(members: &[&str]) -> bool {
        container::is_package(members)
    }

    fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
        container::is_package_member(name, start)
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
