// SPDX-License-Identifier: Apache-2.0
//! ISO 16739-1 placement composition, profile tessellation, and solid/mesh decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::transform::Transform;

use crate::loss::IfcLossCode;
use crate::parse::{EntityGraph, EntityRecord, IfcValue};

// resource-cap: MAX_PLACEMENT_DEPTH = 1
const MAX_PLACEMENT_DEPTH: usize = 64;

// resource-cap: MAX_MAP_DEPTH = 1
const MAX_MAP_DEPTH: usize = 16;

const CIRCLE_SEGMENTS: u32 = 32;

const MIN_AFFINE_DETERMINANT: f64 = 1e-18;
const MIN_UNIT_VECTOR_LEN: f64 = 1e-12;
const MIN_SCALE_FACTOR: f64 = 1e-15;
const MIN_NORMAL_LEN: f64 = 1e-15;
const MIN_EAR_CROSS_2D: f64 = 1e-12;
const BARYCENTRIC_EDGE_TOLERANCE: f64 = 1e-12;
const COINCIDENT_POINT_SQ_2D: f64 = 1e-18;

// resource-cap: MAX_MESH_VERTICES = 4
const MAX_MESH_VERTICES: usize = 2_000_000;

// resource-cap: MAX_MESH_TRIANGLES = 4
const MAX_MESH_TRIANGLES: usize = 4_000_000;

pub(crate) type Vec3 = [f64; 3];
pub(crate) type Vec2 = [f64; 2];

/// Decoded triangle mesh payload before admission into `cadmpeg_ir::tessellation::Tessellation`.
#[derive(Debug, Clone)]
pub(crate) struct RawMesh {
    pub(crate) vertices: Vec<FinitePoint3>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) normals: Option<Vec<FiniteVector3>>,
}

/// One decoded 3D representation item belonging to an `IFCSHAPEREPRESENTATION`.
#[derive(Debug, Clone)]
pub(crate) enum DecodedItem {
    Mesh {
        item_id: u64,
        mesh: RawMesh,
    },
    Mapped {
        item_id: u64,
        map_id: u64,
        transform: Transform,
    },
}

/// Memoized resolver for relative `IFCLOCALPLACEMENT` chains with cycle guards.
pub(crate) struct PlacementResolver<'a> {
    graph: &'a EntityGraph,
    length_to_mm: f64,
    cache: BTreeMap<u64, Option<Transform>>,
    reported_cycles: BTreeSet<u64>,
}

impl<'a> PlacementResolver<'a> {
    pub(crate) fn new(graph: &'a EntityGraph, length_to_mm: f64) -> Self {
        Self {
            graph,
            length_to_mm,
            cache: BTreeMap::new(),
            reported_cycles: BTreeSet::new(),
        }
    }

    pub(crate) fn world_transform(
        &mut self,
        placement_id: u64,
        losses: &mut Vec<LossNote>,
    ) -> Option<Transform> {
        let mut visiting = BTreeSet::new();
        self.resolve_inner(placement_id, 0, &mut visiting, losses)
    }

    fn resolve_inner(
        &mut self,
        placement_id: u64,
        depth: usize,
        visiting: &mut BTreeSet<u64>,
        losses: &mut Vec<LossNote>,
    ) -> Option<Transform> {
        if let Some(cached) = self.cache.get(&placement_id) {
            return *cached;
        }
        if depth >= MAX_PLACEMENT_DEPTH || !visiting.insert(placement_id) {
            if self.reported_cycles.insert(placement_id) {
                losses.push(IfcLossCode::PlacementCycle.note(format!(
                    "IFCLOCALPLACEMENT #{placement_id} forms a cycle or exceeds nesting limit {MAX_PLACEMENT_DEPTH}"
                )));
            }
            return None;
        }

        let Some(rec) = self.graph.get(placement_id) else {
            visiting.remove(&placement_id);
            self.cache.insert(placement_id, None);
            return None;
        };

        let result = if rec.type_name == "IFCLOCALPLACEMENT" {
            let parent = match rec.ref_arg(0) {
                Some(parent_id) => {
                    let Some(next_depth) = depth.checked_add(1) else {
                        visiting.remove(&placement_id);
                        return None;
                    };
                    match self.resolve_inner(parent_id, next_depth, visiting, losses) {
                        Some(tf) => Some(tf),
                        None => {
                            visiting.remove(&placement_id);
                            self.cache.insert(placement_id, None);
                            return None;
                        }
                    }
                }
                None => None,
            };
            let local = rec
                .ref_arg(1)
                .and_then(|rel_id| axis2_placement_any(self.graph, rel_id, self.length_to_mm))
                .unwrap_or_else(Transform::identity);
            match parent {
                Some(parent_tf) => parent_tf.compose(local).ok(),
                None => Some(local),
            }
        } else {
            None
        };

        visiting.remove(&placement_id);
        self.cache.insert(placement_id, result);
        result
    }
}

/// Computes the relative transform placing `child` inside `parent`'s frame.
pub(crate) fn relative_transform(
    parent_world: Option<Transform>,
    child_world: Option<Transform>,
) -> Option<Transform> {
    match (parent_world, child_world) {
        (None, child) => child,
        (Some(_), None) => None,
        (Some(parent), Some(child)) => {
            affine_inverse(parent).and_then(|inv| inv.compose(child).ok())
        }
    }
}

/// Inverts a finite 3×4 affine transform; returns `None` if singular or non-finite.
pub(crate) fn affine_inverse(tf: Transform) -> Option<Transform> {
    let r = tf.rows();
    let a = [
        [r[0][0], r[0][1], r[0][2]],
        [r[1][0], r[1][1], r[1][2]],
        [r[2][0], r[2][1], r[2][2]],
    ];
    let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
        - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    if !det.is_finite() || det.abs() <= MIN_AFFINE_DETERMINANT {
        return None;
    }
    let inv_det = 1.0 / det;
    let m = [
        [
            (a[1][1] * a[2][2] - a[1][2] * a[2][1]) * inv_det,
            (a[0][2] * a[2][1] - a[0][1] * a[2][2]) * inv_det,
            (a[0][1] * a[1][2] - a[0][2] * a[1][1]) * inv_det,
        ],
        [
            (a[1][2] * a[2][0] - a[1][0] * a[2][2]) * inv_det,
            (a[0][0] * a[2][2] - a[0][2] * a[2][0]) * inv_det,
            (a[0][2] * a[1][0] - a[0][0] * a[1][2]) * inv_det,
        ],
        [
            (a[1][0] * a[2][1] - a[1][1] * a[2][0]) * inv_det,
            (a[0][1] * a[2][0] - a[0][0] * a[2][1]) * inv_det,
            (a[0][0] * a[1][1] - a[0][1] * a[1][0]) * inv_det,
        ],
    ];
    let t = [r[0][3], r[1][3], r[2][3]];
    let nt = [
        -(m[0][0] * t[0] + m[0][1] * t[1] + m[0][2] * t[2]),
        -(m[1][0] * t[0] + m[1][1] * t[1] + m[1][2] * t[2]),
        -(m[2][0] * t[0] + m[2][1] * t[1] + m[2][2] * t[2]),
    ];
    Transform::affine([
        [m[0][0], m[0][1], m[0][2], nt[0]],
        [m[1][0], m[1][1], m[1][2], nt[1]],
        [m[2][0], m[2][1], m[2][2], nt[2]],
    ])
}

