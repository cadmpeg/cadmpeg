// SPDX-License-Identifier: Apache-2.0
//! Meshes and wire bodies of the tessellation sections of one stream.
//!
//! A tessellation entry becomes at most one mesh (or one wire body), in the
//! coordinates of the representation item that shows it. Who owns it is decided
//! by the product structure: a mesh leaves here with [`Meshed::Unresolved`], or
//! with [`Meshed::Body`] when its item also has an exact body.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod normals;
mod solid;
#[cfg(test)]
mod tests;
mod wire;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, FaceId, TessellationId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::PrcLossCode;
use crate::model::common::MAX_ENTITY_DEPTH;
use crate::model::geom::TopoBody;
use crate::model::tess::TessItem;
use crate::model::tree::RepresentationItem;
use crate::model::{PrcFileStructure, PrcStreamModel};

pub(crate) use solid::MeshError;

/// What the tessellation entries of one stream lower to, keyed by
/// [`ids::tessellation_id`].
#[derive(Debug, Default)]
pub(crate) struct StreamMeshes {
    pub(crate) meshes: BTreeMap<TessellationId, Tessellation>,
    pub(crate) wires: BTreeMap<TessellationId, BodyId>,
}

/// How the representation items use one tessellation entry.
#[derive(Debug, Default)]
struct Use {
    /// The exact body of the first item that has a lowered one.
    body: Option<(BodyId, usize, usize)>,
    /// Whether an item without an exact body shows the entry.
    without_body: bool,
}

/// Lowers every mesh and wire of `stream`. Exact bodies must already be in
/// `ir`. `unit_mm` is the length of one stream unit in millimetres.
pub(crate) fn lower_stream_meshes(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    stream_idx: usize,
    stream: &PrcStreamModel,
    unit_mm: f64,
    losses: &mut Vec<LossNote>,
) -> Result<StreamMeshes, CodecError> {
    let bodies: BTreeSet<BodyId> = ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
    let faces: BTreeSet<FaceId> = ir.geometry.faces.iter().map(|f| f.id.clone()).collect();
    let mut out = StreamMeshes::default();
    for (fs_idx, fs) in stream.file_structures.iter().enumerate() {
        let Some(section) = &fs.tessellation else {
            continue;
        };
        let uses = item_uses(stream_idx, fs_idx, fs, &bodies)?;
        for (index, item) in section.items.iter().enumerate() {
            let id = ids::tessellation_id(stream_idx, fs_idx, index)?;
            let used = uses.get(&index);
            let owner = format!("PRC file structure {fs_idx}, tessellation {index}");
            let lowered = match item {
                TessItem::Solid(tess) => solid::plain(ctx, tess, unit_mm, &owner, losses),
                TessItem::SolidCompressed(tess) => {
                    solid::compressed(ctx, tess, unit_mm, &owner, losses)
                }
                TessItem::Wire(tess) => {
                    if used.is_some_and(|used| !used.without_body) {
                        continue;
                    }
                    let key = format!("s{stream_idx}-f{fs_idx}-t{index}");
                    match wire::lower(ctx, ir, tess, unit_mm, &key, &owner, losses) {
                        Ok(Some(body)) => {
                            out.wires.insert(id, body);
                        }
                        Ok(None) => {}
                        Err(err) => report(err, &owner, losses)?,
                    }
                    continue;
                }
                TessItem::Markup(_) => continue,
            };
            let built = match lowered {
                Ok(Some(built)) => built,
                Ok(None) => continue,
                Err(err) => {
                    report(err, &owner, losses)?;
                    continue;
                }
            };
            let link = match used.and_then(|used| used.body.as_ref()) {
                Some((body, context, body_index)) => Some((
                    body.clone(),
                    if topo_body(fs, *context, *body_index).is_none_or(TopoBody::states_face_order)
                    {
                        linked_faces(
                            (stream_idx, fs_idx, *context, *body_index),
                            built.face_count(),
                            built.face_count_is_stated(),
                            &faces,
                        )?
                    } else {
                        Vec::new()
                    },
                )),
                None => None,
            };
            match built.finish(id.clone(), link) {
                Ok(mesh) => {
                    ctx.charge_entities(u64_from_index(mesh.vertex_count()), "PRC mesh")?;
                    ctx.charge_entities(u64_from_index(mesh.triangle_count()), "PRC mesh")?;
                    out.meshes.insert(id, mesh);
                }
                Err(err) => report(err, &owner, losses)?,
            }
        }
    }
    Ok(out)
}

