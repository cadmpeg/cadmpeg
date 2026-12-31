// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX `SubDiv` mesh parsing and bounded Catmull-Clark subdivision
//! into smooth CADIR `Tessellation` meshes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{ShadedVertex, TessellationMesh};

use crate::ast::{FbxNode, FbxProperty};
use crate::layers::{
    self, FbxLayerMaterial, FbxLayerUv, FbxMeshLayers, MappingType, ReferenceType, TriangulatedFace,
};
use crate::loss::FbxLossCode;

/// Tolerance below which a `SubDiv` crease or corner sharpness value is treated as zero.
const CREASE_ZERO_EPS: f64 = 1e-12;

/// Maximum Catmull-Clark subdivision level evaluated during decode.
// resource-cap: MAX_SUBDIV_LEVEL = 2
pub(crate) const MAX_SUBDIV_LEVEL: usize = 3;

/// Maximum vertices allowed after subdividing a `SubDiv` cage.
// resource-cap: MAX_SUBDIV_VERTICES = 2
const MAX_SUBDIV_VERTICES: usize = 200_000;

/// Maximum polygon faces allowed after subdividing a `SubDiv` cage.
// resource-cap: MAX_SUBDIV_FACES = 2
const MAX_SUBDIV_FACES: usize = 200_000;

/// Parsed FBX `SubDiv` metadata node.
#[derive(Debug, Clone)]
pub(crate) struct FbxSubDiv {
    pub(crate) fbx_id: i64,
    pub(crate) name: String,
    pub(crate) display_levels: usize,
    pub(crate) has_sharp_creases: bool,
    pub(crate) inline_vertices: Option<Vec<[f64; 3]>>,
    pub(crate) inline_polygon_vertex_indices: Option<Vec<i32>>,
    pub(crate) inline_layers: FbxMeshLayers,
}

/// Parses a `Geometry` node of subtype `SubDiv`.
pub(crate) fn parse_subdiv(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
    find_prop: impl for<'a> Fn(&'a FbxNode, &str) -> Option<&'a [FbxProperty]>,
) -> FbxSubDiv {
    let display_levels_raw = node
        .child("DisplayLevels")
        .and_then(|n| n.properties.first())
        .and_then(FbxProperty::as_i64)
        .or_else(|| {
            find_prop(node, "DisplayLevels")
                .and_then(|vals| vals.first())
                .and_then(FbxProperty::as_i64)
        })
        .unwrap_or(0);
    let display_levels = usize::try_from(display_levels_raw.max(0)).unwrap_or(MAX_SUBDIV_LEVEL);

    let has_nonzero_array = |child_name: &str| {
        node.child(child_name)
            .and_then(FbxNode::extract_f64_values)
            .is_some_and(|vals| {
                vals.iter()
                    .any(|&v| v.is_finite() && v.abs() > CREASE_ZERO_EPS)
            })
    };
    let has_sharp_creases = has_nonzero_array("Crease")
        || has_nonzero_array("EdgeCrease")
        || has_nonzero_array("Corner")
        || has_nonzero_array("VertexSharpness");

    let (inline_vertices, inline_polygon_vertex_indices) =
        match (node.child("Vertices"), node.child("PolygonVertexIndex")) {
            (Some(vn), Some(in_)) => {
                let raw_v = vn.extract_f64_values();
                let raw_i = in_.extract_i32_values();
                let verts = raw_v.and_then(|coords| {
                    if coords.len() < 9 || !coords.len().is_multiple_of(3) {
                        return None;
                    }
                    Some(
                        coords
                            .chunks_exact(3)
                            .map(|c| [c[0], c[1], c[2]])
                            .collect::<Vec<_>>(),
                    )
                });
                (verts, raw_i)
            }
            _ => (None, None),
        };

    let inline_layers = layers::extract_mesh_layers(node);

    FbxSubDiv {
        fbx_id,
        name,
        display_levels,
        has_sharp_creases,
        inline_vertices,
        inline_polygon_vertex_indices,
        inline_layers,
    }
}

/// Result of evaluating a `SubDiv` control cage (either at level 0 or via
/// bounded Catmull-Clark subdivision).
pub(crate) struct SubDivResult {
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) polygon_vertex_indices: Vec<i32>,
    pub(crate) layers: FbxMeshLayers,
}

