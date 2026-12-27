// SPDX-License-Identifier: Apache-2.0
//! Sheet bodies beside solid bodies in an IGES version that defines the
//! manifold solid B-rep (Type 186) and no open shell (Type 514 Form 2). The
//! writer states the faces of a document either all as B-rep faces or all as
//! trimmed surfaces, so it writes the sheet bodies as a document of their own.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::carrier_use::BodyPart;
use cadmpeg_ir::topology::{BodyKind, Coedge};
use cadmpeg_ir::CadIr;

/// The document without its sheet bodies, and the sheet bodies with the
/// records they use. The first document keeps each record that no sheet body
/// uses, and both hold a record that both use. `None` where `version` states
/// both kinds of body in one form, where one kind is absent, or where a radial
/// ring joins a sheet body to another body.
pub(super) fn without_sheets(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Result<Option<[CadIr; 2]>, CodecError> {
    let geometry = &ir.geometry;
    let lacks = |kind: BodyKind| !geometry.bodies.iter().any(|body| body.kind == kind);
    if !version.defines_solids()
        || version.defines_open_shells()
        || lacks(BodyKind::Solid)
        || lacks(BodyKind::Sheet)
    {
        return Ok(None);
    }
    let sheet_bodies = (geometry.bodies.iter())
        .filter(|body| body.kind == BodyKind::Sheet)
        .map(|body| &body.id);
    let sheets = BodyPart::new(ctx, geometry, sheet_bodies)?;
    let crosses = |coedge: &Coedge| {
        sheets.used.contains(coedge.id.as_str())
            != sheets.used.contains(coedge.radial_next.as_str())
    };
    if geometry.coedges.iter().any(crosses) {
        return Ok(None);
    }
    let part = |keep: &dyn Fn(&str) -> bool| {
        let mut part = ir.clone();
        part.geometry.cut_to(keep);
        part
    };
    Ok(Some([
        part(&|id| !sheets.alone.contains(id)),
        part(&|id| sheets.used.contains(id)),
    ]))
}

#[cfg(test)]
mod tests;
