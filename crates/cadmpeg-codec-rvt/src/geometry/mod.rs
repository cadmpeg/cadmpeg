// SPDX-License-Identifier: Apache-2.0
//! Exact saved-geometry decoder for Revit channel-103 element graphics records.

pub(crate) mod brep;
pub(crate) mod curves;
pub(crate) mod mesh;
pub(crate) mod surfaces;
pub(crate) mod traversal;
pub(crate) mod wires;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod visibility_tests;

use std::collections::BTreeMap;

use cadmpeg_ir::ids::{BodyId, FaceId, ProductDefinitionId, TessellationId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::geometry::brep::FaceMaterialRef;
use crate::geometry::mesh::MeshMaterialRef;
use crate::ids::DocKey;
use crate::loss::RvtLossCode;
use crate::reader::ObjectGraph;

/// Decoded geometry owned by one Revit element record.
#[derive(Debug, Default)]
pub(crate) struct ElementGeometry {
    pub(crate) bodies: Vec<BodyId>,
    pub(crate) tessellations: Vec<TessellationId>,
    pub(crate) face_materials: Vec<(FaceId, FaceMaterialRef)>,
    pub(crate) mesh_materials: Vec<(TessellationId, MeshMaterialRef)>,
    pub(crate) instance_count: usize,
    pub(crate) has_own_model_bodies: bool,
}

/// Aggregate counters collected while decoding channel-103 geometry.
#[derive(Debug, Default, Clone)]
pub(crate) struct GeometryStats {
    pub(crate) records_decoded: usize,
    pub(crate) records_empty: usize,
    pub(crate) records_malformed: usize,
    pub(crate) solid_bodies: usize,
    pub(crate) sheet_bodies: usize,
    pub(crate) wire_bodies: usize,
    pub(crate) meshes: usize,
    pub(crate) faces: usize,
    pub(crate) edges: usize,
    pub(crate) laminar_edges: usize,
    pub(crate) empty_trim_faces_skipped: usize,
    pub(crate) openings_skipped: usize,
    pub(crate) cut_branches_skipped: usize,
    pub(crate) view_branches_skipped: usize,
    pub(crate) detail_branches_skipped: usize,
    pub(crate) helper_nodes_skipped: usize,
    pub(crate) forbidden_instances_skipped: usize,
    pub(crate) max_edge_gap_mm: f64,
}

/// Ownership and class metadata for decoding one channel-103 element graph.
pub(crate) struct ElementGeomCtx<'a> {
    pub(crate) doc: DocKey,
    pub(crate) elem_id: u64,
    pub(crate) owner_class: &'a str,
    pub(crate) owner_def: &'a ProductDefinitionId,
    pub(crate) gstyle_categories: Option<&'a BTreeMap<u64, i64>>,
}