/// Decodes `IFCAXIS2PLACEMENT3D` or `IFCAXIS2PLACEMENT2D` into a CADIR `Transform`.
pub(crate) fn axis2_placement_any(
    graph: &EntityGraph,
    id: u64,
    length_to_mm: f64,
) -> Option<Transform> {
    let rec = graph.get(id)?;
    match rec.type_name.as_str() {
        "IFCAXIS2PLACEMENT3D" => axis2_placement_3d(graph, rec, length_to_mm),
        "IFCAXIS2PLACEMENT2D" => {
            let (origin, x_dir, y_dir) = axis2_placement_2d(graph, rec, length_to_mm);
            Transform::affine([
                [x_dir[0], y_dir[0], 0.0, origin[0]],
                [x_dir[1], y_dir[1], 0.0, origin[1]],
                [0.0, 0.0, 1.0, 0.0],
            ])
        }
        _ => None,
    }
}

/// Constructs a right-handed orthonormal frame from `IFCAXIS2PLACEMENT3D`
/// per ISO 16739-1 (default `Z=(0,0,1)`, `X=(1,0,0)`).
pub(crate) fn axis2_placement_3d(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
) -> Option<Transform> {
    let origin = rec
        .ref_arg(0)
        .and_then(|id| cartesian_point_3d(graph, id, length_to_mm))
        .unwrap_or([0.0, 0.0, 0.0]);
    let raw_z = rec
        .ref_arg(1)
        .and_then(|id| direction_3d(graph, id))
        .unwrap_or([0.0, 0.0, 1.0]);
    let z = normalize(raw_z).unwrap_or([0.0, 0.0, 1.0]);
    let raw_x = rec
        .ref_arg(2)
        .and_then(|id| direction_3d(graph, id))
        .unwrap_or_else(|| fallback_x_for_z(z));
    let (x, y) = orthonormal_xy_from_z(z, raw_x);
    Transform::affine([
        [x[0], y[0], z[0], origin[0]],
        [x[1], y[1], z[1], origin[1]],
        [x[2], y[2], z[2], origin[2]],
    ])
}

fn axis2_placement_2d(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
) -> (Vec2, Vec2, Vec2) {
    let origin = rec
        .ref_arg(0)
        .and_then(|id| cartesian_point_2d(graph, id, length_to_mm))
        .unwrap_or([0.0, 0.0]);
    let raw_x = rec
        .ref_arg(1)
        .and_then(|id| direction_2d(graph, id))
        .unwrap_or([1.0, 0.0]);
    let x_len = (raw_x[0] * raw_x[0] + raw_x[1] * raw_x[1]).sqrt();
    let x = if x_len.is_finite() && x_len > MIN_UNIT_VECTOR_LEN {
        [raw_x[0] / x_len, raw_x[1] / x_len]
    } else {
        [1.0, 0.0]
    };
    let y = [-x[1], x[0]];
    (origin, x, y)
}

/// Decodes `IFCCARTESIANTRANSFORMATIONOPERATOR3D` and
/// `IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM` into a CADIR `Transform`.
pub(crate) fn cartesian_transformation_operator_3d(
    graph: &EntityGraph,
    id: u64,
    length_to_mm: f64,
) -> Option<Transform> {
    let rec = graph.get(id)?;
    if rec.type_name != "IFCCARTESIANTRANSFORMATIONOPERATOR3D"
        && rec.type_name != "IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM"
    {
        return None;
    }
    let origin = rec
        .ref_arg(2)
        .and_then(|pt_id| cartesian_point_3d(graph, pt_id, length_to_mm))
        .unwrap_or([0.0, 0.0, 0.0]);
    let sx = rec
        .number_arg(3)
        .filter(|v| v.is_finite() && v.abs() > MIN_SCALE_FACTOR)
        .unwrap_or(1.0);
    let is_nonuniform = rec.type_name == "IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM";
    let sy = if is_nonuniform {
        rec.number_arg(5)
            .filter(|v| v.is_finite() && v.abs() > MIN_SCALE_FACTOR)
            .unwrap_or(sx)
    } else {
        sx
    };
    let sz = if is_nonuniform {
        rec.number_arg(6)
            .filter(|v| v.is_finite() && v.abs() > MIN_SCALE_FACTOR)
            .unwrap_or(sx)
    } else {
        sx
    };

    let raw_x = rec.ref_arg(0).and_then(|d| direction_3d(graph, d));
    let raw_y = rec.ref_arg(1).and_then(|d| direction_3d(graph, d));
    let raw_z = rec.ref_arg(4).and_then(|d| direction_3d(graph, d));

    let z = raw_z
        .and_then(normalize)
        .or_else(|| match (raw_x, raw_y) {
            (Some(vx), Some(vy)) => normalize(cross(vx, vy)),
            _ => None,
        })
        .unwrap_or([0.0, 0.0, 1.0]);
    let hint_x = raw_x.unwrap_or_else(|| fallback_x_for_z(z));
    let (x, y) = orthonormal_xy_from_z(z, hint_x);
    let xs = scale(x, sx);
    let ys = scale(y, sy);
    let zs = scale(z, sz);
    Transform::affine([
        [xs[0], ys[0], zs[0], origin[0]],
        [xs[1], ys[1], zs[1], origin[1]],
        [xs[2], ys[2], zs[2], origin[2]],
    ])
}

/// Mutable state passed through recursive representation decoding.
pub(crate) struct RepDecodeState<'a> {
    pub(crate) graph: &'a EntityGraph,
    pub(crate) length_to_mm: f64,
    pub(crate) visiting_maps: BTreeSet<u64>,
    pub(crate) losses: &'a mut Vec<LossNote>,
    pub(crate) unsupported_counts: &'a mut BTreeMap<String, usize>,
}

/// Decodes all 3D geometry items attached to a product's `IFCPRODUCTDEFINITIONSHAPE`.
pub(crate) fn decode_product_shape(
    shape_id: u64,
    state: &mut RepDecodeState<'_>,
) -> Vec<DecodedItem> {
    let Some(shape) = state.graph.get(shape_id) else {
        return Vec::new();
    };
    if shape.type_name != "IFCPRODUCTDEFINITIONSHAPE" {
        return Vec::new();
    }
    let Some(rep_refs) = shape.list_arg(2) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for rep_ref in rep_refs {
        let Some(rep_id) = rep_ref.as_ref_id() else {
            continue;
        };
        let Some(rep) = state.graph.get(rep_id) else {
            continue;
        };
        if rep.type_name != "IFCSHAPEREPRESENTATION" {
            continue;
        }
        if !is_3d_representation(rep) {
            continue;
        }
        decode_shape_representation(rep, 0, state, &mut items);
    }
    items
}