/// Decodes FBX `PolygonVertexIndex` into explicit polygon vertex lists.
fn decode_polygons(raw_indices: &[i32], vertex_count: usize) -> Option<Vec<Vec<usize>>> {
    let mut polys = Vec::new();
    let mut ring = Vec::new();
    for &raw in raw_indices {
        let is_end = raw < 0;
        let decoded = if is_end { !raw } else { raw };
        let idx = usize::try_from(decoded).ok()?;
        if idx >= vertex_count {
            return None;
        }
        ring.push(idx);
        if is_end {
            if ring.len() < 3 {
                return None;
            }
            polys.push(std::mem::take(&mut ring));
        }
    }
    if !ring.is_empty() || polys.is_empty() {
        return None;
    }
    Some(polys)
}

fn encode_polygons(polys: &[Vec<usize>]) -> Option<Vec<i32>> {
    let mut out = Vec::new();
    for poly in polys {
        let last = poly.len().checked_sub(1)?;
        for (i, &v) in poly.iter().enumerate() {
            let vi = i32::try_from(v).ok()?;
            if i == last {
                out.push(!vi);
            } else {
                out.push(vi);
            }
        }
    }
    Some(out)
}

/// Subdivides a `SubDiv` polygon cage using bounded Catmull-Clark subdivision,
/// propagating `AllSame`/`ByPolygon` material slots and interpolating UV layers.
pub(crate) fn evaluate_subdiv(
    subdiv: &FbxSubDiv,
    base_vertices: &[[f64; 3]],
    base_indices: &[i32],
    base_layers: &FbxMeshLayers,
    losses: &mut Vec<LossNote>,
) -> Option<SubDivResult> {
    if subdiv.has_sharp_creases {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX SubDiv `{}` (id {}) sharp crease/corner weights were not preserved; evaluated smooth limit surface",
            subdiv.name, subdiv.fbx_id
        )));
    }

    let mut level = subdiv.display_levels;
    if level > MAX_SUBDIV_LEVEL {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX SubDiv `{}` (id {}) DisplayLevels {} capped at {MAX_SUBDIV_LEVEL}",
            subdiv.name, subdiv.fbx_id, subdiv.display_levels
        )));
        level = MAX_SUBDIV_LEVEL;
    }

    if level == 0 {
        return Some(SubDivResult {
            vertices: base_vertices.to_vec(),
            polygon_vertex_indices: base_indices.to_vec(),
            layers: base_layers.clone(),
        });
    }

    let mut verts = base_vertices.to_vec();
    let mut polys = decode_polygons(base_indices, verts.len())?;

    // Track per-polygon material slot if available.
    let mut poly_mats: Option<Vec<i32>> = base_layers.material.as_ref().and_then(|lm| {
        let mut out = Vec::with_capacity(polys.len());
        for p_idx in 0..polys.len() {
            let slot = match lm.mapping {
                MappingType::AllSame => *lm.materials.first()?,
                MappingType::ByPolygon => *lm.materials.get(p_idx)?,
                _ => return None,
            };
            out.push(slot);
        }
        Some(out)
    });

    // Track per-channel UV coordinates expanded per polygon corner for exact seam handling.
    let mut uv_channels: Vec<(i64, Vec<Vec<[f64; 2]>>)> = base_layers
        .uvs
        .iter()
        .filter_map(|uv| expand_uv_per_corner(uv, &polys).map(|c| (uv.element_index, c)))
        .collect();

    for step in 0..level {
        let total_corners: usize = polys.iter().map(Vec::len).sum();
        let next_faces_est = total_corners;
        if next_faces_est > MAX_SUBDIV_FACES
            || verts
                .len()
                .checked_add(polys.len())
                .is_none_or(|v| v > MAX_SUBDIV_VERTICES)
        {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX SubDiv `{}` (id {}) stopped at level {step} due to subdivision resource cap",
                subdiv.name, subdiv.fbx_id
            )));
            break;
        }

        let (next_verts, next_polys, next_mats, next_uvs) =
            catmull_clark_step(&verts, &polys, poly_mats.as_deref(), &uv_channels)?;
        if next_verts.len() > MAX_SUBDIV_VERTICES || next_polys.len() > MAX_SUBDIV_FACES {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX SubDiv `{}` (id {}) stopped at level {step} due to subdivision resource cap",
                subdiv.name, subdiv.fbx_id
            )));
            break;
        }
        verts = next_verts;
        polys = next_polys;
        poly_mats = next_mats;
        uv_channels = next_uvs;
    }

    let polygon_vertex_indices = encode_polygons(&polys)?;
    let mut out_layers = FbxMeshLayers::default();
    if let Some(mats) = poly_mats {
        out_layers.material = Some(FbxLayerMaterial {
            mapping: MappingType::ByPolygon,
            materials: mats,
        });
    }
    for (element_index, corner_uvs) in uv_channels {
        let flat: Vec<[f64; 2]> = corner_uvs.into_iter().flatten().collect();
        if !flat.is_empty() {
            out_layers.uvs.push(FbxLayerUv {
                element_index,
                mapping: MappingType::ByPolygonVertex,
                reference: ReferenceType::Direct,
                uvs: flat,
                indices: Vec::new(),
            });
        }
    }

    Some(SubDivResult {
        vertices: verts,
        polygon_vertex_indices,
        layers: out_layers,
    })
}

