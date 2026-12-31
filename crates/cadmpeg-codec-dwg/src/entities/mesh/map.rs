// SPDX-License-Identifier: Apache-2.0
//! Maps parsed DWG face, solid, trace, polygon mesh, polyface mesh, and
//! subdivision mesh entities into CADIR `Tessellation` and `SubdSurface` records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::any::Any;
use std::collections::HashMap;

use cadmpeg_ir::ids::{IdentityKey, SubdId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::subd::{
    SubdCage, SubdEdge, SubdEdgeTag, SubdEdgeUse, SubdFace, SubdScheme, SubdSurface, SubdVertex,
    SubdVertexTag,
};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};

use crate::entities::curves::map::{
    bump_count, collect_owned_vertex_indices, source_assoc, wrap_next_index, MapContext,
};
use crate::ids::{self, ObjectKey};
use crate::model::ObjectPayload;
use crate::space;

use super::{
    Face3dEntity, PolylineMeshEntity, PolylinePfaceEntity, SolidTraceEntity, SubdMeshEntity,
    VertexMeshEntity, VertexPfaceEntity, VertexPfaceFaceEntity,
};

pub(crate) fn try_map_mesh(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    payload: &Box<dyn Any>,
) -> bool {
    if let Some(e) = payload.downcast_ref::<Face3dEntity>() {
        map_3dface(ctx, def_idx, key, e)
    } else if let Some(e) = payload.downcast_ref::<SolidTraceEntity>() {
        map_solid_trace(ctx, def_idx, key, e)
    } else if let Some(e) = payload.downcast_ref::<PolylineMeshEntity>() {
        map_polyline_mesh(ctx, def_idx, key, e)
    } else if let Some(e) = payload.downcast_ref::<PolylinePfaceEntity>() {
        map_polyline_pface(ctx, def_idx, key, e)
    } else if let Some(e) = payload.downcast_ref::<SubdMeshEntity>() {
        map_subd_mesh(ctx, def_idx, key, e)
    } else {
        false
    }
}

fn push_tessellation(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    vertices_mm: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    feature_edges: Vec<[u32; 2]>,
    name: Option<&str>,
) -> bool {
    if vertices_mm.len() < 3 || triangles.is_empty() {
        return false;
    }
    let points: Vec<Point3> = vertices_mm
        .into_iter()
        .map(|p| Point3::new(p[0], p[1], p[2]))
        .collect();
    let tid = ids::tessellation_id(key);
    let Ok(mut tess) = Tessellation::new(
        tid,
        TessellationMesh::List {
            vertices: points,
            triangles,
        },
        Vec::new(),
    ) else {
        return false;
    };
    let mut feature_edges: Vec<[u32; 2]> = feature_edges
        .into_iter()
        .filter(|&[a, b]| a != b)
        .map(|[a, b]| if a < b { [a, b] } else { [b, a] })
        .collect();
    feature_edges.sort_unstable();
    feature_edges.dedup();
    if !feature_edges.is_empty() {
        if let Ok(with_edges) = tess.clone().with_feature_edges(feature_edges) {
            tess = with_edges;
        }
    }
    tess.source_object = source_assoc(key);
    tess.of = Meshed::Definition {
        definition: ctx.def_id(def_idx),
        name: name.and_then(|n| cadmpeg_core::text::NonBlankString::new(n.to_owned())),
        color: None,
        visible: None,
    };
    ctx.ir.model.tessellations.push(tess);
    true
}

type FaceMeshParts<'a> = (Vec<[f64; 3]>, Vec<[u32; 3]>, &'a [(u32, u32, u16)]);

fn map_3dface(ctx: &mut MapContext<'_>, def_idx: usize, key: ObjectKey, e: &Face3dEntity) -> bool {
    let c: [[f64; 3]; 4] = e.corners.map(|p| space::wcs_to_mm(p, ctx.mm_per_unit));
    let is_tri = c[2] == c[3];
    let (verts, mut tris, edge_pairs): FaceMeshParts<'_> = if is_tri {
        (
            vec![c[0], c[1], c[2]],
            vec![[0, 1, 2]],
            &[(0, 1, 1), (1, 2, 2), (2, 0, 4)],
        )
    } else {
        (
            c.to_vec(),
            vec![[0, 1, 2], [0, 2, 3]],
            &[(0, 1, 1), (1, 2, 2), (2, 3, 4), (3, 0, 8)],
        )
    };
    let idx = cadmpeg_core::decode::index_from_u32;
    tris.retain(|&[a, b, d]| {
        verts[idx(a)] != verts[idx(b)]
            && verts[idx(b)] != verts[idx(d)]
            && verts[idx(d)] != verts[idx(a)]
    });
    let mut visible_edges = Vec::new();
    for &(a, b, bit) in edge_pairs {
        if (e.invis_flags & bit) == 0 {
            visible_edges.push([a, b]);
        }
    }
    push_tessellation(
        ctx,
        def_idx,
        key,
        verts,
        tris,
        visible_edges,
        Some("3dface"),
    )
}

