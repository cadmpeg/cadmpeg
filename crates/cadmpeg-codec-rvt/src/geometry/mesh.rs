// SPDX-License-Identifier: Apache-2.0
//! Conversion of Revit `GPolyMesh` / `FacetedTopology*` meshes into CADIR
//! `Tessellation` records.

use cadmpeg_ir::ids::{ProductDefinitionId, TessellationId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{
    Meshed, ShadedTriangle, ShadedVertex, Tessellation, TessellationMesh,
};
use cadmpeg_ir::CadIr;

use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::reader::{GraphObject, ObjectGraph};
use crate::space;
use crate::value::FieldValue;

// resource-cap: MAX_MESH_TRIANGLES = 2
const MAX_MESH_TRIANGLES: usize = 2_000_000;

/// Material/style reference carried by one emitted `GPolyMesh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MeshMaterialRef {
    pub(crate) material: Option<i64>,
    pub(crate) interior_gstyle: Option<i64>,
    pub(crate) category: Option<i64>,
}

/// Ownership parameters for emitting one `GPolyMesh`.
pub(crate) struct MeshEmitCtx {
    pub(crate) doc: DocKey,
    pub(crate) elem_id: u64,
    pub(crate) part_idx: u32,
    pub(crate) owner_def: ProductDefinitionId,
}

/// Result of converting one `GPolyMesh` node.
pub(crate) struct MeshEmitOutcome {
    pub(crate) tessellation_id: TessellationId,
    pub(crate) material: MeshMaterialRef,
}