/// Decodes all items of one `IFCSHAPEREPRESENTATION` (used directly for
/// `IFCREPRESENTATIONMAP` definitions).
pub(crate) fn decode_representation_items(
    rep_id: u64,
    depth: usize,
    state: &mut RepDecodeState<'_>,
) -> Vec<DecodedItem> {
    let Some(rep) = state.graph.get(rep_id) else {
        return Vec::new();
    };
    if rep.type_name != "IFCSHAPEREPRESENTATION" {
        return Vec::new();
    }
    let mut items = Vec::new();
    decode_shape_representation(rep, depth, state, &mut items);
    items
}

fn is_3d_representation(rep: &EntityRecord) -> bool {
    let rep_id_label = match rep.arg(1).and_then(IfcValue::as_string_bytes) {
        Some(bytes) => String::from_utf8_lossy(bytes).trim().to_ascii_uppercase(),
        None => String::new(),
    };
    let rep_type = match rep.arg(2).and_then(IfcValue::as_string_bytes) {
        Some(bytes) => String::from_utf8_lossy(bytes).trim().to_ascii_uppercase(),
        None => String::new(),
    };
    // Skip non-3D annotation/bounding-box representations silently.
    if matches!(
        rep_id_label.as_str(),
        "AXIS" | "FOOTPRINT" | "ANNOTATION" | "BOX" | "SURVEYPOINTS" | "CLEARANCE"
    ) || matches!(
        rep_type.as_str(),
        "BOUNDINGBOX" | "CURVE2D" | "GEOMETRICCURVESET" | "POINT" | "ANNOTATION2D"
    ) {
        return false;
    }
    matches!(
        rep_id_label.as_str(),
        "" | "BODY"
            | "TESSELLATION"
            | "FACETATION"
            | "BREP"
            | "SWEPTSOLID"
            | "MAPPEDREPRESENTATION"
    ) || matches!(
        rep_type.as_str(),
        "BREP"
            | "SWEPTSOLID"
            | "TESSELLATION"
            | "FACETATION"
            | "MAPPEDREPRESENTATION"
            | "CSG"
            | "CLIPPING"
            | "SURFACEMODEL"
            | "ADVANCEDBREP"
    )
}

fn decode_shape_representation(
    rep: &EntityRecord,
    depth: usize,
    state: &mut RepDecodeState<'_>,
    out: &mut Vec<DecodedItem>,
) {
    let Some(item_refs) = rep.list_arg(3) else {
        return;
    };
    for item_ref in item_refs {
        let Some(item_id) = item_ref.as_ref_id() else {
            continue;
        };
        let Some(item) = state.graph.get(item_id) else {
            continue;
        };
        match item.type_name.as_str() {
            "IFCTRIANGULATEDFACESET" => {
                match decode_triangulated_face_set(state.graph, item, state.length_to_mm) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCTRIANGULATEDFACESET #{item_id}: {msg}")),
                    ),
                }
            }
            "IFCPOLYGONALFACESET" => {
                match decode_polygonal_face_set(state.graph, item, state.length_to_mm) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCPOLYGONALFACESET #{item_id}: {msg}")),
                    ),
                }
            }
            "IFCFACETEDBREP" | "IFCFACETEDBREPWITHVOIDS" => {
                if item.type_name == "IFCFACETEDBREPWITHVOIDS" {
                    state.losses.push(IfcLossCode::GeometryUnsupported.note(format!(
                        "IFCFACETEDBREPWITHVOIDS #{item_id}: inner voids skipped; outer shell decoded"
                    )));
                }
                match decode_faceted_brep(state.graph, item, state.length_to_mm) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("{} #{item_id}: {msg}", item.type_name)),
                    ),
                }
            }
            "IFCEXTRUDEDAREASOLID" => {
                match decode_extruded_area_solid(state.graph, item, state.length_to_mm) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCEXTRUDEDAREASOLID #{item_id}: {msg}")),
                    ),
                }
            }
            "IFCMAPPEDITEM" => {
                if depth >= MAX_MAP_DEPTH {
                    state.losses.push(IfcLossCode::GeometryInvalid.note(format!(
                        "IFCMAPPEDITEM #{item_id}: mapping nesting exceeded limit {MAX_MAP_DEPTH}"
                    )));
                    continue;
                }
                let Some(map_id) = item.ref_arg(0) else {
                    state.losses.push(IfcLossCode::GeometryInvalid.note(format!(
                        "IFCMAPPEDITEM #{item_id}: missing MappingSource reference"
                    )));
                    continue;
                };
                if !state.visiting_maps.insert(map_id) {
                    state.losses.push(IfcLossCode::GeometryInvalid.note(format!(
                        "IFCMAPPEDITEM #{item_id}: cyclic IFCREPRESENTATIONMAP #{map_id}"
                    )));
                    continue;
                }
                let Some(map_rec) = state.graph.get(map_id) else {
                    state.visiting_maps.remove(&map_id);
                    state.losses.push(IfcLossCode::GeometryInvalid.note(format!(
                        "IFCMAPPEDITEM #{item_id}: IFCREPRESENTATIONMAP #{map_id} not found"
                    )));
                    continue;
                };
                let origin_tf = map_rec
                    .ref_arg(0)
                    .and_then(|id| axis2_placement_any(state.graph, id, state.length_to_mm))
                    .unwrap_or_else(Transform::identity);
                let target_tf = item
                    .ref_arg(1)
                    .and_then(|id| {
                        cartesian_transformation_operator_3d(state.graph, id, state.length_to_mm)
                    })
                    .unwrap_or_else(Transform::identity);
                let combined =
                    affine_inverse(origin_tf).and_then(|inv| target_tf.compose(inv).ok());
                state.visiting_maps.remove(&map_id);
                if let Some(transform) = combined {
                    out.push(DecodedItem::Mapped {
                        item_id,
                        map_id,
                        transform,
                    });
                } else {
                    state.losses.push(IfcLossCode::GeometryInvalid.note(format!(
                        "IFCMAPPEDITEM #{item_id}: singular or non-finite mapping transform"
                    )));
                }
            }
            other => {
                let entry = state
                    .unsupported_counts
                    .entry(other.to_owned())
                    .or_insert(0);
                if let Some(next) = entry.checked_add(1) {
                    *entry = next;
                }
            }
        }
    }
}