fn topo_body(fs: &PrcFileStructure, context: usize, body: usize) -> Option<&TopoBody> {
    fs.geometry
        .as_ref()?
        .contexts
        .get(context)?
        .bodies
        .get(body)
}

/// Records a malformed entry; resource limits end the decode.
fn report(err: MeshError, owner: &str, losses: &mut Vec<LossNote>) -> Result<(), CodecError> {
    match err {
        MeshError::Limit(err) => Err(err),
        MeshError::Invalid(detail) => {
            losses.push(PrcLossCode::TessellationInvalid.note(format!("{owner}: {detail}")));
            Ok(())
        }
    }
}

/// The exact face of each tessellation face: face `i` of the mesh is face `i`
/// of the body in connex, shell and face order, which is how face identities
/// are numbered.
fn linked_faces(
    (stream, fs, context, body): (usize, usize, usize, usize),
    count: usize,
    count_is_stated: bool,
    faces: &BTreeSet<FaceId>,
) -> Result<Vec<Option<FaceId>>, CodecError> {
    let mut out = Vec::new();
    for index in 0..count {
        let id = ids::face_id(stream, fs, context, body, index)?;
        out.push(faces.contains(&id).then_some(id));
    }
    // A body with a face past the last mesh face is not numbered alike.
    if count_is_stated && faces.contains(&ids::face_id(stream, fs, context, body, count)?) {
        out.fill(None);
    }
    Ok(out)
}

/// Collects, for one file structure, which items show each tessellation entry.
fn item_uses(
    stream_idx: usize,
    fs_idx: usize,
    fs: &PrcFileStructure,
    bodies: &BTreeSet<BodyId>,
) -> Result<BTreeMap<usize, Use>, CodecError> {
    let mut uses = BTreeMap::<usize, Use>::new();
    let Some(tree) = &fs.tree else {
        return Ok(uses);
    };
    let mut pending: Vec<(&RepresentationItem, usize)> = tree
        .parts
        .iter()
        .flat_map(|part| &part.representation_items)
        .map(|item| (item, 0))
        .collect();
    while let Some((item, depth)) = pending.pop() {
        let (content, exact) = match item {
            RepresentationItem::Wrapper { inner, .. } => {
                if let Some(deeper) = depth.checked_add(1).filter(|&d| d <= MAX_ENTITY_DEPTH) {
                    pending.push((inner, deeper));
                }
                continue;
            }
            RepresentationItem::Set { items, .. } => {
                if let Some(deeper) = depth.checked_add(1).filter(|&d| d <= MAX_ENTITY_DEPTH) {
                    pending.extend(items.iter().map(|item| (item, deeper)));
                }
                continue;
            }
            RepresentationItem::BrepModel {
                content,
                exact_geometry,
                ..
            }
            | RepresentationItem::Curve {
                content,
                exact_geometry,
                ..
            }
            | RepresentationItem::Plane {
                content,
                exact_geometry,
                ..
            } => (content, *exact_geometry),
            RepresentationItem::PolyBrepModel { content, .. }
            | RepresentationItem::PolyWire { content, .. } => (content, None),
            RepresentationItem::Direction { .. }
            | RepresentationItem::PointSet { .. }
            | RepresentationItem::CoordinateSystem(_) => continue,
        };
        let Some(index) = position(content.biased_index_tessellation) else {
            continue;
        };
        let body = match exact.map(|(context, body)| (position(context), position(body))) {
            Some((Some(context), Some(body))) => {
                let id = ids::body_id(stream_idx, fs_idx, context, body)?;
                bodies.contains(&id).then_some((id, context, body))
            }
            _ => None,
        };
        let used = uses.entry(index).or_default();
        match body {
            Some(body) => {
                used.body.get_or_insert(body);
            }
            None => used.without_body = true,
        }
    }
    Ok(uses)
}

/// The position a biased index names; zero names nothing.
fn position(biased: u32) -> Option<usize> {
    usize::try_from(biased.checked_sub(1)?).ok()
}

/// A placeholder owner for a mesh the product structure has not claimed.
pub(crate) fn owner_of(link: Option<(BodyId, Vec<FaceId>)>) -> Meshed {
    match link {
        Some((body, faces)) => Meshed::Body { body, faces },
        None => Meshed::Unresolved,
    }
}