fn map_solid_trace(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &SolidTraceEntity,
) -> bool {
    // AutoCAD stores SOLID/TRACE corners in bowtie order; perimeter is 0 -> 1 -> 3 -> 2.
    let to_wcs =
        |p: [f64; 2]| space::ocs_to_wcs_mm([p[0], p[1], e.elevation], e.extrusion, ctx.mm_per_unit);
    let c0 = to_wcs(e.corners_ocs[0]);
    let c1 = to_wcs(e.corners_ocs[1]);
    let c2 = to_wcs(e.corners_ocs[2]);
    let c3 = to_wcs(e.corners_ocs[3]);
    let is_tri = e.corners_ocs[2] == e.corners_ocs[3];
    let has_thick = e.thickness.is_finite() && e.thickness != 0.0;
    let label = if e.is_trace { "trace" } else { "solid" };

    if has_thick {
        let (_, _, az) = space::arbitrary_axis_frame(e.extrusion);
        let t = e.thickness * ctx.mm_per_unit;
        let up = |p: [f64; 3]| [p[0] + az[0] * t, p[1] + az[1] * t, p[2] + az[2] * t];
        let (mut b_pts, mut t_pts) = if is_tri {
            (vec![c0, c1, c2], vec![up(c0), up(c1), up(c2)])
        } else {
            (vec![c0, c1, c3, c2], vec![up(c0), up(c1), up(c3), up(c2)])
        };
        let e1 = [
            b_pts[1][0] - b_pts[0][0],
            b_pts[1][1] - b_pts[0][1],
            b_pts[1][2] - b_pts[0][2],
        ];
        let e2 = [
            b_pts[2][0] - b_pts[0][0],
            b_pts[2][1] - b_pts[0][1],
            b_pts[2][2] - b_pts[0][2],
        ];
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let d = [
            t_pts[0][0] - b_pts[0][0],
            t_pts[0][1] - b_pts[0][1],
            t_pts[0][2] - b_pts[0][2],
        ];
        if n[0] * d[0] + n[1] * d[1] + n[2] * d[2] < 0.0 {
            std::mem::swap(&mut b_pts, &mut t_pts);
        }
        let (verts, tris) = if is_tri {
            (
                vec![b_pts[0], b_pts[1], b_pts[2], t_pts[0], t_pts[1], t_pts[2]],
                vec![
                    [0, 2, 1],
                    [3, 4, 5],
                    [0, 1, 4],
                    [0, 4, 3],
                    [1, 2, 5],
                    [1, 5, 4],
                    [2, 0, 3],
                    [2, 3, 5],
                ],
            )
        } else {
            (
                vec![
                    b_pts[0], b_pts[1], b_pts[2], b_pts[3], t_pts[0], t_pts[1], t_pts[2], t_pts[3],
                ],
                vec![
                    [0, 2, 1],
                    [0, 3, 2],
                    [4, 5, 6],
                    [4, 6, 7],
                    [0, 1, 5],
                    [0, 5, 4],
                    [1, 2, 6],
                    [1, 6, 5],
                    [2, 3, 7],
                    [2, 7, 6],
                    [3, 0, 4],
                    [3, 4, 7],
                ],
            )
        };
        return push_tessellation(ctx, def_idx, key, verts, tris, Vec::new(), Some(label));
    }

    if is_tri {
        push_tessellation(
            ctx,
            def_idx,
            key,
            vec![c0, c1, c2],
            vec![[0, 1, 2]],
            vec![[0, 1], [1, 2], [2, 0]],
            Some(label),
        )
    } else {
        push_tessellation(
            ctx,
            def_idx,
            key,
            vec![c0, c1, c3, c2],
            vec![[0, 1, 2], [0, 2, 3]],
            vec![[0, 1], [1, 2], [2, 3], [3, 0]],
            Some(label),
        )
    }
}