/// Decodes `IFCTRIANGULATEDFACESET`.
fn decode_triangulated_face_set(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let coords_id = item.ref_arg(0).ok_or("missing Coordinates reference")?;
    let raw_pts = read_point_list_3d(graph, coords_id, length_to_mm)?;
    if raw_pts.len() > MAX_MESH_VERTICES {
        return Err("vertex count exceeds cap");
    }
    let vertices = raw_pts
        .into_iter()
        .map(to_finite_point)
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex coordinate")?;
    let vertex_count = vertices.len();

    let normals = match item.list_arg(1) {
        Some(norm_list) if !norm_list.is_empty() => {
            let mut decoded = Vec::with_capacity(norm_list.len());
            for entry in norm_list {
                let v = read_vec3_list(entry).ok_or("malformed normal entry")?;
                let n = normalize(v).unwrap_or(v);
                decoded.push(to_finite_vector(n).ok_or("non-finite normal vector")?);
            }
            (decoded.len() == vertex_count).then_some(decoded)
        }
        _ => None,
    };

    let coord_index = item.list_arg(3).ok_or("missing CoordIndex list")?;
    if coord_index.len() > MAX_MESH_TRIANGLES {
        return Err("triangle count exceeds cap");
    }
    let mut triangles = Vec::with_capacity(coord_index.len());
    for tri_val in coord_index {
        let Some(triple) = tri_val.as_list() else {
            return Err("triangle index entry is not a list");
        };
        if triple.len() != 3 {
            return Err("triangle index entry must have 3 indices");
        }
        let i0 = one_based_index(&triple[0], vertex_count)?;
        let i1 = one_based_index(&triple[1], vertex_count)?;
        let i2 = one_based_index(&triple[2], vertex_count)?;
        triangles.push([i0, i1, i2]);
    }
    if triangles.is_empty() {
        return Err("triangulated face set contains no triangles");
    }
    Ok(RawMesh {
        vertices,
        triangles,
        normals,
    })
}

/// Decodes `IFCPOLYGONALFACESET` (`IFCINDEXEDPOLYGONALFACE` / `IFCINDEXEDPOLYGONALFACEWITHVOIDS`).
fn decode_polygonal_face_set(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let coords_id = item.ref_arg(0).ok_or("missing Coordinates reference")?;
    let raw_pts = read_point_list_3d(graph, coords_id, length_to_mm)?;
    if raw_pts.len() > MAX_MESH_VERTICES {
        return Err("vertex count exceeds cap");
    }
    let vertices = raw_pts
        .iter()
        .copied()
        .map(to_finite_point)
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex coordinate")?;
    let raw_count = raw_pts.len();

    // Optional 1-based PnIndex remapping table.
    let pn_map: Option<Vec<usize>> = match item.list_arg(3) {
        Some(list) if !list.is_empty() => {
            let mut map = Vec::with_capacity(list.len());
            for entry in list {
                let idx = one_based_usize(entry, raw_count)?;
                map.push(idx);
            }
            Some(map)
        }
        _ => None,
    };

    let map_idx = |val: &IfcValue| -> Result<usize, &'static str> {
        match &pn_map {
            Some(table) => {
                let pn = one_based_usize(val, table.len())?;
                table.get(pn).copied().ok_or("PnIndex out of range")
            }
            None => one_based_usize(val, raw_count),
        }
    };

    let faces = item.list_arg(2).ok_or("missing Faces list")?;
    let mut triangles = Vec::new();
    for face_ref in faces {
        let Some(face_id) = face_ref.as_ref_id() else {
            continue;
        };
        let Some(face) = graph.get(face_id) else {
            continue;
        };
        let outer_vals = match face.type_name.as_str() {
            "IFCINDEXEDPOLYGONALFACE" | "IFCINDEXEDPOLYGONALFACEWITHVOIDS" => {
                face.list_arg(0).ok_or("face missing CoordIndex")?
            }
            _ => continue,
        };
        let mut outer_indices = Vec::with_capacity(outer_vals.len());
        for v in outer_vals {
            outer_indices.push(map_idx(v)?);
        }
        if outer_indices.len() < 3 {
            continue;
        }
        let mut hole_indices = Vec::new();
        if face.type_name == "IFCINDEXEDPOLYGONALFACEWITHVOIDS" {
            if let Some(inner_lists) = face.list_arg(1) {
                for inner_val in inner_lists {
                    if let Some(inner_list) = inner_val.as_list() {
                        let mut hole = Vec::with_capacity(inner_list.len());
                        for v in inner_list {
                            hole.push(map_idx(v)?);
                        }
                        if hole.len() >= 3 {
                            hole_indices.push(hole);
                        }
                    }
                }
            }
        }
        triangulate_indexed_face(&raw_pts, &outer_indices, &hole_indices, &mut triangles)?;
        if triangles.len() > MAX_MESH_TRIANGLES {
            return Err("triangle count exceeds cap");
        }
    }
    if triangles.is_empty() {
        return Err("polygonal face set produced no triangles");
    }
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