/// Decodes one element's channel-103 `ObjectGraph` into exact CADIR B-rep
/// bodies, tessellations, and wire bodies attached to `ctx.owner_def`.
///
/// One malformed solid, surface, curve, or mesh emits a precise loss note and
/// leaves the rest of the element and document intact.
pub(crate) fn decode_element_geometry(
    ctx: &ElementGeomCtx<'_>,
    graph: &ObjectGraph,
    ir: &mut CadIr,
    stats: &mut GeometryStats,
    losses: &mut Vec<LossNote>,
) -> ElementGeometry {
    let doc = ctx.doc;
    let elem_id = ctx.elem_id;
    let owner_class = ctx.owner_class;
    let owner_def = ctx.owner_def;
    let mut out = ElementGeometry::default();
    if traversal::is_opening_or_void_class(owner_class) {
        stats.openings_skipped += 1;
        return out;
    }
    let collected = traversal::collect_model_items_with_categories(graph, ctx.gstyle_categories);
    for (node_idx, reason) in &collected.dropped_nodes {
        losses.push(RvtLossCode::RecordMalformed.note(format!(
            "element {elem_id}: graphics node {node_idx} {reason}"
        )));
    }
    stats.cut_branches_skipped += collected.skipped_cut_branches;
    stats.view_branches_skipped += collected.skipped_view_branches;
    stats.detail_branches_skipped += collected.skipped_detail_branches;
    stats.helper_nodes_skipped += collected.skipped_helper_nodes;
    stats.forbidden_instances_skipped += collected.skipped_forbidden_instances;
    out.has_own_model_bodies = collected.has_own_model_bodies();
    out.instance_count = collected.instance_count;

    let mut next_body = 0_u32;
    let mut next_tess = 0_u32;
    let mut alloc = brep::GeomAlloc::new(doc, elem_id);

    for &geom_idx in &collected.solids {
        if let Some(res) =
            brep::emit_geometry_solid(&mut alloc, next_body, graph, geom_idx, ir, losses)
        {
            next_body += 1;
            match res.kind {
                cadmpeg_ir::topology::BodyKind::Solid => stats.solid_bodies += 1,
                cadmpeg_ir::topology::BodyKind::Sheet => stats.sheet_bodies += 1,
                cadmpeg_ir::topology::BodyKind::Wire => stats.wire_bodies += 1,
                cadmpeg_ir::topology::BodyKind::General => stats.solid_bodies += 1,
            }
            stats.faces += res.face_count;
            stats.edges += res.edge_count;
            stats.laminar_edges += res.laminar_edge_count;
            stats.empty_trim_faces_skipped += res.empty_trim_faces_skipped;
            if res.max_edge_gap_mm > stats.max_edge_gap_mm {
                stats.max_edge_gap_mm = res.max_edge_gap_mm;
            }
            out.bodies.push(res.body_id);
            out.face_materials.extend(res.face_materials);
        }
    }

    for &mesh_idx in &collected.meshes {
        let mesh_ctx = mesh::MeshEmitCtx {
            doc,
            elem_id,
            part_idx: next_tess,
            owner_def: owner_def.clone(),
        };
        if let Some(res) = mesh::emit_polymesh(&mesh_ctx, graph, mesh_idx, ir, losses) {
            next_tess += 1;
            stats.meshes += 1;
            out.mesh_materials
                .push((res.tessellation_id.clone(), res.material));
            out.tessellations.push(res.tessellation_id);
        }
    }

    let wire_points = if owner_class == "FamilyInstance" {
        &[][..]
    } else {
        collected.points.as_slice()
    };
    if let Some(wire_id) = wires::emit_wire_body(
        &mut wires::WireAlloc {
            doc,
            elem_id,
            next_shell: &mut alloc.next_shell,
            next_curve: &mut alloc.next_curve,
            next_edge: &mut alloc.next_edge,
            next_vertex: &mut alloc.next_vertex,
            next_point: &mut alloc.next_point,
        },
        next_body,
        graph,
        &collected.curves,
        wire_points,
        ir,
        losses,
    ) {
        stats.wire_bodies += 1;
        out.bodies.push(wire_id);
    }

    if out.bodies.is_empty()
        && out.tessellations.is_empty()
        && out.instance_count == 0
        && is_physical_model_class(owner_class)
    {
        losses.push(RvtLossCode::GeometryMissing.note(format!(
            "element {elem_id} ({owner_class}): no saved 3D model geometry in channel 103"
        )));
    }

    out
}

/// Returns `true` for physical building/model element classes expected to carry
/// saved geometry when regenerated.
fn is_physical_model_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "SWall"
            | "ArcWall"
            | "FaceWall"
            | "Floor"
            | "Roof"
            | "ProfileRoof"
            | "Ceiling"
            | "BuildingPad"
            | "StairsRun"
            | "StairsLanding"
            | "SiteSurface"
            | "Toposolid"
            | "RbsPipeCurve"
            | "RbsDuctCurve"
            | "RbsFlexDuctCurve"
            | "CableTray"
            | "RbsConduitCurve"
            | "DirectShape"
    )
}