fn map_polyline_mesh(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    entity: &PolylineMeshEntity,
) -> bool {
    let indices = collect_owned_vertex_indices(ctx.db, &entity.vertices);
    let mut regular = Vec::new();
    let mut smooth = Vec::new();
    for idx in indices {
        let ObjectPayload::Slice(ref payload) = ctx.db.objects[idx.index()].payload else {
            continue;
        };
        let Some(v) = payload.downcast_ref::<VertexMeshEntity>() else {
            continue;
        };
        let p = space::wcs_to_mm(v.point, ctx.mm_per_unit);
        if (v.flags & 0x08) != 0 {
            smooth.push(p);
        } else if (v.flags & 0x10) == 0 {
            regular.push(p);
        }
    }
    let (verts, rows, cols) = if (entity.flags & 0x04) != 0
        && !smooth.is_empty()
        && entity.m_density >= 2
        && entity.n_density >= 2
    {
        (
            smooth,
            usize::from(entity.m_density),
            usize::from(entity.n_density),
        )
    } else {
        (
            regular,
            usize::from(entity.num_m),
            usize::from(entity.num_n),
        )
    };
    let Some(grid_len) = rows.checked_mul(cols) else {
        return false;
    };
    if rows < 2 || cols < 2 || verts.len() < grid_len {
        return false;
    }
    let closed_m = (entity.flags & 0x01) != 0;
    let closed_n = (entity.flags & 0x20) != 0;
    let Some(open_m) = rows.checked_sub(1) else {
        return false;
    };
    let Some(open_n) = cols.checked_sub(1) else {
        return false;
    };
    let m_segs = if closed_m { rows } else { open_m };
    let n_segs = if closed_n { cols } else { open_n };
    let Some(tri_cap) = m_segs.checked_mul(n_segs).and_then(|v| v.checked_mul(2)) else {
        return false;
    };
    let mut tris = Vec::with_capacity(tri_cap);
    for i in 0..m_segs {
        let Some(i_next) = wrap_next_index(i, rows) else {
            return false;
        };
        for j in 0..n_segs {
            let Some(j_next) = wrap_next_index(j, cols) else {
                return false;
            };
            let Some(i00_idx) = i.checked_mul(cols).and_then(|v| v.checked_add(j)) else {
                return false;
            };
            let Some(i10_idx) = i_next.checked_mul(cols).and_then(|v| v.checked_add(j)) else {
                return false;
            };
            let Some(i11_idx) = i_next.checked_mul(cols).and_then(|v| v.checked_add(j_next)) else {
                return false;
            };
            let Some(i01_idx) = i.checked_mul(cols).and_then(|v| v.checked_add(j_next)) else {
                return false;
            };
            let Ok(i00) = u32::try_from(i00_idx) else {
                return false;
            };
            let Ok(i10) = u32::try_from(i10_idx) else {
                return false;
            };
            let Ok(i11) = u32::try_from(i11_idx) else {
                return false;
            };
            let Ok(i01) = u32::try_from(i01_idx) else {
                return false;
            };
            tris.push([i00, i10, i11]);
            tris.push([i00, i11, i01]);
        }
    }
    push_tessellation(
        ctx,
        def_idx,
        key,
        verts,
        tris,
        Vec::new(),
        Some("polygon-mesh"),
    )
}

fn polyface_face_ring(
    indices: [i16; 4],
    vert_count: usize,
    invalid_indices: &mut usize,
) -> Vec<(u32, bool)> {
    let mut ring: Vec<(u32, bool)> = Vec::with_capacity(4);
    for raw in indices {
        if raw == 0 {
            continue;
        }
        let invisible = raw < 0;
        let one_based = usize::from(raw.unsigned_abs());
        if one_based == 0 || one_based > vert_count {
            bump_count(invalid_indices);
            continue;
        }
        let Some(zero_based) = one_based.checked_sub(1) else {
            bump_count(invalid_indices);
            continue;
        };
        let Ok(idx0) = u32::try_from(zero_based) else {
            bump_count(invalid_indices);
            continue;
        };
        ring.push((idx0, invisible));
    }
    ring
}