fn expand_uv_per_corner(uv: &FbxLayerUv, polys: &[Vec<usize>]) -> Option<Vec<Vec<[f64; 2]>>> {
    let mut corner_idx = 0_usize;
    let mut out = Vec::with_capacity(polys.len());
    for (p_idx, poly) in polys.iter().enumerate() {
        let mut row = Vec::with_capacity(poly.len());
        for &v_idx in poly {
            let slot = match uv.mapping {
                MappingType::AllSame => 0,
                MappingType::ByPolygon => p_idx,
                MappingType::ByPolygonVertex => corner_idx,
                MappingType::ByVertice => v_idx,
                MappingType::Other => return None,
            };
            let uv_idx = match uv.reference {
                ReferenceType::Direct => slot,
                ReferenceType::IndexToDirect => usize::try_from(*uv.indices.get(slot)?).ok()?,
                ReferenceType::Other => return None,
            };
            let val = *uv.uvs.get(uv_idx)?;
            if !val[0].is_finite() || !val[1].is_finite() {
                return None;
            }
            row.push(val);
            corner_idx = corner_idx.checked_add(1)?;
        }
        out.push(row);
    }
    Some(out)
}

type CatmullClarkOutput = (
    Vec<[f64; 3]>,
    Vec<Vec<usize>>,
    Option<Vec<i32>>,
    Vec<(i64, Vec<Vec<[f64; 2]>>)>,
);

