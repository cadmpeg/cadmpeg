// SPDX-License-Identifier: Apache-2.0
//! Sheet bodies beside solid bodies in an IGES version that defines the
//! manifold solid B-rep (Type 186) and no open shell (Type 514 Form 2). The
//! writer states the faces of a document either all as B-rep faces or all as
//! trimmed surfaces, so it writes the sheet bodies as a document of their own.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

/// The document without its sheet bodies, and the sheet bodies with the
/// records they use. The first document keeps each record that no sheet body
/// uses, and both hold a record that both use. `None` where `version` states
/// both kinds of body in one form, where one kind is absent, or where a sheet
/// body and another body use records of one another.
pub(super) fn without_sheets(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Result<Option<[CadIr; 2]>, CodecError> {
    let geometry = &ir.geometry;
    let bodies = |kind: BodyKind| {
        geometry
            .bodies
            .iter()
            .filter(move |body| body.kind == kind)
            .map(|body| body.id.as_str())
    };
    if !version.defines_solids()
        || version.defines_open_shells()
        || bodies(BodyKind::Solid).next().is_none()
        || bodies(BodyKind::Sheet).next().is_none()
    {
        return Ok(None);
    }
    let references = references(ctx, ir)?;
    let sheets = reached(&references, bodies(BodyKind::Sheet));
    let rest = reached(
        &references,
        references.keys().copied().filter(|id| !sheets.contains(id)),
    );
    if bodies(BodyKind::Solid).any(|body| sheets.contains(body))
        || bodies(BodyKind::Sheet).any(|body| rest.contains(body))
    {
        return Ok(None);
    }
    Ok(Some([selected(ir, &rest), selected(ir, &sheets)]))
}

/// The geometry records that each geometry record names, by id, with the
/// regions, shells and faces that name a body, region or shell as their
/// owner under that owner.
fn references<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
) -> Result<BTreeMap<&'ir str, BTreeSet<&'ir str>>, CodecError> {
    let geometry = &ir.geometry;
    let mut references = BTreeMap::<&str, BTreeSet<&str>>::new();
    macro_rules! index {
        ($($arena:ident),*) => {$(
            for record in &geometry.$arena {
                references.entry(record.identity()).or_default();
            }
        )*};
    }
    index!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
    let ids = references.keys().copied().collect::<BTreeSet<_>>();
    macro_rules! follow {
        ($($arena:ident),*) => {$(
            for record in &geometry.$arena {
                let named = references.entry(record.identity()).or_default();
                record.visit_references(ctx, &mut |target| {
                    named.extend(ids.get(target).copied());
                    Ok(())
                })?;
            }
        )*};
    }
    follow!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
    let owned = geometry
        .regions
        .iter()
        .map(|region| (region.body.as_str(), region.id.as_str()))
        .chain(
            geometry
                .shells
                .iter()
                .map(|shell| (shell.region.as_str(), shell.id.as_str())),
        )
        .chain(
            geometry
                .faces
                .iter()
                .map(|face| (face.shell.as_str(), face.id.as_str())),
        );
    for (owner, id) in owned {
        if let Some(named) = references.get_mut(owner) {
            named.insert(id);
        }
    }
    Ok(references)
}

/// `roots` and each record that a reached record names.
fn reached<'ir>(
    references: &BTreeMap<&'ir str, BTreeSet<&'ir str>>,
    roots: impl Iterator<Item = &'ir str>,
) -> BTreeSet<&'ir str> {
    let mut reached = BTreeSet::new();
    let mut pending = roots.collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        if reached.insert(id) {
            pending.extend(references.get(id).into_iter().flatten().copied());
        }
    }
    reached
}

/// `ir` with the geometry records in `kept` only.
fn selected(ir: &CadIr, kept: &BTreeSet<&str>) -> CadIr {
    let mut part = ir.clone();
    let geometry = &mut part.geometry;
    macro_rules! retain {
        ($($arena:ident),*) => {$(
            geometry.$arena.retain(|record| kept.contains(record.identity()));
        )*};
    }
    retain!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
    part
}

#[cfg(test)]
mod tests;