fn map_polyline_pface(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &PolylinePfaceEntity,
) -> bool {
    let indices = collect_owned_vertex_indices(ctx.db, &e.vertices);
    let mut verts = Vec::new();
    let mut face_recs = Vec::new();
    for idx in indices {
        let ObjectPayload::Slice(ref payload) = ctx.db.objects[idx.index()].payload else {
            continue;
        };
        if let Some(v) = payload.downcast_ref::<VertexPfaceEntity>() {
            verts.push(space::wcs_to_mm(v.point, ctx.mm_per_unit));
        } else if let Some(f) = payload.downcast_ref::<VertexPfaceFaceEntity>() {
            face_recs.push(*f);
        }
    }
    if verts.len() < 3 || face_recs.is_empty() {
        return false;
    }
    let mut tris = Vec::new();
    let mut visible_edges = Vec::new();
    let mut pts: Vec<cadmpeg_ir::math::Point3> = Vec::new();
    let mut local: Vec<[usize; 3]> = Vec::new();
    for f in face_recs {
        let ring = polyface_face_ring(f.indices, verts.len(), &mut ctx.counts.mesh_invalid_indices);
        if ring.len() < 3 {
            continue;
        }
        for (i, &(a, invis)) in ring.iter().enumerate() {
            let Some(next) = wrap_next_index(i, ring.len()) else {
                continue;
            };
            let (b, _) = ring[next];
            if !invis && a != b {
                visible_edges.push([a, b]);
            }
        }
        pts.clear();
        pts.extend(ring.iter().filter_map(|&(idx, _)| {
            let p = verts.get(usize::try_from(idx).ok()?)?;
            Some(cadmpeg_ir::math::Point3::new(p[0], p[1], p[2]))
        }));
        local.clear();
        if !cadmpeg_tessellate::polygon(&pts, cadmpeg_tessellate::POLYGON_EAR_LIMIT, &mut local) {
            bump_count(&mut ctx.counts.mesh_invalid_indices);
        }
        for [a, b, c] in local.iter().copied() {
            let (t0, t1, t2) = (ring[a].0, ring[b].0, ring[c].0);
            if t0 != t1 && t1 != t2 && t2 != t0 {
                tris.push([t0, t1, t2]);
            }
        }
    }
    push_tessellation(
        ctx,
        def_idx,
        key,
        verts,
        tris,
        visible_edges,
        Some("polyface-mesh"),
    )
}

fn map_subd_mesh(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &SubdMeshEntity,
) -> bool {
    if e.num_subent_overrides > 0 {
        bump_count(&mut ctx.counts.mesh_subent_overrides);
    }
    let verts_mm: Vec<[f64; 3]> = e
        .vertices
        .iter()
        .map(|&p| space::wcs_to_mm(p, ctx.mm_per_unit))
        .collect();
    if verts_mm.len() < 3 {
        return false;
    }

    // Unpack face stream: [arity, v0, v1, ..., v_{arity-1}, ...].
    let mut face_rings: Vec<Vec<u32>> = Vec::new();
    let mut cursor = 0_usize;
    while cursor < e.faces.len() {
        let arity = cadmpeg_core::decode::index_from_u32(e.faces[cursor]);
        let Some(ring_start) = cursor.checked_add(1) else {
            break;
        };
        let Some(ring_end) = ring_start.checked_add(arity) else {
            break;
        };
        if arity < 3 || ring_end > e.faces.len() {
            break;
        }
        let ring = &e.faces[ring_start..ring_end];
        cursor = ring_end;
        if ring
            .iter()
            .any(|&v| cadmpeg_core::decode::index_from_u32(v) >= verts_mm.len())
        {
            continue;
        }
        face_rings.push(ring.to_vec());
    }
    if face_rings.is_empty() {
        return false;
    }

    // Try exact CADIR SubdSurface (Catmull-Clark) first.
    if let Some(surface) = build_subd_surface(key, &verts_mm, &face_rings, e) {
        let bid = ids::body_id(key);
        let rid = ids::region_id(key, 0);
        let shid = ids::shell_id(key, 0);
        ctx.ir
            .geometry
            .push_cage_object(surface, bid.clone(), rid, shid);
        ctx.register_body(def_idx, bid);
        return true;
    }

    // Fall back to triangulated Tessellation with explicit loss.
    bump_count(&mut ctx.counts.mesh_subd_fallback);
    let mut tris = Vec::new();
    let mut pts: Vec<cadmpeg_ir::math::Point3> = Vec::new();
    let mut local: Vec<[usize; 3]> = Vec::new();
    for ring in &face_rings {
        pts.clear();
        pts.extend(ring.iter().filter_map(|&idx| {
            let p = verts_mm.get(cadmpeg_core::decode::index_from_u32(idx))?;
            Some(cadmpeg_ir::math::Point3::new(p[0], p[1], p[2]))
        }));
        local.clear();
        if !cadmpeg_tessellate::polygon(&pts, cadmpeg_tessellate::POLYGON_EAR_LIMIT, &mut local) {
            bump_count(&mut ctx.counts.mesh_invalid_indices);
        }
        for [a, b, c] in local.iter().copied() {
            tris.push([ring[a], ring[b], ring[c]]);
        }
    }
    push_tessellation(ctx, def_idx, key, verts_mm, tris, Vec::new(), Some("mesh"))
}