/// Converts one `GPolyMesh` object into a CADIR [`Tessellation`] owned by
/// `ctx.owner_def`.
pub(crate) fn emit_polymesh(
    ctx: &MeshEmitCtx,
    graph: &ObjectGraph,
    mesh_idx: usize,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Option<MeshEmitOutcome> {
    let elem_id = ctx.elem_id;
    let Some(mesh_obj) = graph.objects.get(mesh_idx) else {
        losses.push(RvtLossCode::MeshUnsupported.note(format!(
            "element {elem_id}: GPolyMesh object {mesh_idx} is missing"
        )));
        return None;
    };
    let Some(topo_ptr) = mesh_obj
        .field("m_pFacetedTopology")
        .and_then(FieldValue::as_ptr)
    else {
        losses.push(RvtLossCode::MeshUnsupported.note(format!(
            "element {elem_id}: GPolyMesh lacks m_pFacetedTopology pointer"
        )));
        return None;
    };
    let Some(topo_idx) = graph.follow(mesh_idx, topo_ptr) else {
        losses.push(RvtLossCode::MeshUnsupported.note(format!(
            "element {elem_id}: GPolyMesh has dangling m_pFacetedTopology pointer"
        )));
        return None;
    };
    let Some(topo_obj) = graph.objects.get(topo_idx) else {
        losses.push(RvtLossCode::MeshUnsupported.note(format!(
            "element {elem_id}: GPolyMesh topology object {topo_idx} is missing"
        )));
        return None;
    };
    let Some((points, triangles, tri_facet_idx)) = read_points_and_facets(topo_obj) else {
        losses.push(RvtLossCode::MeshUnsupported.note(format!(
            "element {elem_id}: {} lacks valid point or facet arrays",
            topo_obj.class_name
        )));
        return None;
    };
    if triangles.is_empty() {
        return None;
    }

    let mesh = build_tessellation_mesh(topo_obj, points, triangles, &tri_facet_idx);
    let tess_id = ids::tessellation_id(ctx.doc, elem_id, ctx.part_idx);
    let mut tess = match Tessellation::new(tess_id.clone(), mesh, Vec::new()) {
        Ok(t) => t,
        Err(err) => {
            losses.push(RvtLossCode::MeshUnsupported.note(format!(
                "element {elem_id}: {} rejected by CADIR tessellation: {err}",
                topo_obj.class_name
            )));
            return None;
        }
    };
    tess.of = Meshed::Definition {
        definition: ctx.owner_def.clone(),
        name: None,
        color: None,
        visible: None,
    };
    ir.model.tessellations.push(tess);

    let material = mesh_obj
        .field("m_materialID")
        .and_then(FieldValue::as_elem_id)
        .filter(|&id| id != -1);
    let interior_gstyle = mesh_obj
        .field("m_interiorGStyleID")
        .and_then(FieldValue::as_elem_id)
        .filter(|&id| id != -1);
    let category = mesh_obj
        .field("m_GInfo")
        .and_then(|gi| gi.get("m_categoryId"))
        .and_then(FieldValue::as_elem_id)
        .filter(|&id| id != -1);

    Some(MeshEmitOutcome {
        tessellation_id: tess_id,
        material: MeshMaterialRef {
            material,
            interior_gstyle,
            category,
        },
    })
}

type FacetData = (Vec<Point3>, Vec<[u32; 3]>, Vec<usize>);

fn read_points_and_facets(obj: &GraphObject) -> Option<FacetData> {
    let pts_arr = obj.field("m_pointsArr")?.as_array()?;
    let facets_arr = obj.field("m_facetsArr")?.as_array()?;
    let mut points = Vec::with_capacity(pts_arr.len());
    for pt_val in pts_arr {
        let pt_ft = pt_val.as_point3_ft()?;
        if !pt_ft.iter().all(|c| c.is_finite()) {
            return None;
        }
        points.push(space::point_ft_to_mm(pt_ft));
    }
    let pt_limit = u32::try_from(points.len()).ok()?;
    let mut triangles = Vec::with_capacity(facets_arr.len().min(MAX_MESH_TRIANGLES));
    let mut tri_facet_idx = Vec::with_capacity(facets_arr.len().min(MAX_MESH_TRIANGLES));
    for (facet_idx, f_val) in facets_arr.iter().enumerate() {
        let arr = f_val.as_array()?;
        if arr.len() < 3 {
            return None;
        }
        let add_tris = arr.len() - 2;
        let next_tris = triangles.len().checked_add(add_tris)?;
        if next_tris > MAX_MESH_TRIANGLES {
            return None;
        }
        let a = u32::try_from(arr[0].as_i64()?).ok()?;
        let b = u32::try_from(arr[1].as_i64()?).ok()?;
        let c = u32::try_from(arr[2].as_i64()?).ok()?;
        if a >= pt_limit || b >= pt_limit || c >= pt_limit {
            return None;
        }
        triangles.push([a, b, c]);
        tri_facet_idx.push(facet_idx);
        // Fan any quad/n-gon facets cleanly into triangles.
        for k in 3..arr.len() {
            let prev = u32::try_from(arr[k - 1].as_i64()?).ok()?;
            let cur = u32::try_from(arr[k].as_i64()?).ok()?;
            if prev >= pt_limit || cur >= pt_limit {
                return None;
            }
            triangles.push([a, prev, cur]);
            tri_facet_idx.push(facet_idx);
        }
    }
    Some((points, triangles, tri_facet_idx))
}

fn build_tessellation_mesh(
    obj: &GraphObject,
    points: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    tri_facet_idx: &[usize],
) -> TessellationMesh {
    let normals_flag = obj
        .field("m_normalsFlag")
        .and_then(FieldValue::as_i64)
        .unwrap_or(-1);
    let normals = obj
        .field("m_normalsArr")
        .and_then(FieldValue::as_array)
        .map(parse_normals)
        .unwrap_or_default();
    let facet_count = obj
        .field("m_facetsArr")
        .and_then(FieldValue::as_array)
        .map_or(0, <[FieldValue]>::len);

    match normals_flag {
        0 if normals.len() == points.len() && normals.iter().all(Option::is_some) => {
            let shaded: Option<Vec<ShadedVertex>> = points
                .iter()
                .zip(&normals)
                .map(|(&position, n)| {
                    Some(ShadedVertex {
                        position,
                        normal: (*n)?,
                    })
                })
                .collect();
            if let Some(vertices) = shaded {
                TessellationMesh::ShadedList {
                    vertices,
                    triangles,
                }
            } else {
                TessellationMesh::List {
                    vertices: points,
                    triangles,
                }
            }
        }
        1 => {
            if let Some(common) = obj
                .field("m_commonNormal")
                .and_then(FieldValue::as_point3_ft)
                .and_then(space::unit_dir)
            {
                let shaded = points
                    .into_iter()
                    .map(|position| ShadedVertex {
                        position,
                        normal: common,
                    })
                    .collect();
                TessellationMesh::ShadedList {
                    vertices: shaded,
                    triangles,
                }
            } else {
                TessellationMesh::List {
                    vertices: points,
                    triangles,
                }
            }
        }
        2 if normals.len() == facet_count
            && normals.iter().all(Option::is_some)
            && tri_facet_idx.len() == triangles.len() =>
        {
            let shaded_tris: Option<Vec<ShadedTriangle>> = triangles
                .iter()
                .zip(tri_facet_idx)
                .map(|(&corners, &f_idx)| {
                    let n = (*normals.get(f_idx)?)?;
                    Some(ShadedTriangle {
                        corners,
                        normals: [n, n, n],
                    })
                })
                .collect();
            if let Some(shaded_tris) = shaded_tris {
                TessellationMesh::CornerShadedList {
                    vertices: points,
                    triangles: shaded_tris,
                }
            } else {
                TessellationMesh::List {
                    vertices: points,
                    triangles,
                }
            }
        }
        _ => TessellationMesh::List {
            vertices: points,
            triangles,
        },
    }
}

fn parse_normals(arr: &[FieldValue]) -> Vec<Option<Vector3>> {
    arr.iter()
        .map(|v| {
            let raw = v.as_point3_ft()?;
            if !raw.iter().all(|c| c.is_finite()) {
                return None;
            }
            space::unit_dir(raw)
        })
        .collect()
}