fn catmull_clark_step(
    verts: &[[f64; 3]],
    polys: &[Vec<usize>],
    poly_mats: Option<&[i32]>,
    uv_channels: &[(i64, Vec<Vec<[f64; 2]>>)],
) -> Option<CatmullClarkOutput> {
    let n_verts = verts.len();
    let n_faces = polys.len();

    // 1. Face points.
    let mut face_pts = Vec::with_capacity(n_faces);
    for poly in polys {
        let mut sum = [0.0_f64; 3];
        for &v in poly {
            sum[0] += verts[v][0];
            sum[1] += verts[v][1];
            sum[2] += verts[v][2];
        }
        let inv = 1.0 / f64::from(u32::try_from(poly.len()).ok()?);
        face_pts.push([sum[0] * inv, sum[1] * inv, sum[2] * inv]);
    }

    // 2. Undirected edge -> incident face list and vertex adjacency.
    let mut edge_faces: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    let mut vert_faces: Vec<Vec<usize>> = (0..n_verts).map(|_| Vec::new()).collect();
    let mut vert_edges: Vec<Vec<(usize, usize)>> = (0..n_verts).map(|_| Vec::new()).collect();

    for (f_idx, poly) in polys.iter().enumerate() {
        let k = poly.len();
        for i in 0..k {
            let a = poly[i];
            let next_i = i.checked_add(1).filter(|&n| n < k).unwrap_or(0);
            let b = poly[next_i];
            let key = if a < b { (a, b) } else { (b, a) };
            let list = edge_faces.entry(key).or_default();
            list.push(f_idx);
            vert_faces[a].push(f_idx);
        }
    }

    // Assign edge point indices and compute edge points.
    let mut edge_point_idx: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut edge_pts: Vec<[f64; 3]> = Vec::with_capacity(edge_faces.len());
    let edge_base = n_verts.checked_add(n_faces)?;

    for (&(a, b), inc_faces) in &edge_faces {
        vert_edges[a].push((a, b));
        vert_edges[b].push((a, b));
        let idx = edge_base.checked_add(edge_pts.len())?;
        let ep = if inc_faces.len() == 2 {
            let f0 = face_pts[inc_faces[0]];
            let f1 = face_pts[inc_faces[1]];
            [
                0.25 * (verts[a][0] + verts[b][0] + f0[0] + f1[0]),
                0.25 * (verts[a][1] + verts[b][1] + f0[1] + f1[1]),
                0.25 * (verts[a][2] + verts[b][2] + f0[2] + f1[2]),
            ]
        } else {
            [
                0.5 * (verts[a][0] + verts[b][0]),
                0.5 * (verts[a][1] + verts[b][1]),
                0.5 * (verts[a][2] + verts[b][2]),
            ]
        };
        edge_point_idx.insert((a, b), idx);
        edge_pts.push(ep);
    }

    // 3. Updated original vertex points.
    let mut new_verts = Vec::with_capacity(edge_base.checked_add(edge_pts.len())?);
    for v in 0..n_verts {
        let inc_f = &vert_faces[v];
        let inc_e = &vert_edges[v];
        let boundary_neighbors: Vec<usize> = inc_e
            .iter()
            .filter_map(|&(a, b)| {
                let faces = edge_faces.get(&(a, b))?;
                if faces.len() == 1 {
                    Some(if a == v { b } else { a })
                } else {
                    None
                }
            })
            .collect();

        let pv = verts[v];
        let updated = if boundary_neighbors.len() == 2 {
            let b0 = verts[boundary_neighbors[0]];
            let b1 = verts[boundary_neighbors[1]];
            [
                0.75 * pv[0] + 0.125 * (b0[0] + b1[0]),
                0.75 * pv[1] + 0.125 * (b0[1] + b1[1]),
                0.75 * pv[2] + 0.125 * (b0[2] + b1[2]),
            ]
        } else if !boundary_neighbors.is_empty() || inc_f.is_empty() || inc_e.len() < 3 {
            pv
        } else {
            let nf = f64::from(u32::try_from(inc_f.len()).ok()?);
            let ne = f64::from(u32::try_from(inc_e.len()).ok()?);
            let mut f_sum = [0.0_f64; 3];
            for &fi in inc_f {
                f_sum[0] += face_pts[fi][0];
                f_sum[1] += face_pts[fi][1];
                f_sum[2] += face_pts[fi][2];
            }
            let mut r_sum = [0.0_f64; 3];
            for &(a, b) in inc_e {
                r_sum[0] += 0.5 * (verts[a][0] + verts[b][0]);
                r_sum[1] += 0.5 * (verts[a][1] + verts[b][1]);
                r_sum[2] += 0.5 * (verts[a][2] + verts[b][2]);
            }
            let inv_nf = 1.0 / nf;
            let inv_ne = 1.0 / ne;
            let f_avg = [f_sum[0] * inv_nf, f_sum[1] * inv_nf, f_sum[2] * inv_nf];
            let r_avg = [r_sum[0] * inv_ne, r_sum[1] * inv_ne, r_sum[2] * inv_ne];
            let n = ne;
            let inv_n = 1.0 / n;
            [
                (f_avg[0] + 2.0 * r_avg[0] + (n - 3.0) * pv[0]) * inv_n,
                (f_avg[1] + 2.0 * r_avg[1] + (n - 3.0) * pv[1]) * inv_n,
                (f_avg[2] + 2.0 * r_avg[2] + (n - 3.0) * pv[2]) * inv_n,
            ]
        };
        new_verts.push(updated);
    }
    new_verts.extend(face_pts);
    new_verts.extend(edge_pts);

    // 4. Emit refined quads and matching materials & bilinearly subdivided UVs.
    let mut new_polys = Vec::new();
    let mut new_mats = poly_mats.map(|_| Vec::new());
    let mut new_uvs: Vec<(i64, Vec<Vec<[f64; 2]>>)> = uv_channels
        .iter()
        .map(|&(idx, _)| (idx, Vec::new()))
        .collect();

    for (f_idx, poly) in polys.iter().enumerate() {
        let k = poly.len();
        let fp_idx = n_verts.checked_add(f_idx)?;
        let mat_val = poly_mats.and_then(|ms| ms.get(f_idx).copied());

        for i in 0..k {
            let next_i = i.checked_add(1).filter(|&n| n < k).unwrap_or(0);
            let prev_i = if i == 0 {
                k.checked_sub(1)?
            } else {
                i.checked_sub(1)?
            };
            let v_curr = poly[i];
            let v_next = poly[next_i];
            let v_prev = poly[prev_i];
            let e_next_key = if v_curr < v_next {
                (v_curr, v_next)
            } else {
                (v_next, v_curr)
            };
            let e_prev_key = if v_prev < v_curr {
                (v_prev, v_curr)
            } else {
                (v_curr, v_prev)
            };
            let ep_next = *edge_point_idx.get(&e_next_key)?;
            let ep_prev = *edge_point_idx.get(&e_prev_key)?;
            new_polys.push(vec![v_curr, ep_next, fp_idx, ep_prev]);
            if let (Some(out_m), Some(m)) = (new_mats.as_mut(), mat_val) {
                out_m.push(m);
            }
            for (ch_idx, (_, src_uvs)) in uv_channels.iter().enumerate() {
                let row = &src_uvs[f_idx];
                let mut u_sum = 0.0_f64;
                let mut v_sum = 0.0_f64;
                for uv in row {
                    u_sum += uv[0];
                    v_sum += uv[1];
                }
                let inv = 1.0 / f64::from(u32::try_from(k).ok()?);
                let uv_f = [u_sum * inv, v_sum * inv];
                let uv_curr = row[i];
                let uv_next = [
                    0.5 * (uv_curr[0] + row[next_i][0]),
                    0.5 * (uv_curr[1] + row[next_i][1]),
                ];
                let uv_prev = [
                    0.5 * (uv_curr[0] + row[prev_i][0]),
                    0.5 * (uv_curr[1] + row[prev_i][1]),
                ];
                new_uvs[ch_idx]
                    .1
                    .push(vec![uv_curr, uv_next, uv_f, uv_prev]);
            }
        }
    }

    Some((new_verts, new_polys, new_mats, new_uvs))
}