/// Decodes `IFCFACETEDBREP` (or outer shell of `IFCFACETEDBREPWITHVOIDS`).
fn decode_faceted_brep(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let shell_id = item.ref_arg(0).ok_or("missing Outer shell reference")?;
    let shell = graph.get(shell_id).ok_or("shell entity not found")?;
    if shell.type_name != "IFCCLOSEDSHELL" && shell.type_name != "IFCOPENSHELL" {
        return Err("expected IFCCLOSEDSHELL or IFCOPENSHELL");
    }
    let face_refs = shell.list_arg(0).ok_or("shell missing CfsFaces list")?;
    let mut raw_pts: Vec<Vec3> = Vec::new();
    let mut pt_index: BTreeMap<u64, usize> = BTreeMap::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();

    for face_ref in face_refs {
        let Some(face_id) = face_ref.as_ref_id() else {
            continue;
        };
        let Some(face) = graph.get(face_id) else {
            continue;
        };
        if face.type_name != "IFCFACE" {
            continue;
        }
        let Some(bounds) = face.list_arg(0) else {
            continue;
        };
        let mut outer_loop: Option<Vec<usize>> = None;
        let mut holes: Vec<Vec<usize>> = Vec::new();

        for bound_ref in bounds {
            let Some(bound_id) = bound_ref.as_ref_id() else {
                continue;
            };
            let Some(bound) = graph.get(bound_id) else {
                continue;
            };
            let is_outer = bound.type_name == "IFCFACEOUTERBOUND";
            if !is_outer && bound.type_name != "IFCFACEBOUND" {
                continue;
            }
            let Some(loop_id) = bound.ref_arg(0) else {
                continue;
            };
            let orientation = bound.bool_arg(1).unwrap_or(true);
            let Some(polyloop) = graph.get(loop_id) else {
                continue;
            };
            if polyloop.type_name != "IFCPOLYLOOP" {
                continue;
            }
            let Some(pt_refs) = polyloop.list_arg(0) else {
                continue;
            };
            let mut ring = Vec::with_capacity(pt_refs.len());
            for pt_ref in pt_refs {
                let Some(pt_id) = pt_ref.as_ref_id() else {
                    continue;
                };
                let idx = if let Some(&existing) = pt_index.get(&pt_id) {
                    existing
                } else {
                    let pt = cartesian_point_3d(graph, pt_id, length_to_mm)
                        .ok_or("IFCPOLYLOOP references missing or invalid point")?;
                    if raw_pts.len() >= MAX_MESH_VERTICES {
                        return Err("vertex count exceeds cap");
                    }
                    let new_idx = raw_pts.len();
                    raw_pts.push(pt);
                    pt_index.insert(pt_id, new_idx);
                    new_idx
                };
                ring.push(idx);
            }
            if !orientation {
                ring.reverse();
            }
            if ring.len() < 3 {
                continue;
            }
            if is_outer || outer_loop.is_none() {
                if let Some(prev) = outer_loop.replace(ring) {
                    holes.push(prev);
                }
            } else {
                holes.push(ring);
            }
        }

        if let Some(outer) = outer_loop {
            triangulate_indexed_face(&raw_pts, &outer, &holes, &mut triangles)?;
            if triangles.len() > MAX_MESH_TRIANGLES {
                return Err("triangle count exceeds cap");
            }
        }
    }

    if triangles.is_empty() {
        return Err("faceted brep produced no triangles");
    }
    let vertices = raw_pts
        .into_iter()
        .map(to_finite_point)
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex coordinate")?;
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

/// Decodes `IFCEXTRUDEDAREASOLID` into a closed watertight triangle mesh.
fn decode_extruded_area_solid(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let profile_id = item.ref_arg(0).ok_or("missing SweptArea reference")?;
    let profile_rec = graph.get(profile_id).ok_or("profile entity not found")?;
    let outer_2d = decode_profile_2d(graph, profile_rec, length_to_mm)?;
    if outer_2d.len() < 3 {
        return Err("extrusion profile has fewer than 3 vertices");
    }

    let position = item
        .ref_arg(1)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);
    let raw_dir = item
        .ref_arg(2)
        .and_then(|id| direction_3d(graph, id))
        .ok_or("missing ExtrudedDirection")?;
    let dir = normalize(raw_dir).ok_or("degenerate ExtrudedDirection")?;
    let raw_depth = item.number_arg(3).ok_or("missing Depth")?;
    let depth = raw_depth * length_to_mm;
    if !depth.is_finite() || depth <= 0.0 {
        return Err("extrusion Depth must be finite and positive");
    }

    let mut ring = outer_2d;
    // Ensure positive signed area (CCW in profile XY plane).
    if signed_area_2d(&ring) < 0.0 {
        ring.reverse();
    }
    let cap_tris = ear_clip_2d(&ring);
    if cap_tris.is_empty() {
        return Err("extrusion profile triangulation produced no triangles");
    }
    let n = ring.len();
    let total_verts = n.checked_mul(2).ok_or("vertex count overflow")?;
    if total_verts > MAX_MESH_VERTICES {
        return Err("vertex count exceeds cap");
    }

    let mut vertices = Vec::with_capacity(total_verts);
    let offset = scale(dir, depth);
    // Bottom ring (indices 0..n)
    for &[x, y] in &ring {
        let wp = position
            .apply_point(Point3::new(x, y, 0.0))
            .ok_or("non-finite transformed bottom vertex")?;
        vertices.push(wp);
    }
    // Top ring (indices n..2n)
    for &[x, y] in &ring {
        let wp = position
            .apply_point(Point3::new(x + offset[0], y + offset[1], offset[2]))
            .ok_or("non-finite transformed top vertex")?;
        vertices.push(wp);
    }

    let flip = dir[2] < 0.0;
    let mut triangles = Vec::new();
    // Caps
    for &[a, b, c] in &cap_tris {
        let a0 = u32::try_from(a).map_err(|_| "vertex index overflow")?;
        let b0 = u32::try_from(b).map_err(|_| "vertex index overflow")?;
        let c0 = u32::try_from(c).map_err(|_| "vertex index overflow")?;
        let a1 = u32::try_from(a.checked_add(n).ok_or("vertex index overflow")?)
            .map_err(|_| "vertex index overflow")?;
        let b1 = u32::try_from(b.checked_add(n).ok_or("vertex index overflow")?)
            .map_err(|_| "vertex index overflow")?;
        let c1 = u32::try_from(c.checked_add(n).ok_or("vertex index overflow")?)
            .map_err(|_| "vertex index overflow")?;
        if flip {
            triangles.push([a0, b0, c0]);
            triangles.push([a1, c1, b1]);
        } else {
            triangles.push([a0, c0, b0]);
            triangles.push([a1, b1, c1]);
        }
    }
    // Side walls
    for i in 0..n {
        let next = i
            .checked_add(1)
            .ok_or("vertex index overflow")?
            .checked_rem(n)
            .ok_or("empty ring")?;
        let b0 = u32::try_from(i).map_err(|_| "vertex index overflow")?;
        let b1 = u32::try_from(next).map_err(|_| "vertex index overflow")?;
        let t0 = u32::try_from(i.checked_add(n).ok_or("vertex index overflow")?)
            .map_err(|_| "vertex index overflow")?;
        let t1 = u32::try_from(next.checked_add(n).ok_or("vertex index overflow")?)
            .map_err(|_| "vertex index overflow")?;
        if flip {
            triangles.push([b0, t1, b1]);
            triangles.push([b0, t0, t1]);
        } else {
            triangles.push([b0, b1, t1]);
            triangles.push([b0, t1, t0]);
        }
    }
    if triangles.len() > MAX_MESH_TRIANGLES {
        return Err("triangle count exceeds cap");
    }
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

fn decode_profile_2d(
    graph: &EntityGraph,
    profile: &EntityRecord,
    length_to_mm: f64,
) -> Result<Vec<Vec2>, &'static str> {
    match profile.type_name.as_str() {
        "IFCRECTANGLEPROFILEDEF" => {
            let x_dim = profile.number_arg(3).ok_or("missing XDim")? * length_to_mm;
            let y_dim = profile.number_arg(4).ok_or("missing YDim")? * length_to_mm;
            if !x_dim.is_finite() || !y_dim.is_finite() || x_dim <= 0.0 || y_dim <= 0.0 {
                return Err("rectangle dimensions must be finite and positive");
            }
            let hx = x_dim * 0.5;
            let hy = y_dim * 0.5;
            let pts = [[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]];
            Ok(apply_profile_position_2d(
                graph,
                profile.ref_arg(2),
                length_to_mm,
                &pts,
            ))
        }
        "IFCCIRCLEPROFILEDEF" | "IFCCIRCLEHOLLOWPROFILEDEF" => {
            let radius = profile.number_arg(3).ok_or("missing Radius")? * length_to_mm;
            if !radius.is_finite() || radius <= 0.0 {
                return Err("circle radius must be finite and positive");
            }
            let mut pts = Vec::with_capacity(usize::try_from(CIRCLE_SEGMENTS).unwrap_or(32));
            for i in 0..CIRCLE_SEGMENTS {
                let angle = TAU * f64::from(i) / f64::from(CIRCLE_SEGMENTS);
                pts.push([radius * angle.cos(), radius * angle.sin()]);
            }
            Ok(apply_profile_position_2d(
                graph,
                profile.ref_arg(2),
                length_to_mm,
                &pts,
            ))
        }
        "IFCARBITRARYCLOSEDPROFILEDEF" | "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
            let curve_id = profile.ref_arg(2).ok_or("missing OuterCurve reference")?;
            let curve = graph.get(curve_id).ok_or("OuterCurve entity not found")?;
            let mut pts = decode_closed_curve_2d(graph, curve, length_to_mm)?;
            strip_closing_duplicate_2d(&mut pts);
            Ok(pts)
        }
        _ => Err("unsupported extrusion profile type"),
    }
}