fn build_subd_surface(
    key: ObjectKey,
    verts_mm: &[[f64; 3]],
    face_rings: &[Vec<u32>],
    e: &SubdMeshEntity,
) -> Option<SubdSurface> {
    let mut edge_index: HashMap<(u32, u32), u32> = HashMap::new();
    let mut subd_edges: Vec<SubdEdge> = Vec::new();
    let mut edge_uses: Vec<(u8, u8)> = Vec::new();
    let mut crease_by_pair: HashMap<(u32, u32), f64> = HashMap::new();
    for (idx, &[a, b]) in e.edges.iter().enumerate() {
        let c = e.creases.get(idx).copied().unwrap_or(0.0);
        if c.is_finite() && c > 0.0 {
            let pair = if a < b { (a, b) } else { (b, a) };
            crease_by_pair.insert(pair, c);
        }
    }

    let mut subd_faces = Vec::with_capacity(face_rings.len());
    let mut ring_seen: std::collections::HashSet<u32> = std::collections::HashSet::new();
    for ring in face_rings {
        ring_seen.clear();
        if !ring.iter().all(|&v| ring_seen.insert(v)) {
            return None;
        }
        let mut uses = Vec::with_capacity(ring.len());
        for (i, &a) in ring.iter().enumerate() {
            let next = wrap_next_index(i, ring.len())?;
            let b = ring[next];
            if a == b {
                return None;
            }
            let (lo, hi, reversed) = if a < b { (a, b, false) } else { (b, a, true) };
            let edge_id = if let Some(&existing) = edge_index.get(&(lo, hi)) {
                existing
            } else {
                let next_id = u32::try_from(subd_edges.len()).ok()?;
                let sharp = crease_by_pair.get(&(lo, hi)).copied().unwrap_or(0.0);
                let tag = if sharp > 0.0 {
                    SubdEdgeTag::Crease
                } else {
                    SubdEdgeTag::Smooth
                };
                let edge =
                    SubdEdge::new([lo, hi], [sharp, sharp], tag, None, None::<[f64; 2]>).ok()?;
                subd_edges.push(edge);
                edge_uses.push((0, 0));
                edge_index.insert((lo, hi), next_id);
                next_id
            };
            // Reject non-manifold edges (>2 incident faces) or inconsistent winding.
            let counts = edge_uses.get_mut(cadmpeg_core::decode::index_from_u32(edge_id))?;
            if reversed {
                if counts.1 >= 1 {
                    return None;
                }
                counts.1 = counts.1.checked_add(1)?;
            } else {
                if counts.0 >= 1 {
                    return None;
                }
                counts.0 = counts.0.checked_add(1)?;
            }
            uses.push(SubdEdgeUse {
                edge: edge_id,
                reversed,
            });
        }
        subd_faces.push(SubdFace::from_edge_uses(uses).ok()?);
    }

    let subd_verts: Vec<SubdVertex> = verts_mm
        .iter()
        .map(|p| SubdVertex::new(Point3::new(p[0], p[1], p[2]), SubdVertexTag::Smooth, None))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;

    let cage = SubdCage::new(subd_verts, subd_edges, subd_faces, Vec::new()).ok()?;
    let sid = SubdId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "mesh", "subd"),
        IdentityKey::encode_key_text(&key.token()),
    );
    Some(SubdSurface {
        source_object: source_assoc(key),
        ..SubdSurface::new(sid, SubdScheme::CatmullClark, cage)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subd_rejects_duplicate_vertices_in_face_ring() {
        let verts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let entity = SubdMeshEntity {
            subdiv_level: 0,
            is_watertight: false,
            num_subdiv_vertex: 0,
            vertices: verts.to_vec(),
            faces: vec![4, 0, 1, 2, 1],
            edges: Vec::new(),
            creases: Vec::new(),
            num_subent_overrides: 0,
        };
        assert!(
            build_subd_surface(ObjectKey::Handle(1), &verts, &[vec![0, 1, 2, 1]], &entity)
                .is_none()
        );
    }

    #[test]
    fn polyface_face_record_with_out_of_range_index_counts_loss() {
        let mut invalid = 0_usize;
        let ring = polyface_face_ring([1, 2, 9, 3], 4, &mut invalid);
        assert_eq!(invalid, 1);
        assert_eq!(ring, vec![(0, false), (1, false), (2, false)]);
    }
}