/// Computes smooth area-weighted outward unit vertex normals for a subdivided mesh,
/// falling back to `TessellationMesh::List` if any vertex has degenerate normal.
pub(crate) fn build_smooth_tessellation_mesh(
    vertices: Vec<FinitePoint3>,
    faces: &[TriangulatedFace],
) -> TessellationMesh<FinitePoint3, FiniteVector3> {
    let raw_tris: Vec<[u32; 3]> = faces.iter().map(|f| f.vertices).collect();
    let mut accum = vec![[0.0_f64; 3]; vertices.len()];
    for face in faces {
        let i0 = cadmpeg_core::decode::index_from_u32(face.vertices[0]);
        let i1 = cadmpeg_core::decode::index_from_u32(face.vertices[1]);
        let i2 = cadmpeg_core::decode::index_from_u32(face.vertices[2]);
        let (Some(p0), Some(p1), Some(p2)) = (vertices.get(i0), vertices.get(i1), vertices.get(i2))
        else {
            return TessellationMesh::List {
                vertices,
                triangles: raw_tris,
            };
        };
        let (a, b, c) = (p0.get(), p1.get(), p2.get());
        let e1 = [b.x - a.x, b.y - a.y, b.z - a.z];
        let e2 = [c.x - a.x, c.y - a.y, c.z - a.z];
        let cross = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        for idx in [i0, i1, i2] {
            accum[idx][0] += cross[0];
            accum[idx][1] += cross[1];
            accum[idx][2] += cross[2];
        }
    }

    let mut shaded = Vec::with_capacity(vertices.len());
    for (pos, n) in vertices.iter().copied().zip(accum) {
        let len_sq = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
        if !len_sq.is_finite() || len_sq <= 1e-24 {
            return TessellationMesh::List {
                vertices,
                triangles: raw_tris,
            };
        }
        let inv = 1.0 / len_sq.sqrt();
        let Some(unit) = FiniteVector3::new(Vector3::new(n[0] * inv, n[1] * inv, n[2] * inv))
        else {
            return TessellationMesh::List {
                vertices,
                triangles: raw_tris,
            };
        };
        shaded.push(ShadedVertex {
            position: pos,
            normal: unit,
        });
    }
    TessellationMesh::ShadedList {
        vertices: shaded,
        triangles: raw_tris,
    }
}