fn apply_profile_position_2d(
    graph: &EntityGraph,
    pos_ref: Option<u64>,
    length_to_mm: f64,
    pts: &[Vec2],
) -> Vec<Vec2> {
    let Some(pos_id) = pos_ref else {
        return pts.to_vec();
    };
    let Some(pos_rec) = graph.get(pos_id) else {
        return pts.to_vec();
    };
    let (origin, x, y) = axis2_placement_2d(graph, pos_rec, length_to_mm);
    pts.iter()
        .map(|&[px, py]| {
            [
                origin[0] + px * x[0] + py * y[0],
                origin[1] + px * x[1] + py * y[1],
            ]
        })
        .collect()
}

fn decode_closed_curve_2d(
    graph: &EntityGraph,
    curve: &EntityRecord,
    length_to_mm: f64,
) -> Result<Vec<Vec2>, &'static str> {
    match curve.type_name.as_str() {
        "IFCPOLYLINE" => {
            let refs = curve.list_arg(0).ok_or("IFCPOLYLINE missing Points")?;
            let mut pts = Vec::with_capacity(refs.len());
            for r in refs {
                let id = r
                    .as_ref_id()
                    .ok_or("IFCPOLYLINE point is not a reference")?;
                let pt = cartesian_point_2d(graph, id, length_to_mm)
                    .ok_or("IFCPOLYLINE references invalid point")?;
                pts.push(pt);
            }
            Ok(pts)
        }
        "IFCINDEXEDPOLYCURVE" => {
            let list_id = curve
                .ref_arg(0)
                .ok_or("IFCINDEXEDPOLYCURVE missing Points reference")?;
            let list_pts = read_point_list_2d(graph, list_id, length_to_mm)?;
            if let Some(segments) = curve.list_arg(1) {
                let mut pts = Vec::new();
                for seg in segments {
                    let (name, inner) = seg.unwrap_typed();
                    if name == "IFCLINEINDEX" {
                        if let Some(idx_list) = inner.as_list() {
                            for idx_val in idx_list {
                                let idx = one_based_usize(idx_val, list_pts.len())?;
                                let pt = list_pts[idx];
                                if pts
                                    .last()
                                    .is_none_or(|prev: &Vec2| !points_close_2d(*prev, pt))
                                {
                                    pts.push(pt);
                                }
                            }
                        }
                    } else {
                        return Err("unsupported IFCINDEXEDPOLYCURVE segment type");
                    }
                }
                Ok(pts)
            } else {
                Ok(list_pts)
            }
        }
        _ => Err("unsupported profile OuterCurve type"),
    }
}

fn triangulate_indexed_face(
    raw_pts: &[Vec3],
    outer_indices: &[usize],
    hole_indices: &[Vec<usize>],
    out_tris: &mut Vec<[u32; 3]>,
) -> Result<(), &'static str> {
    let mut outer_pts: Vec<Vec3> = Vec::with_capacity(outer_indices.len());
    let mut outer_clean: Vec<usize> = Vec::with_capacity(outer_indices.len());
    for &idx in outer_indices {
        let Some(&pt) = raw_pts.get(idx) else {
            return Err("face vertex index out of bounds");
        };
        if outer_clean.last().is_some_and(|&prev| prev == idx) {
            continue;
        }
        outer_pts.push(pt);
        outer_clean.push(idx);
    }
    if outer_clean.len() > 2 && outer_clean.first() == outer_clean.last() {
        outer_clean.pop();
        outer_pts.pop();
    }
    if outer_clean.len() < 3 {
        return Ok(());
    }
    if outer_clean.len() == 3 && hole_indices.is_empty() {
        out_tris.push([
            u32::try_from(outer_clean[0]).map_err(|_| "vertex index overflow")?,
            u32::try_from(outer_clean[1]).map_err(|_| "vertex index overflow")?,
            u32::try_from(outer_clean[2]).map_err(|_| "vertex index overflow")?,
        ]);
        return Ok(());
    }

    let Some((outer_2d_raw, origin, u_axis, v_axis)) = project_polygon_to_2d(&outer_pts) else {
        // Fallback fan triangulation when normal is degenerate.
        let i0 = u32::try_from(outer_clean[0]).map_err(|_| "vertex index overflow")?;
        for pair in outer_clean[1..].windows(2) {
            let i1 = u32::try_from(pair[0]).map_err(|_| "vertex index overflow")?;
            let i2 = u32::try_from(pair[1]).map_err(|_| "vertex index overflow")?;
            out_tris.push([i0, i1, i2]);
        }
        return Ok(());
    };

    let mut outer_2d = outer_2d_raw;
    let mut flip_winding = false;
    if signed_area_2d(&outer_2d) < 0.0 {
        outer_2d.reverse();
        outer_clean.reverse();
        flip_winding = true;
    }

    let mut holes_2d: Vec<(Vec<Vec2>, Vec<usize>)> = Vec::new();
    for hole in hole_indices {
        let mut h_idx: Vec<usize> = Vec::with_capacity(hole.len());
        let mut h_2d: Vec<Vec2> = Vec::with_capacity(hole.len());
        for &idx in hole {
            let Some(&pt) = raw_pts.get(idx) else {
                continue;
            };
            if h_idx.last().is_some_and(|&prev| prev == idx) {
                continue;
            }
            let rel = sub(pt, origin);
            h_2d.push([dot(rel, u_axis), dot(rel, v_axis)]);
            h_idx.push(idx);
        }
        if h_idx.len() > 2 && h_idx.first() == h_idx.last() {
            h_idx.pop();
            h_2d.pop();
        }
        if h_idx.len() >= 3 {
            // Holes must be CW relative to CCW outer loop.
            if signed_area_2d(&h_2d) > 0.0 {
                h_2d.reverse();
                h_idx.reverse();
            }
            holes_2d.push((h_2d, h_idx));
        }
    }

    let (merged_2d, merged_idx) = if holes_2d.is_empty() {
        (outer_2d, outer_clean)
    } else {
        bridge_holes_2d(outer_2d, outer_clean, holes_2d)
    };

    let tris = ear_clip_2d(&merged_2d);
    for [a, b, c] in tris {
        let ia = u32::try_from(merged_idx[a]).map_err(|_| "vertex index overflow")?;
        let ib = u32::try_from(merged_idx[b]).map_err(|_| "vertex index overflow")?;
        let ic = u32::try_from(merged_idx[c]).map_err(|_| "vertex index overflow")?;
        if flip_winding {
            out_tris.push([ia, ic, ib]);
        } else {
            out_tris.push([ia, ib, ic]);
        }
    }
    Ok(())
}

/// Bridges CW hole rings into a CCW outer ring using rightmost-vertex visibility.
fn bridge_holes_2d(
    mut outer: Vec<Vec2>,
    mut outer_ids: Vec<usize>,
    mut holes: Vec<(Vec<Vec2>, Vec<usize>)>,
) -> (Vec<Vec2>, Vec<usize>) {
    holes.sort_by(|a, b| {
        let max_a = a.0.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
        let max_b = b.0.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
        max_b.total_cmp(&max_a)
    });

    for (hole, hole_ids) in holes {
        let Some((h_max_idx, _)) = hole
            .iter()
            .enumerate()
            .max_by(|a, b| a.1[0].total_cmp(&b.1[0]))
        else {
            continue;
        };
        let m = hole[h_max_idx];
        // Find the nearest visible outer vertex at or to the right of `m`.
        let bridge_idx = outer
            .iter()
            .enumerate()
            .min_by(|(_, p1), (_, p2)| {
                let d1 = dist_sq_2d(m, **p1);
                let d2 = dist_sq_2d(m, **p2);
                d1.total_cmp(&d2)
            })
            .map(|(idx, _)| idx);
        let Some(b_idx) = bridge_idx else {
            continue;
        };
        let Some(insert_pos) = b_idx.checked_add(1) else {
            continue;
        };
        let mut new_outer = Vec::with_capacity(
            outer
                .len()
                .checked_add(hole.len())
                .and_then(|v| v.checked_add(2))
                .unwrap_or(outer.len()),
        );
        let mut new_ids = Vec::with_capacity(new_outer.capacity());
        new_outer.extend_from_slice(&outer[..insert_pos]);
        new_ids.extend_from_slice(&outer_ids[..insert_pos]);
        for offset in 0..hole.len() {
            let Some(idx) = h_max_idx
                .checked_add(offset)
                .and_then(|s| s.checked_rem(hole.len()))
            else {
                continue;
            };
            new_outer.push(hole[idx]);
            new_ids.push(hole_ids[idx]);
        }
        new_outer.push(hole[h_max_idx]);
        new_ids.push(hole_ids[h_max_idx]);
        new_outer.push(outer[b_idx]);
        new_ids.push(outer_ids[b_idx]);
        new_outer.extend_from_slice(&outer[insert_pos..]);
        new_ids.extend_from_slice(&outer_ids[insert_pos..]);
        outer = new_outer;
        outer_ids = new_ids;
    }
    (outer, outer_ids)
}

/// Triangulates a simple CCW 2D polygon using ear-clipping with fan fallback.
fn ear_clip_2d(pts: &[Vec2]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[0, 1, 2]];
    }
    let mut indices: Vec<usize> = (0..n).collect();
    let mut tris = Vec::new();
    if let Some(cap) = n.checked_sub(2) {
        tris.reserve(cap);
    }
    let mut guard = n.checked_mul(n).unwrap_or(n);

    while indices.len() > 3 && guard > 0 {
        let Some(next_guard) = guard.checked_sub(1) else {
            break;
        };
        guard = next_guard;
        let len = indices.len();
        let mut clipped = false;
        for pos in 0..len {
            let prev_pos = pos
                .checked_add(len)
                .and_then(|v| v.checked_sub(1))
                .and_then(|v| v.checked_rem(len))
                .unwrap_or(0);
            let prev = indices[prev_pos];
            let curr = indices[pos];
            let next_pos = pos
                .checked_add(1)
                .and_then(|v| v.checked_rem(len))
                .unwrap_or(0);
            let next = indices[next_pos];
            let a = pts[prev];
            let b = pts[curr];
            let c = pts[next];
            if cross_2d(a, b, c) <= MIN_EAR_CROSS_2D {
                continue;
            }
            let any_inside = indices.iter().any(|&other| {
                other != prev
                    && other != curr
                    && other != next
                    && point_in_triangle_2d(pts[other], a, b, c)
            });
            if !any_inside {
                tris.push([prev, curr, next]);
                indices.remove(pos);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if indices.len() == 3 {
        tris.push([indices[0], indices[1], indices[2]]);
    } else if indices.len() > 3 {
        // Fallback fan for nearly collinear/degenerate remaining ring.
        let root = indices[0];
        for pair in indices[1..].windows(2) {
            tris.push([root, pair[0], pair[1]]);
        }
    }
    tris
}

fn project_polygon_to_2d(pts: &[Vec3]) -> Option<(Vec<Vec2>, Vec3, Vec3, Vec3)> {
    let origin = pts.first().copied()?;
    let mut normal = [0.0, 0.0, 0.0];
    let n = pts.len();
    for i in 0..n {
        let curr = pts[i];
        let next = pts[i.checked_add(1)?.checked_rem(n)?];
        normal[0] += (curr[1] - next[1]) * (curr[2] + next[2]);
        normal[1] += (curr[2] - next[2]) * (curr[0] + next[0]);
        normal[2] += (curr[0] - next[0]) * (curr[1] + next[1]);
    }
    let z = normalize(normal)?;
    let (u, v) = orthonormal_xy_from_z(z, fallback_x_for_z(z));
    let projected = pts
        .iter()
        .map(|&p| {
            let rel = sub(p, origin);
            [dot(rel, u), dot(rel, v)]
        })
        .collect();
    Some((projected, origin, u, v))
}

fn read_point_list_3d(
    graph: &EntityGraph,
    id: u64,
    length_to_mm: f64,
) -> Result<Vec<Vec3>, &'static str> {
    let rec = graph
        .get(id)
        .ok_or("IFCCARTESIANPOINTLIST3D entity not found")?;
    if rec.type_name != "IFCCARTESIANPOINTLIST3D" {
        return Err("expected IFCCARTESIANPOINTLIST3D");
    }
    let coord_list = rec
        .list_arg(0)
        .ok_or("IFCCARTESIANPOINTLIST3D missing CoordList")?;
    if coord_list.len() > MAX_MESH_VERTICES {
        return Err("point list exceeds vertex cap");
    }
    let mut pts = Vec::with_capacity(coord_list.len());
    for entry in coord_list {
        let v = read_vec3_list(entry).ok_or("malformed 3D point entry")?;
        let scaled = scale(v, length_to_mm);
        if !scaled[0].is_finite() || !scaled[1].is_finite() || !scaled[2].is_finite() {
            return Err("non-finite scaled 3D point");
        }
        pts.push(scaled);
    }
    Ok(pts)
}

fn read_point_list_2d(
    graph: &EntityGraph,
    id: u64,
    length_to_mm: f64,
) -> Result<Vec<Vec2>, &'static str> {
    let rec = graph
        .get(id)
        .ok_or("IFCCARTESIANPOINTLIST2D entity not found")?;
    if rec.type_name != "IFCCARTESIANPOINTLIST2D" {
        return Err("expected IFCCARTESIANPOINTLIST2D");
    }
    let coord_list = rec
        .list_arg(0)
        .ok_or("IFCCARTESIANPOINTLIST2D missing CoordList")?;
    let mut pts = Vec::with_capacity(coord_list.len());
    for entry in coord_list {
        let list = entry.as_list().ok_or("malformed 2D point entry")?;
        let x = list
            .first()
            .and_then(IfcValue::as_number)
            .ok_or("missing X")?
            * length_to_mm;
        let y = list
            .get(1)
            .and_then(IfcValue::as_number)
            .ok_or("missing Y")?
            * length_to_mm;
        if !x.is_finite() || !y.is_finite() {
            return Err("non-finite scaled 2D point");
        }
        pts.push([x, y]);
    }
    Ok(pts)
}

fn cartesian_point_3d(graph: &EntityGraph, id: u64, length_to_mm: f64) -> Option<Vec3> {
    let rec = graph.get(id)?;
    if rec.type_name != "IFCCARTESIANPOINT" {
        return None;
    }
    let coords = rec.list_arg(0)?;
    let x = coords.first().and_then(IfcValue::as_number)? * length_to_mm;
    let y = coords.get(1).and_then(IfcValue::as_number).unwrap_or(0.0) * length_to_mm;
    let z = coords.get(2).and_then(IfcValue::as_number).unwrap_or(0.0) * length_to_mm;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn cartesian_point_2d(graph: &EntityGraph, id: u64, length_to_mm: f64) -> Option<Vec2> {
    let rec = graph.get(id)?;
    if rec.type_name != "IFCCARTESIANPOINT" {
        return None;
    }
    let coords = rec.list_arg(0)?;
    let x = coords.first().and_then(IfcValue::as_number)? * length_to_mm;
    let y = coords.get(1).and_then(IfcValue::as_number).unwrap_or(0.0) * length_to_mm;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

fn direction_3d(graph: &EntityGraph, id: u64) -> Option<Vec3> {
    let rec = graph.get(id)?;
    if rec.type_name != "IFCDIRECTION" {
        return None;
    }
    let ratios = rec.list_arg(0)?;
    let x = ratios.first().and_then(IfcValue::as_number)?;
    let y = ratios.get(1).and_then(IfcValue::as_number).unwrap_or(0.0);
    let z = ratios.get(2).and_then(IfcValue::as_number).unwrap_or(0.0);
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn direction_2d(graph: &EntityGraph, id: u64) -> Option<Vec2> {
    let rec = graph.get(id)?;
    if rec.type_name != "IFCDIRECTION" {
        return None;
    }
    let ratios = rec.list_arg(0)?;
    let x = ratios.first().and_then(IfcValue::as_number)?;
    let y = ratios.get(1).and_then(IfcValue::as_number).unwrap_or(0.0);
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

fn read_vec3_list(val: &IfcValue) -> Option<Vec3> {
    let list = val.as_list()?;
    let x = list.first().and_then(IfcValue::as_number)?;
    let y = list.get(1).and_then(IfcValue::as_number)?;
    let z = list.get(2).and_then(IfcValue::as_number)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn one_based_usize(val: &IfcValue, len: usize) -> Result<usize, &'static str> {
    let raw = val.as_int().ok_or("expected integer index")?;
    if raw < 1 {
        return Err("1-based index must be >= 1");
    }
    let zero = usize::try_from(raw)
        .ok()
        .and_then(|v| v.checked_sub(1))
        .ok_or("index out of usize range")?;
    if zero >= len {
        return Err("1-based index out of bounds");
    }
    Ok(zero)
}

fn one_based_index(val: &IfcValue, len: usize) -> Result<u32, &'static str> {
    let zero = one_based_usize(val, len)?;
    u32::try_from(zero).map_err(|_| "vertex index exceeds u32")
}

fn to_finite_point(p: Vec3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(p[0], p[1], p[2]))
}

fn to_finite_vector(v: Vec3) -> Option<FiniteVector3> {
    FiniteVector3::new(Vector3::new(v[0], v[1], v[2]))
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(v: Vec3, s: f64) -> Vec3 {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn normalize(v: Vec3) -> Option<Vec3> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !len.is_finite() || len <= MIN_NORMAL_LEN {
        return None;
    }
    let inv = 1.0 / len;
    Some([v[0] * inv, v[1] * inv, v[2] * inv])
}

fn fallback_x_for_z(z: Vec3) -> Vec3 {
    let Some(unit) =
        cadmpeg_ir::scalar::UnitVector3::normalized(cadmpeg_ir::math::Vector3::from(z))
    else {
        return [1.0, 0.0, 0.0];
    };
    let x = *cadmpeg_ir::scalar::reference::ReferenceRule::IFC_PLANE
        .direction(unit)
        .as_raw();
    [x.x, x.y, x.z]
}

fn orthonormal_xy_from_z(z: Vec3, hint_x: Vec3) -> (Vec3, Vec3) {
    let proj = dot(hint_x, z);
    let ortho_x = [
        hint_x[0] - proj * z[0],
        hint_x[1] - proj * z[1],
        hint_x[2] - proj * z[2],
    ];
    let x = normalize(ortho_x).unwrap_or_else(|| fallback_x_for_z(z));
    let y = normalize(cross(z, x)).unwrap_or([0.0, 1.0, 0.0]);
    (x, y)
}

fn signed_area_2d(pts: &[Vec2]) -> f64 {
    let n = pts.len();
    let mut sum = 0.0;
    for i in 0..n {
        let Some(next_i) = i.checked_add(1) else {
            return 0.0;
        };
        let a = pts[i];
        let Some(next_idx) = next_i.checked_rem(n) else {
            return 0.0;
        };
        let b = pts[next_idx];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

fn cross_2d(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_triangle_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let c1 = cross_2d(a, b, p);
    let c2 = cross_2d(b, c, p);
    let c3 = cross_2d(c, a, p);
    c1 >= -BARYCENTRIC_EDGE_TOLERANCE
        && c2 >= -BARYCENTRIC_EDGE_TOLERANCE
        && c3 >= -BARYCENTRIC_EDGE_TOLERANCE
}

fn dist_sq_2d(a: Vec2, b: Vec2) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

fn points_close_2d(a: Vec2, b: Vec2) -> bool {
    dist_sq_2d(a, b) <= COINCIDENT_POINT_SQ_2D
}

fn strip_closing_duplicate_2d(pts: &mut Vec<Vec2>) {
    while pts.len() > 3 {
        if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
            if points_close_2d(first, last) {
                pts.pop();
                continue;
            }
        }
        break;
    }
}
