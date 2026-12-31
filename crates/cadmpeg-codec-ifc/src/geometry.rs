// SPDX-License-Identifier: Apache-2.0
//! ISO 16739-1 placement composition, profile tessellation, and solid/mesh decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::transform::Transform;

use crate::brep::{
    decode_advanced_brep, decode_surface_geometry, reference_surface_normal, BrepOutcome,
};
use crate::csg::{
    csg_primitive_to_mesh, decode_boolean_result, decode_csg_primitive_brep, decode_csg_solid,
    is_csg_primitive, BoolOutcome, CsgDecodeInput, CsgOutcome,
};
use crate::curves::{
    decode_curve_3d, decode_profile_2d, prepare_profile_mesh_data, trim_directrix_3d,
    PreparedProfile, Profile2D,
};
pub(crate) use crate::geom_math::RawMesh;
use crate::geom_math::{
    axis2_placement_any, bridge_holes_2d, cartesian_point_3d, cross, direction_3d, dot,
    ear_clip_2d, fallback_x_for_z, normalize, one_based_index, one_based_usize,
    orthonormal_xy_from_z, project_polygon_to_2d, read_point_list_3d, read_vec3_list, scale,
    signed_area_2d, sub, to_finite_point, to_finite_vector, Vec2, Vec3, CIRCLE_SEGMENTS,
    MAX_MESH_TRIANGLES, MAX_MESH_VERTICES,
};
use crate::loss::IfcLossCode;
use crate::parse::{EntityGraph, EntityRecord, IfcValue};
use crate::tapered::{
    decode_extruded_area_solid_tapered, decode_revolved_area_solid_tapered, TaperedOutcome,
};

// resource-cap: MAX_PLACEMENT_DEPTH = 1
const MAX_PLACEMENT_DEPTH: usize = 64;

// resource-cap: MAX_MAP_DEPTH = 1
const MAX_MAP_DEPTH: usize = 16;

const MIN_AFFINE_DETERMINANT: f64 = 1e-18;
const MIN_SCALE_FACTOR: f64 = 1e-15;
const MIN_REVOLVE_ANGLE_RAD: f64 = 1e-9;
const FULL_REVOLVE_TOL_RAD: f64 = 1e-6;
const MIN_INNER_RADIUS_MM: f64 = 1e-9;
const COINCIDENT_POINT_SQ_3D: f64 = 1e-18;

/// One decoded 3D representation item belonging to an `IFCSHAPEREPRESENTATION`.
#[derive(Debug, Clone)]
pub(crate) enum DecodedItem {
    Mesh {
        item_id: u64,
        mesh: RawMesh,
    },
    Brep {
        item_id: u64,
        body_id: BodyId,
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
pub(crate) struct RepDecodeState<'a, 'ctx, 'arena> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) ir: &'a mut CadIr,
    pub(crate) owner_name: Option<&'a str>,
    pub(crate) graph: &'a EntityGraph,
    pub(crate) length_to_mm: f64,
    pub(crate) angle_to_rad: f64,
    pub(crate) visiting_maps: BTreeSet<u64>,
    pub(crate) losses: &'a mut Vec<LossNote>,
    pub(crate) unsupported_counts: &'a mut BTreeMap<String, usize>,
    pub(crate) _marker: std::marker::PhantomData<&'arena ()>,
}

/// Decodes all 3D geometry items attached to a product's `IFCPRODUCTDEFINITIONSHAPE`.
pub(crate) fn decode_product_shape(
    shape_id: u64,
    state: &mut RepDecodeState<'_, '_, '_>,
) -> Result<Vec<DecodedItem>, cadmpeg_core::CodecError> {
    let Some(shape) = state.graph.get(shape_id) else {
        return Ok(Vec::new());
    };
    if shape.type_name != "IFCPRODUCTDEFINITIONSHAPE" {
        return Ok(Vec::new());
    }
    let Some(rep_refs) = shape.list_arg(2) else {
        return Ok(Vec::new());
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
        decode_shape_representation(rep, 0, state, &mut items)?;
    }
    Ok(items)
}

/// Decodes all items of one `IFCSHAPEREPRESENTATION` (used directly for
/// `IFCREPRESENTATIONMAP` definitions).
pub(crate) fn decode_representation_items(
    rep_id: u64,
    depth: usize,
    state: &mut RepDecodeState<'_, '_, '_>,
) -> Result<Vec<DecodedItem>, cadmpeg_core::CodecError> {
    let Some(rep) = state.graph.get(rep_id) else {
        return Ok(Vec::new());
    };
    if rep.type_name != "IFCSHAPEREPRESENTATION" {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    decode_shape_representation(rep, depth, state, &mut items)?;
    Ok(items)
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
    state: &mut RepDecodeState<'_, '_, '_>,
    out: &mut Vec<DecodedItem>,
) -> Result<(), cadmpeg_core::CodecError> {
    let Some(item_refs) = rep.list_arg(3) else {
        return Ok(());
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
                match decode_faceted_brep(state.graph, item, state.length_to_mm) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("{} #{item_id}: {msg}", item.type_name)),
                    ),
                }
            }
            "IFCSHELLBASEDSURFACEMODEL" | "IFCFACEBASEDSURFACEMODEL" => {
                match decode_surface_model(state.graph, item, state.length_to_mm) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("{} #{item_id}: {msg}", item.type_name)),
                    ),
                }
            }
            "IFCEXTRUDEDAREASOLID" => {
                match decode_extruded_area_solid(
                    state.graph,
                    item,
                    state.length_to_mm,
                    state.angle_to_rad,
                ) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCEXTRUDEDAREASOLID #{item_id}: {msg}")),
                    ),
                }
            }
            "IFCREVOLVEDAREASOLID" => {
                match decode_revolved_area_solid(
                    state.graph,
                    item,
                    state.length_to_mm,
                    state.angle_to_rad,
                ) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCREVOLVEDAREASOLID #{item_id}: {msg}")),
                    ),
                }
            }
            "IFCADVANCEDBREP" | "IFCADVANCEDBREPWITHVOIDS" => {
                match decode_advanced_brep(
                    state.ctx,
                    state.ir,
                    state.graph,
                    item,
                    state.length_to_mm,
                    state.angle_to_rad,
                    state.owner_name,
                )? {
                    BrepOutcome::Emitted(body_id) => {
                        out.push(DecodedItem::Brep { item_id, body_id });
                    }
                    BrepOutcome::Unsupported(reason) => {
                        let entry = state
                            .unsupported_counts
                            .entry(format!("{} ({reason})", item.type_name))
                            .or_insert(0);
                        if let Some(next) = entry.checked_add(1) {
                            *entry = next;
                        }
                    }
                    BrepOutcome::Invalid(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("{} #{item_id}: {msg}", item.type_name)),
                    ),
                }
            }
            "IFCFIXEDREFERENCESWEPTAREASOLID" => {
                match decode_fixed_reference_swept_area_solid(
                    state.graph,
                    item,
                    state.length_to_mm,
                    state.angle_to_rad,
                ) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCFIXEDREFERENCESWEPTAREASOLID #{item_id}: {msg}")),
                    ),
                }
            }
            "IFCSURFACECURVESWEPTAREASOLID" => {
                match decode_surface_curve_swept_area_solid(
                    state.graph,
                    item,
                    state.length_to_mm,
                    state.angle_to_rad,
                ) {
                    SolidOutcome::Mesh(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    SolidOutcome::Unsupported(reason) => {
                        let entry = state
                            .unsupported_counts
                            .entry(format!("IFCSURFACECURVESWEPTAREASOLID ({reason})"))
                            .or_insert(0);
                        if let Some(next) = entry.checked_add(1) {
                            *entry = next;
                        }
                    }
                    SolidOutcome::Invalid(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCSURFACECURVESWEPTAREASOLID #{item_id}: {msg}")),
                    ),
                }
            }
            "IFCSWEPTDISKSOLID" => {
                match decode_swept_disk_solid(
                    state.graph,
                    item,
                    state.length_to_mm,
                    state.angle_to_rad,
                ) {
                    Ok(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    Err(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCSWEPTDISKSOLID #{item_id}: {msg}")),
                    ),
                }
            }
            "IFCBOOLEANCLIPPINGRESULT" | "IFCBOOLEANRESULT" => {
                let outcome = decode_boolean_result(
                    state.graph,
                    item,
                    state.length_to_mm,
                    state.angle_to_rad,
                    0,
                    &|rec, d| {
                        eval_bool_operand(
                            state.graph,
                            rec,
                            state.length_to_mm,
                            state.angle_to_rad,
                            d,
                        )
                    },
                );
                match outcome {
                    BoolOutcome::Mesh(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    BoolOutcome::Unsupported(reason) => {
                        let entry = state
                            .unsupported_counts
                            .entry(format!("{} ({reason})", item.type_name))
                            .or_insert(0);
                        if let Some(next) = entry.checked_add(1) {
                            *entry = next;
                        }
                    }
                    BoolOutcome::Invalid(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("{} #{item_id}: {msg}", item.type_name)),
                    ),
                }
            }
            "IFCCSGSOLID" => {
                let outcome = decode_csg_solid(
                    state.ctx,
                    state.ir,
                    &CsgDecodeInput {
                        graph: state.graph,
                        item,
                        length_to_mm: state.length_to_mm,
                        angle_to_rad: state.angle_to_rad,
                        name: state.owner_name,
                        eval_fallback: &|rec, d| {
                            eval_bool_operand(
                                state.graph,
                                rec,
                                state.length_to_mm,
                                state.angle_to_rad,
                                d,
                            )
                        },
                    },
                )?;
                match outcome {
                    CsgOutcome::Brep(body_id) => out.push(DecodedItem::Brep { item_id, body_id }),
                    CsgOutcome::Mesh(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    CsgOutcome::Unsupported(reason) => {
                        let entry = state
                            .unsupported_counts
                            .entry(format!("IFCCSGSOLID ({reason})"))
                            .or_insert(0);
                        if let Some(next) = entry.checked_add(1) {
                            *entry = next;
                        }
                    }
                    CsgOutcome::Invalid(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid.note(format!("IFCCSGSOLID #{item_id}: {msg}")),
                    ),
                }
            }
            t if is_csg_primitive(t) => {
                match decode_csg_primitive_brep(
                    state.ctx,
                    state.ir,
                    state.graph,
                    item,
                    item_id,
                    state.length_to_mm,
                    state.owner_name,
                )? {
                    CsgOutcome::Brep(body_id) => out.push(DecodedItem::Brep { item_id, body_id }),
                    CsgOutcome::Mesh(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    CsgOutcome::Unsupported(reason) => {
                        let entry = state
                            .unsupported_counts
                            .entry(format!("{t} ({reason})"))
                            .or_insert(0);
                        if let Some(next) = entry.checked_add(1) {
                            *entry = next;
                        }
                    }
                    CsgOutcome::Invalid(msg) => state
                        .losses
                        .push(IfcLossCode::GeometryInvalid.note(format!("{t} #{item_id}: {msg}"))),
                }
            }
            "IFCEXTRUDEDAREASOLIDTAPERED" => {
                match decode_extruded_area_solid_tapered(
                    state.graph,
                    item,
                    state.length_to_mm,
                    state.angle_to_rad,
                ) {
                    TaperedOutcome::Mesh(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    TaperedOutcome::Unsupported(reason) => {
                        let entry = state
                            .unsupported_counts
                            .entry(format!("IFCEXTRUDEDAREASOLIDTAPERED ({reason})"))
                            .or_insert(0);
                        if let Some(next) = entry.checked_add(1) {
                            *entry = next;
                        }
                    }
                    TaperedOutcome::Invalid(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCEXTRUDEDAREASOLIDTAPERED #{item_id}: {msg}")),
                    ),
                }
            }
            "IFCREVOLVEDAREASOLIDTAPERED" => {
                match decode_revolved_area_solid_tapered(
                    state.graph,
                    item,
                    state.length_to_mm,
                    state.angle_to_rad,
                ) {
                    TaperedOutcome::Mesh(mesh) => out.push(DecodedItem::Mesh { item_id, mesh }),
                    TaperedOutcome::Unsupported(reason) => {
                        let entry = state
                            .unsupported_counts
                            .entry(format!("IFCREVOLVEDAREASOLIDTAPERED ({reason})"))
                            .or_insert(0);
                        if let Some(next) = entry.checked_add(1) {
                            *entry = next;
                        }
                    }
                    TaperedOutcome::Invalid(msg) => state.losses.push(
                        IfcLossCode::GeometryInvalid
                            .note(format!("IFCREVOLVEDAREASOLIDTAPERED #{item_id}: {msg}")),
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
    Ok(())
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

/// Decodes `IFCFACETEDBREP` and `IFCFACETEDBREPWITHVOIDS` (outer + inward-facing void shells).
fn decode_faceted_brep(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let outer_id = item.ref_arg(0).ok_or("missing Outer shell reference")?;
    let mut raw_pts: Vec<Vec3> = Vec::new();
    let mut pt_index: BTreeMap<u64, usize> = BTreeMap::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();

    append_shell_faces(
        graph,
        outer_id,
        length_to_mm,
        false,
        &mut raw_pts,
        &mut pt_index,
        &mut triangles,
    )?;

    if item.type_name == "IFCFACETEDBREPWITHVOIDS" {
        if let Some(void_refs) = item.list_arg(1) {
            for void_ref in void_refs {
                let Some(void_id) = void_ref.as_ref_id() else {
                    continue;
                };
                let start_tri = triangles.len();
                let mut void_pt_index: BTreeMap<u64, usize> = BTreeMap::new();
                if append_shell_faces(
                    graph,
                    void_id,
                    length_to_mm,
                    false,
                    &mut raw_pts,
                    &mut void_pt_index,
                    &mut triangles,
                )
                .is_ok()
                {
                    // Ensure void cavity triangles face inward (negative signed volume).
                    let void_slice = &mut triangles[start_tri..];
                    if signed_volume_of_triangles(&raw_pts, void_slice) > 0.0 {
                        for tri in void_slice {
                            tri.swap(1, 2);
                        }
                    }
                }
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

/// Decodes `IFCSHELLBASEDSURFACEMODEL` and `IFCFACEBASEDSURFACEMODEL`.
fn decode_surface_model(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let shell_refs = item
        .list_arg(0)
        .ok_or("missing surface model shells list")?;
    let mut raw_pts: Vec<Vec3> = Vec::new();
    let mut pt_index: BTreeMap<u64, usize> = BTreeMap::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();

    for shell_ref in shell_refs {
        let Some(shell_id) = shell_ref.as_ref_id() else {
            continue;
        };
        append_shell_faces(
            graph,
            shell_id,
            length_to_mm,
            true,
            &mut raw_pts,
            &mut pt_index,
            &mut triangles,
        )?;
    }

    if triangles.is_empty() {
        return Err("surface model produced no triangles");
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

fn append_shell_faces(
    graph: &EntityGraph,
    shell_id: u64,
    length_to_mm: f64,
    allow_connected_face_set: bool,
    raw_pts: &mut Vec<Vec3>,
    pt_index: &mut BTreeMap<u64, usize>,
    triangles: &mut Vec<[u32; 3]>,
) -> Result<(), &'static str> {
    let shell = graph.get(shell_id).ok_or("shell entity not found")?;
    let valid = shell.type_name == "IFCCLOSEDSHELL"
        || shell.type_name == "IFCOPENSHELL"
        || (allow_connected_face_set && shell.type_name == "IFCCONNECTEDFACESET");
    if !valid {
        return Err("expected IFCCLOSEDSHELL, IFCOPENSHELL, or IFCCONNECTEDFACESET");
    }
    let face_refs = shell.list_arg(0).ok_or("shell missing CfsFaces list")?;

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
            triangulate_indexed_face(raw_pts, &outer, &holes, triangles)?;
            if triangles.len() > MAX_MESH_TRIANGLES {
                return Err("triangle count exceeds cap");
            }
        }
    }
    Ok(())
}

fn signed_volume_of_triangles(pts: &[Vec3], tris: &[[u32; 3]]) -> f64 {
    let mut sum = 0.0;
    for tri in tris {
        let (Ok(i0), Ok(i1), Ok(i2)) = (
            usize::try_from(tri[0]),
            usize::try_from(tri[1]),
            usize::try_from(tri[2]),
        ) else {
            continue;
        };
        let (Some(&a), Some(&b), Some(&c)) = (pts.get(i0), pts.get(i1), pts.get(i2)) else {
            continue;
        };
        sum += dot(a, cross(b, c));
    }
    sum / 6.0
}

enum SolidOutcome {
    Mesh(RawMesh),
    Unsupported(&'static str),
    Invalid(&'static str),
}

fn eval_bool_operand(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
    depth: usize,
) -> BoolOutcome {
    if is_csg_primitive(&item.type_name) {
        return match csg_primitive_to_mesh(graph, item, length_to_mm) {
            Ok(m) => BoolOutcome::Mesh(m),
            Err(e) => BoolOutcome::Invalid(e),
        };
    }
    match item.type_name.as_str() {
        "IFCCSGSOLID" => {
            let Some(root_id) = item.ref_arg(0) else {
                return BoolOutcome::Invalid("IFCCSGSOLID missing TreeRootExpression");
            };
            let Some(root_rec) = graph.get(root_id) else {
                return BoolOutcome::Invalid("TreeRootExpression not found");
            };
            eval_bool_operand(graph, root_rec, length_to_mm, angle_to_rad, depth)
        }
        "IFCBOOLEANRESULT" | "IFCBOOLEANCLIPPINGRESULT" => {
            decode_boolean_result(graph, item, length_to_mm, angle_to_rad, depth, &|rec, d| {
                eval_bool_operand(graph, rec, length_to_mm, angle_to_rad, d)
            })
        }
        "IFCTRIANGULATEDFACESET" => match decode_triangulated_face_set(graph, item, length_to_mm) {
            Ok(m) => BoolOutcome::Mesh(m),
            Err(e) => BoolOutcome::Invalid(e),
        },
        "IFCPOLYGONALFACESET" => match decode_polygonal_face_set(graph, item, length_to_mm) {
            Ok(m) => BoolOutcome::Mesh(m),
            Err(e) => BoolOutcome::Invalid(e),
        },
        "IFCFACETEDBREP" | "IFCFACETEDBREPWITHVOIDS" => {
            match decode_faceted_brep(graph, item, length_to_mm) {
                Ok(m) => BoolOutcome::Mesh(m),
                Err(e) => BoolOutcome::Invalid(e),
            }
        }
        "IFCEXTRUDEDAREASOLID" => {
            match decode_extruded_area_solid(graph, item, length_to_mm, angle_to_rad) {
                Ok(m) => BoolOutcome::Mesh(m),
                Err(e) => BoolOutcome::Invalid(e),
            }
        }
        "IFCREVOLVEDAREASOLID" => {
            match decode_revolved_area_solid(graph, item, length_to_mm, angle_to_rad) {
                Ok(m) => BoolOutcome::Mesh(m),
                Err(e) => BoolOutcome::Invalid(e),
            }
        }
        "IFCEXTRUDEDAREASOLIDTAPERED" => {
            match decode_extruded_area_solid_tapered(graph, item, length_to_mm, angle_to_rad) {
                TaperedOutcome::Mesh(m) => BoolOutcome::Mesh(m),
                TaperedOutcome::Unsupported(r) => BoolOutcome::Unsupported(r),
                TaperedOutcome::Invalid(e) => BoolOutcome::Invalid(e),
            }
        }
        "IFCREVOLVEDAREASOLIDTAPERED" => {
            match decode_revolved_area_solid_tapered(graph, item, length_to_mm, angle_to_rad) {
                TaperedOutcome::Mesh(m) => BoolOutcome::Mesh(m),
                TaperedOutcome::Unsupported(r) => BoolOutcome::Unsupported(r),
                TaperedOutcome::Invalid(e) => BoolOutcome::Invalid(e),
            }
        }
        "IFCSWEPTDISKSOLID" => {
            match decode_swept_disk_solid(graph, item, length_to_mm, angle_to_rad) {
                Ok(m) => BoolOutcome::Mesh(m),
                Err(e) => BoolOutcome::Invalid(e),
            }
        }
        "IFCFIXEDREFERENCESWEPTAREASOLID" => {
            match decode_fixed_reference_swept_area_solid(graph, item, length_to_mm, angle_to_rad) {
                Ok(m) => BoolOutcome::Mesh(m),
                Err(e) => BoolOutcome::Invalid(e),
            }
        }
        "IFCSURFACECURVESWEPTAREASOLID" => {
            match decode_surface_curve_swept_area_solid(graph, item, length_to_mm, angle_to_rad) {
                SolidOutcome::Mesh(m) => BoolOutcome::Mesh(m),
                SolidOutcome::Unsupported(r) => BoolOutcome::Unsupported(r),
                SolidOutcome::Invalid(e) => BoolOutcome::Invalid(e),
            }
        }
        _ => BoolOutcome::Unsupported("unsupported boolean operand"),
    }
}

/// Decodes `IFCEXTRUDEDAREASOLID` (including hollow & voided profiles) into a closed triangle mesh.
fn decode_extruded_area_solid(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<RawMesh, &'static str> {
    let profile_id = item.ref_arg(0).ok_or("missing SweptArea reference")?;
    let profile_rec = graph.get(profile_id).ok_or("profile entity not found")?;
    let profile = decode_profile_2d(graph, profile_rec, length_to_mm, angle_to_rad)?;
    let PreparedProfile {
        all_pts: all_2d,
        outer: outer_ring,
        voids: void_rings,
        cap_tris,
    } = prepare_profile_mesh_data(profile)?;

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

    let n = all_2d.len();
    let total_verts = n.checked_mul(2).ok_or("vertex count overflow")?;
    if total_verts > MAX_MESH_VERTICES {
        return Err("vertex count exceeds cap");
    }

    let mut vertices = Vec::with_capacity(total_verts);
    let offset = scale(dir, depth);
    // Bottom ring (indices 0..n)
    for &[x, y] in &all_2d {
        let wp = position
            .apply_point(Point3::new(x, y, 0.0))
            .ok_or("non-finite transformed bottom vertex")?;
        vertices.push(wp);
    }
    // Top ring (indices n..2n)
    for &[x, y] in &all_2d {
        let wp = position
            .apply_point(Point3::new(x + offset[0], y + offset[1], offset[2]))
            .ok_or("non-finite transformed top vertex")?;
        vertices.push(wp);
    }

    let flip = dir[2] < 0.0;
    let mut triangles = Vec::new();
    // Caps (already bridged with voids).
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

    // Side walls for outer CCW ring and every inner CW void ring.
    // Because outer is CCW and void rings are CW, the exact same winding formula
    // faces outward on the outer boundary and inward into every void cavity!
    let mut cursor = 0usize;
    let mut rings_len = vec![outer_ring.len()];
    for v in &void_rings {
        rings_len.push(v.len());
    }
    for ring_len in rings_len {
        for i in 0..ring_len {
            let next = i
                .checked_add(1)
                .ok_or("vertex index overflow")?
                .checked_rem(ring_len)
                .ok_or("empty ring")?;
            let idx0 = cursor.checked_add(i).ok_or("vertex index overflow")?;
            let idx1 = cursor.checked_add(next).ok_or("vertex index overflow")?;
            let b0 = u32::try_from(idx0).map_err(|_| "vertex index overflow")?;
            let b1 = u32::try_from(idx1).map_err(|_| "vertex index overflow")?;
            let t0 = u32::try_from(idx0.checked_add(n).ok_or("vertex index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let t1 = u32::try_from(idx1.checked_add(n).ok_or("vertex index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            if flip {
                triangles.push([b0, t1, b1]);
                triangles.push([b0, t0, t1]);
            } else {
                triangles.push([b0, b1, t1]);
                triangles.push([b0, t1, t0]);
            }
        }
        cursor = cursor
            .checked_add(ring_len)
            .ok_or("vertex index overflow")?;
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

/// Decodes `IFCREVOLVEDAREASOLID` (full 2π or partial revolution, including hollow profiles).
fn decode_revolved_area_solid(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<RawMesh, &'static str> {
    let profile_id = item.ref_arg(0).ok_or("missing SweptArea reference")?;
    let profile_rec = graph.get(profile_id).ok_or("profile entity not found")?;
    let profile = decode_profile_2d(graph, profile_rec, length_to_mm, angle_to_rad)?;
    let PreparedProfile {
        all_pts: all_2d,
        outer: outer_ring,
        voids: void_rings,
        cap_tris,
    } = prepare_profile_mesh_data(profile)?;

    let position = item
        .ref_arg(1)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);
    let axis_id = item.ref_arg(2).ok_or("missing Axis reference")?;
    let axis_rec = graph.get(axis_id).ok_or("Axis entity not found")?;
    if axis_rec.type_name != "IFCAXIS1PLACEMENT" {
        return Err("expected IFCAXIS1PLACEMENT for Axis");
    }
    let axis_origin = axis_rec
        .ref_arg(0)
        .and_then(|id| cartesian_point_3d(graph, id, length_to_mm))
        .unwrap_or([0.0, 0.0, 0.0]);
    let raw_axis_dir = axis_rec
        .ref_arg(1)
        .and_then(|id| direction_3d(graph, id))
        .unwrap_or([0.0, 0.0, 1.0]);
    let axis_dir = normalize(raw_axis_dir).ok_or("degenerate revolution Axis direction")?;

    let raw_angle = item.number_arg(3).ok_or("missing revolution Angle")?;
    let signed_angle = raw_angle * angle_to_rad;
    if !signed_angle.is_finite() || signed_angle.abs() < MIN_REVOLVE_ANGLE_RAD {
        return Err("revolution Angle must be finite and non-zero");
    }
    let is_full = signed_angle.abs() >= TAU - FULL_REVOLVE_TOL_RAD;
    let total_angle = if is_full {
        if signed_angle >= 0.0 {
            TAU
        } else {
            -TAU
        }
    } else {
        signed_angle
    };
    let steps_f = (total_angle.abs() / TAU * f64::from(CIRCLE_SEGMENTS)).ceil();
    let max_steps = usize::try_from(CIRCLE_SEGMENTS).unwrap_or(32);
    let steps = cadmpeg_core::convert::truncate_f64_to_usize(steps_f)
        .unwrap_or(max_steps)
        .clamp(3, max_steps);
    let ring_count = if is_full {
        steps
    } else {
        steps.checked_add(1).ok_or("ring count overflow")?
    };

    let n = all_2d.len();
    let total_verts = n.checked_mul(ring_count).ok_or("vertex count overflow")?;
    if total_verts > MAX_MESH_VERTICES {
        return Err("vertex count exceeds cap");
    }

    // Generate rotated vertices in local Position frame, then transform to world.
    let mut local_pts: Vec<Vec3> = Vec::with_capacity(total_verts);
    let mut vertices: Vec<FinitePoint3> = Vec::with_capacity(total_verts);
    for s in 0..ring_count {
        let frac = cadmpeg_core::convert::f64_from_i64(i64::try_from(s).unwrap_or(0))
            .unwrap_or(0.0)
            / cadmpeg_core::convert::f64_from_i64(i64::try_from(steps).unwrap_or(1)).unwrap_or(1.0);
        let theta = total_angle * frac;
        let cos_t = theta.cos();
        let sin_t = theta.sin();
        for &[x, y] in &all_2d {
            let p = [x, y, 0.0];
            let r = sub(p, axis_origin);
            let k_dot_r = dot(axis_dir, r);
            let k_cross_r = cross(axis_dir, r);
            let rot = [
                axis_origin[0]
                    + r[0] * cos_t
                    + k_cross_r[0] * sin_t
                    + axis_dir[0] * k_dot_r * (1.0 - cos_t),
                axis_origin[1]
                    + r[1] * cos_t
                    + k_cross_r[1] * sin_t
                    + axis_dir[1] * k_dot_r * (1.0 - cos_t),
                axis_origin[2]
                    + r[2] * cos_t
                    + k_cross_r[2] * sin_t
                    + axis_dir[2] * k_dot_r * (1.0 - cos_t),
            ];
            let wp = position
                .apply_point(Point3::new(rot[0], rot[1], rot[2]))
                .ok_or("non-finite revolved vertex")?;
            local_pts.push(rot);
            vertices.push(wp);
        }
    }

    // Determine sweep direction relative to profile +Z using outer centroid velocity.
    let mut cx = 0.0;
    let mut cy = 0.0;
    for &[x, y] in &outer_ring {
        cx += x;
        cy += y;
    }
    let inv_len = 1.0
        / cadmpeg_core::convert::f64_from_i64(i64::try_from(outer_ring.len()).unwrap_or(1))
            .unwrap_or(1.0);
    let centroid = [cx * inv_len, cy * inv_len, 0.0];
    let vel = cross(axis_dir, sub(centroid, axis_origin));
    let flip = (vel[2] * total_angle) < 0.0;

    let mut triangles = Vec::new();
    // Side walls between consecutive rings.
    let mut ring_lens = vec![outer_ring.len()];
    for v in &void_rings {
        ring_lens.push(v.len());
    }
    let mut cursor = 0usize;
    for ring_len in ring_lens {
        for s in 0..steps {
            let next_s = s
                .checked_add(1)
                .ok_or("ring index overflow")?
                .checked_rem(ring_count)
                .ok_or("empty ring")?;
            let base0 = s.checked_mul(n).ok_or("vertex index overflow")?;
            let base1 = next_s.checked_mul(n).ok_or("vertex index overflow")?;
            for i in 0..ring_len {
                let next_i = i
                    .checked_add(1)
                    .ok_or("vertex index overflow")?
                    .checked_rem(ring_len)
                    .ok_or("empty ring")?;
                let idx0 = cursor.checked_add(i).ok_or("vertex index overflow")?;
                let idx1 = cursor.checked_add(next_i).ok_or("vertex index overflow")?;
                let b0u = base0.checked_add(idx0).ok_or("vertex index overflow")?;
                let b1u = base0.checked_add(idx1).ok_or("vertex index overflow")?;
                let t0u = base1.checked_add(idx0).ok_or("vertex index overflow")?;
                let t1u = base1.checked_add(idx1).ok_or("vertex index overflow")?;
                let deg0 = points_close_3d(local_pts[b0u], local_pts[t0u]);
                let deg1 = points_close_3d(local_pts[b1u], local_pts[t1u]);
                if deg0 && deg1 {
                    continue;
                }
                let b0 = u32::try_from(b0u).map_err(|_| "vertex index overflow")?;
                let b1 = u32::try_from(b1u).map_err(|_| "vertex index overflow")?;
                let t0 = u32::try_from(t0u).map_err(|_| "vertex index overflow")?;
                let t1 = u32::try_from(t1u).map_err(|_| "vertex index overflow")?;
                if deg0 {
                    if flip {
                        triangles.push([b0, t1, b1]);
                    } else {
                        triangles.push([b0, b1, t1]);
                    }
                } else if deg1 {
                    if flip {
                        triangles.push([b0, t0, t1]);
                    } else {
                        triangles.push([b0, t1, t0]);
                    }
                } else if flip {
                    triangles.push([b0, t1, b1]);
                    triangles.push([b0, t0, t1]);
                } else {
                    triangles.push([b0, b1, t1]);
                    triangles.push([b0, t1, t0]);
                }
            }
        }
        cursor = cursor
            .checked_add(ring_len)
            .ok_or("vertex index overflow")?;
    }

    // Partial revolution start/end caps.
    if !is_full {
        let end_base = steps.checked_mul(n).ok_or("vertex index overflow")?;
        for &[a, b, c] in &cap_tris {
            let a0 = u32::try_from(a).map_err(|_| "vertex index overflow")?;
            let b0 = u32::try_from(b).map_err(|_| "vertex index overflow")?;
            let c0 = u32::try_from(c).map_err(|_| "vertex index overflow")?;
            let a1 = u32::try_from(end_base.checked_add(a).ok_or("vertex index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let b1 = u32::try_from(end_base.checked_add(b).ok_or("vertex index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let c1 = u32::try_from(end_base.checked_add(c).ok_or("vertex index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            if flip {
                triangles.push([a0, b0, c0]);
                triangles.push([a1, c1, b1]);
            } else {
                triangles.push([a0, c0, b0]);
                triangles.push([a1, b1, c1]);
            }
        }
    }

    if triangles.is_empty() {
        return Err("revolved solid produced no triangles");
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

/// Decodes `IFCSWEPTDISKSOLID` using rotation-minimizing (Bishop) frames along the directrix.
fn decode_swept_disk_solid(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<RawMesh, &'static str> {
    let dir_id = item.ref_arg(0).ok_or("missing Directrix reference")?;
    let dir_rec = graph.get(dir_id).ok_or("Directrix entity not found")?;
    let raw_path = decode_curve_3d(graph, dir_rec, length_to_mm, angle_to_rad, 0)?;
    let start_param = item.number_arg(3);
    let end_param = item.number_arg(4);
    let path = trim_directrix_3d(&raw_path, &dir_rec.type_name, start_param, end_param)?;
    if path.len() < 2 {
        return Err("swept disk directrix has fewer than 2 distinct points");
    }

    let radius = item.number_arg(1).ok_or("missing Radius")? * length_to_mm;
    if !radius.is_finite() || radius <= 0.0 {
        return Err("swept disk Radius must be finite and positive");
    }
    let inner_radius = match item.number_arg(2) {
        Some(raw) => {
            let r = raw * length_to_mm;
            if !r.is_finite() || r < 0.0 {
                return Err("swept disk InnerRadius must be finite and non-negative");
            }
            if r >= radius {
                return Err("swept disk InnerRadius must be smaller than Radius");
            }
            (r > MIN_INNER_RADIUS_MM).then_some(r)
        }
        None => None,
    };

    // Build parallel-transport (Bishop) frames along the polyline.
    let m = path.len();
    let seg_count = m.checked_sub(1).ok_or("empty directrix")?;
    let mut tangents: Vec<Vec3> = Vec::with_capacity(m);
    for i in 0..m {
        let t = if i == 0 {
            normalize(sub(path[1], path[0]))
        } else if i == seg_count {
            let prev = i.checked_sub(1).ok_or("index overflow")?;
            normalize(sub(path[i], path[prev]))
        } else {
            let prev = i.checked_sub(1).ok_or("index overflow")?;
            let next = i.checked_add(1).ok_or("index overflow")?;
            let t0 = normalize(sub(path[i], path[prev]));
            let t1 = normalize(sub(path[next], path[i]));
            match (t0, t1) {
                (Some(a), Some(b)) => {
                    normalize([a[0] + b[0], a[1] + b[1], a[2] + b[2]]).or(Some(a))
                }
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            }
        }
        .ok_or("degenerate directrix segment")?;
        tangents.push(t);
    }

    let (init_n, _) = orthonormal_xy_from_z(tangents[0], fallback_x_for_z(tangents[0]));
    let mut frames: Vec<(Vec3, Vec3, Vec3)> = Vec::with_capacity(m);
    let mut cur_n = init_n;
    for i in 0..m {
        let t = tangents[i];
        if i > 0 {
            let prev_idx = i.checked_sub(1).ok_or("index overflow")?;
            let prev_t = tangents[prev_idx];
            cur_n = transport_normal(cur_n, prev_t, t);
        }
        let b = normalize(cross(t, cur_n)).ok_or("degenerate swept frame")?;
        frames.push((t, cur_n, b));
    }

    let segs = usize::try_from(CIRCLE_SEGMENTS).unwrap_or(32);
    let rings_per_station = if inner_radius.is_some() {
        2usize
    } else {
        1usize
    };
    let verts_per_station = segs
        .checked_mul(rings_per_station)
        .ok_or("vertex count overflow")?;
    let total_verts = m
        .checked_mul(verts_per_station)
        .and_then(|v| {
            if inner_radius.is_some() {
                Some(v)
            } else {
                v.checked_add(2)
            }
        })
        .ok_or("vertex count overflow")?;
    if total_verts > MAX_MESH_VERTICES {
        return Err("vertex count exceeds cap");
    }

    let mut vertices: Vec<FinitePoint3> = Vec::with_capacity(total_verts);
    for (i, &center) in path.iter().enumerate() {
        let (_, n_ax, b_ax) = frames[i];
        for s in 0..CIRCLE_SEGMENTS {
            let a = TAU * f64::from(s) / f64::from(CIRCLE_SEGMENTS);
            let ca = a.cos();
            let sa = a.sin();
            let p = [
                center[0] + radius * (ca * n_ax[0] + sa * b_ax[0]),
                center[1] + radius * (ca * n_ax[1] + sa * b_ax[1]),
                center[2] + radius * (ca * n_ax[2] + sa * b_ax[2]),
            ];
            vertices.push(to_finite_point(p).ok_or("non-finite swept outer vertex")?);
        }
        if let Some(ir) = inner_radius {
            for s in 0..CIRCLE_SEGMENTS {
                let a = TAU * f64::from(s) / f64::from(CIRCLE_SEGMENTS);
                let ca = a.cos();
                let sa = a.sin();
                let p = [
                    center[0] + ir * (ca * n_ax[0] + sa * b_ax[0]),
                    center[1] + ir * (ca * n_ax[1] + sa * b_ax[1]),
                    center[2] + ir * (ca * n_ax[2] + sa * b_ax[2]),
                ];
                vertices.push(to_finite_point(p).ok_or("non-finite swept inner vertex")?);
            }
        }
    }

    let mut triangles = Vec::new();
    // Outer wall & optional inner wall.
    for i in 0..seg_count {
        let next_i = i.checked_add(1).ok_or("index overflow")?;
        let o0 = i.checked_mul(verts_per_station).ok_or("index overflow")?;
        let o1 = next_i
            .checked_mul(verts_per_station)
            .ok_or("index overflow")?;
        for s in 0..segs {
            let ns = s
                .checked_add(1)
                .ok_or("index overflow")?
                .checked_rem(segs)
                .ok_or("empty ring")?;
            let b0 = u32::try_from(o0.checked_add(s).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let b1 = u32::try_from(o0.checked_add(ns).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let t0 = u32::try_from(o1.checked_add(s).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let t1 = u32::try_from(o1.checked_add(ns).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            triangles.push([b0, b1, t1]);
            triangles.push([b0, t1, t0]);

            if inner_radius.is_some() {
                let ib0 = u32::try_from(
                    o0.checked_add(segs)
                        .and_then(|v| v.checked_add(s))
                        .ok_or("index overflow")?,
                )
                .map_err(|_| "vertex index overflow")?;
                let ib1 = u32::try_from(
                    o0.checked_add(segs)
                        .and_then(|v| v.checked_add(ns))
                        .ok_or("index overflow")?,
                )
                .map_err(|_| "vertex index overflow")?;
                let it0 = u32::try_from(
                    o1.checked_add(segs)
                        .and_then(|v| v.checked_add(s))
                        .ok_or("index overflow")?,
                )
                .map_err(|_| "vertex index overflow")?;
                let it1 = u32::try_from(
                    o1.checked_add(segs)
                        .and_then(|v| v.checked_add(ns))
                        .ok_or("index overflow")?,
                )
                .map_err(|_| "vertex index overflow")?;
                triangles.push([ib0, it1, ib1]);
                triangles.push([ib0, it0, it1]);
            }
        }
    }

    // Start & end caps.
    let end_base = seg_count
        .checked_mul(verts_per_station)
        .ok_or("index overflow")?;
    if inner_radius.is_some() {
        for s in 0..segs {
            let ns = s
                .checked_add(1)
                .ok_or("index overflow")?
                .checked_rem(segs)
                .ok_or("empty ring")?;
            // Start annulus (-T_0)
            let so0 = u32::try_from(s).map_err(|_| "vertex index overflow")?;
            let so1 = u32::try_from(ns).map_err(|_| "vertex index overflow")?;
            let si0 = u32::try_from(segs.checked_add(s).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let si1 = u32::try_from(segs.checked_add(ns).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            triangles.push([so0, si0, si1]);
            triangles.push([so0, si1, so1]);
            // End annulus (+T_{m-1})
            let eo0 = u32::try_from(end_base.checked_add(s).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let eo1 = u32::try_from(end_base.checked_add(ns).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let ei0 = u32::try_from(
                end_base
                    .checked_add(segs)
                    .and_then(|v| v.checked_add(s))
                    .ok_or("index overflow")?,
            )
            .map_err(|_| "vertex index overflow")?;
            let ei1 = u32::try_from(
                end_base
                    .checked_add(segs)
                    .and_then(|v| v.checked_add(ns))
                    .ok_or("index overflow")?,
            )
            .map_err(|_| "vertex index overflow")?;
            triangles.push([eo0, eo1, ei1]);
            triangles.push([eo0, ei1, ei0]);
        }
    } else {
        let start_center = u32::try_from(vertices.len()).map_err(|_| "vertex index overflow")?;
        vertices.push(to_finite_point(path[0]).ok_or("non-finite start cap center")?);
        let end_center = u32::try_from(vertices.len()).map_err(|_| "vertex index overflow")?;
        vertices.push(to_finite_point(path[seg_count]).ok_or("non-finite end cap center")?);
        for s in 0..segs {
            let ns = s
                .checked_add(1)
                .ok_or("index overflow")?
                .checked_rem(segs)
                .ok_or("empty ring")?;
            let s0 = u32::try_from(s).map_err(|_| "vertex index overflow")?;
            let s1 = u32::try_from(ns).map_err(|_| "vertex index overflow")?;
            triangles.push([start_center, s1, s0]);

            let e0 = u32::try_from(end_base.checked_add(s).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let e1 = u32::try_from(end_base.checked_add(ns).ok_or("index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            triangles.push([end_center, e0, e1]);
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

fn transport_normal(n: Vec3, t0: Vec3, t1: Vec3) -> Vec3 {
    let cos_a = dot(t0, t1).clamp(-1.0, 1.0);
    let rot_n = if let Some(axis) = normalize(cross(t0, t1)) {
        let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();
        let k_dot_n = dot(axis, n);
        let k_cross_n = cross(axis, n);
        [
            n[0] * cos_a + k_cross_n[0] * sin_a + axis[0] * k_dot_n * (1.0 - cos_a),
            n[1] * cos_a + k_cross_n[1] * sin_a + axis[1] * k_dot_n * (1.0 - cos_a),
            n[2] * cos_a + k_cross_n[2] * sin_a + axis[2] * k_dot_n * (1.0 - cos_a),
        ]
    } else {
        n
    };
    let proj = dot(rot_n, t1);
    normalize([
        rot_n[0] - proj * t1[0],
        rot_n[1] - proj * t1[1],
        rot_n[2] - proj * t1[2],
    ])
    .unwrap_or_else(|| orthonormal_xy_from_z(t1, fallback_x_for_z(t1)).0)
}

fn points_close_3d(a: Vec3, b: Vec3) -> bool {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz <= COINCIDENT_POINT_SQ_3D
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
        // Fallback triangulation via shared polygon cutter when normal is degenerate.
        let ring: Vec<cadmpeg_ir::math::Point3> = outer_pts
            .iter()
            .map(|&p| cadmpeg_ir::math::Point3::new(p[0], p[1], p[2]))
            .collect();
        let mut local: Vec<[usize; 3]> = Vec::new();
        // Keeps the fallback fan triangles appended by `polygon` when a ring self-intersects.
        if !cadmpeg_tessellate::polygon(&ring, cadmpeg_tessellate::POLYGON_EAR_LIMIT, &mut local) {
            // Fan triangles already appended to `local`.
        }
        for [a, b, c] in local {
            let i0 = u32::try_from(outer_clean[a]).map_err(|_| "vertex index overflow")?;
            let i1 = u32::try_from(outer_clean[b]).map_err(|_| "vertex index overflow")?;
            let i2 = u32::try_from(outer_clean[c]).map_err(|_| "vertex index overflow")?;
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

/// Decodes `IFCFIXEDREFERENCESWEPTAREASOLID` (profile oriented by `FixedReference`
/// orthogonalized against the directrix tangent).
fn decode_fixed_reference_swept_area_solid(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<RawMesh, &'static str> {
    let profile_id = item.ref_arg(0).ok_or("missing SweptArea reference")?;
    let profile_rec = graph.get(profile_id).ok_or("profile entity not found")?;
    let profile = decode_profile_2d(graph, profile_rec, length_to_mm, angle_to_rad)?;
    let position = item
        .ref_arg(1)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);
    let dir_id = item.ref_arg(2).ok_or("missing Directrix reference")?;
    let dir_rec = graph.get(dir_id).ok_or("Directrix entity not found")?;
    let raw_path = decode_curve_3d(graph, dir_rec, length_to_mm, angle_to_rad, 0)?;
    let path = trim_directrix_3d(
        &raw_path,
        &dir_rec.type_name,
        item.number_arg(3),
        item.number_arg(4),
    )?;
    if path.len() < 2 {
        return Err("directrix has fewer than 2 distinct points");
    }
    let fixed_id = item.ref_arg(5).ok_or("missing FixedReference direction")?;
    let raw_ref = direction_3d(graph, fixed_id).ok_or("invalid FixedReference direction")?;
    let fixed_ref = normalize(raw_ref).ok_or("degenerate FixedReference direction")?;

    let tangents = compute_path_tangents(&path)?;
    let mut frames = Vec::with_capacity(path.len());
    let mut prev_x: Option<Vec3> = None;
    for (i, &t) in tangents.iter().enumerate() {
        let proj = dot(fixed_ref, t);
        let cand_x = [
            fixed_ref[0] - proj * t[0],
            fixed_ref[1] - proj * t[1],
            fixed_ref[2] - proj * t[2],
        ];
        let x_ax = normalize(cand_x)
            .or_else(|| {
                prev_x.and_then(|px| {
                    let prev_t = i.checked_sub(1).map_or(t, |idx| tangents[idx]);
                    let tr = transport_normal(px, prev_t, t);
                    normalize(tr)
                })
            })
            .unwrap_or_else(|| orthonormal_xy_from_z(t, fallback_x_for_z(t)).0);
        let y_ax = normalize(cross(t, x_ax)).ok_or("degenerate fixed-reference frame")?;
        prev_x = Some(x_ax);
        frames.push((x_ax, y_ax));
    }

    sweep_profile_along_frames(profile, position, &path, &frames)
}

/// Decodes `IFCSURFACECURVESWEPTAREASOLID` (profile local Y oriented along
/// `ReferenceSurface` normal, local Z along directrix tangent, local X = Y × Z).
fn decode_surface_curve_swept_area_solid(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> SolidOutcome {
    let Some(profile_id) = item.ref_arg(0) else {
        return SolidOutcome::Invalid("missing SweptArea reference");
    };
    let Some(profile_rec) = graph.get(profile_id) else {
        return SolidOutcome::Invalid("profile entity not found");
    };
    let profile = match decode_profile_2d(graph, profile_rec, length_to_mm, angle_to_rad) {
        Ok(p) => p,
        Err(e) => return SolidOutcome::Invalid(e),
    };
    let position = item
        .ref_arg(1)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);
    let Some(dir_id) = item.ref_arg(2) else {
        return SolidOutcome::Invalid("missing Directrix reference");
    };
    let Some(dir_rec) = graph.get(dir_id) else {
        return SolidOutcome::Invalid("Directrix entity not found");
    };
    let raw_path = match decode_curve_3d(graph, dir_rec, length_to_mm, angle_to_rad, 0) {
        Ok(p) => p,
        Err(e) => return SolidOutcome::Invalid(e),
    };
    let path = match trim_directrix_3d(
        &raw_path,
        &dir_rec.type_name,
        item.number_arg(3),
        item.number_arg(4),
    ) {
        Ok(p) => p,
        Err(e) => return SolidOutcome::Invalid(e),
    };
    if path.len() < 2 {
        return SolidOutcome::Invalid("directrix has fewer than 2 distinct points");
    }
    let Some(surf_id) = item.ref_arg(5) else {
        return SolidOutcome::Invalid("missing ReferenceSurface reference");
    };
    let Some(surf_rec) = graph.get(surf_id) else {
        return SolidOutcome::Invalid("ReferenceSurface entity not found");
    };
    let surface = match decode_surface_geometry(graph, surf_rec, length_to_mm, angle_to_rad) {
        Ok(s) => s,
        Err(crate::brep::StageErr::Unsupported(_)) => {
            return SolidOutcome::Unsupported("unsupported ReferenceSurface type");
        }
        Err(crate::brep::StageErr::Invalid(_)) => {
            return SolidOutcome::Invalid("invalid ReferenceSurface geometry");
        }
    };

    let tangents = match compute_path_tangents(&path) {
        Ok(t) => t,
        Err(e) => return SolidOutcome::Invalid(e),
    };
    let mut frames = Vec::with_capacity(path.len());
    let mut prev_y: Option<Vec3> = None;
    for (i, (&pt, &t)) in path.iter().zip(tangents.iter()).enumerate() {
        let surf_n = reference_surface_normal(&surface, pt);
        let y_ax = surf_n
            .and_then(|n| {
                let proj = dot(n, t);
                normalize([n[0] - proj * t[0], n[1] - proj * t[1], n[2] - proj * t[2]])
            })
            .or_else(|| {
                prev_y.and_then(|py| {
                    let prev_t = i.checked_sub(1).map_or(t, |idx| tangents[idx]);
                    normalize(transport_normal(py, prev_t, t))
                })
            })
            .unwrap_or_else(|| orthonormal_xy_from_z(t, fallback_x_for_z(t)).1);
        let Some(x_ax) = normalize(cross(y_ax, t)) else {
            return SolidOutcome::Invalid("degenerate surface-curve frame");
        };
        prev_y = Some(y_ax);
        frames.push((x_ax, y_ax));
    }

    match sweep_profile_along_frames(profile, position, &path, &frames) {
        Ok(m) => SolidOutcome::Mesh(m),
        Err(e) => SolidOutcome::Invalid(e),
    }
}

fn compute_path_tangents(path: &[Vec3]) -> Result<Vec<Vec3>, &'static str> {
    let m = path.len();
    let seg_count = m.checked_sub(1).ok_or("empty directrix")?;
    let mut tangents = Vec::with_capacity(m);
    for i in 0..m {
        let t = if i == 0 {
            normalize(sub(path[1], path[0]))
        } else if i == seg_count {
            let prev = i.checked_sub(1).ok_or("index overflow")?;
            normalize(sub(path[i], path[prev]))
        } else {
            let prev = i.checked_sub(1).ok_or("index overflow")?;
            let next = i.checked_add(1).ok_or("index overflow")?;
            let t0 = normalize(sub(path[i], path[prev]));
            let t1 = normalize(sub(path[next], path[i]));
            match (t0, t1) {
                (Some(a), Some(b)) => {
                    normalize([a[0] + b[0], a[1] + b[1], a[2] + b[2]]).or(Some(a))
                }
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            }
        }
        .ok_or("degenerate directrix segment")?;
        tangents.push(t);
    }
    Ok(tangents)
}

fn sweep_profile_along_frames(
    profile: Profile2D,
    position: Transform,
    path: &[Vec3],
    frames: &[(Vec3, Vec3)],
) -> Result<RawMesh, &'static str> {
    let PreparedProfile {
        all_pts: all_2d,
        outer: outer_ring,
        voids: void_rings,
        cap_tris,
    } = prepare_profile_mesh_data(profile)?;
    let n = all_2d.len();
    let is_closed = path.len() >= 3
        && path
            .first()
            .zip(path.last())
            .is_some_and(|(&a, &b)| points_close_3d(a, b));
    let station_count = if is_closed {
        path.len().checked_sub(1).ok_or("empty closed path")?
    } else {
        path.len()
    };
    let seg_count = if is_closed {
        station_count
    } else {
        station_count.checked_sub(1).ok_or("empty path")?
    };
    let total_verts = n
        .checked_mul(station_count)
        .ok_or("vertex count overflow")?;
    if total_verts > MAX_MESH_VERTICES {
        return Err("vertex count exceeds cap");
    }

    let mut vertices = Vec::with_capacity(total_verts);
    for s in 0..station_count {
        let center = path[s];
        let (x_ax, y_ax) = frames[s];
        for &[px, py] in &all_2d {
            let local = Point3::new(
                center[0] + px * x_ax[0] + py * y_ax[0],
                center[1] + px * x_ax[1] + py * y_ax[1],
                center[2] + px * x_ax[2] + py * y_ax[2],
            );
            let wp = position
                .apply_point(local)
                .ok_or("non-finite swept vertex")?;
            vertices.push(wp);
        }
    }

    let mut triangles = Vec::new();
    let mut ring_lens = vec![outer_ring.len()];
    for v in &void_rings {
        ring_lens.push(v.len());
    }
    let mut cursor = 0usize;
    for ring_len in ring_lens {
        for s in 0..seg_count {
            let next_s = s
                .checked_add(1)
                .ok_or("station index overflow")?
                .checked_rem(station_count)
                .ok_or("empty station list")?;
            let base0 = s.checked_mul(n).ok_or("vertex index overflow")?;
            let base1 = next_s.checked_mul(n).ok_or("vertex index overflow")?;
            for i in 0..ring_len {
                let next_i = i
                    .checked_add(1)
                    .ok_or("vertex index overflow")?
                    .checked_rem(ring_len)
                    .ok_or("empty ring")?;
                let idx0 = cursor.checked_add(i).ok_or("vertex index overflow")?;
                let idx1 = cursor.checked_add(next_i).ok_or("vertex index overflow")?;
                let b0 = u32::try_from(base0.checked_add(idx0).ok_or("vertex index overflow")?)
                    .map_err(|_| "vertex index overflow")?;
                let b1 = u32::try_from(base0.checked_add(idx1).ok_or("vertex index overflow")?)
                    .map_err(|_| "vertex index overflow")?;
                let t0 = u32::try_from(base1.checked_add(idx0).ok_or("vertex index overflow")?)
                    .map_err(|_| "vertex index overflow")?;
                let t1 = u32::try_from(base1.checked_add(idx1).ok_or("vertex index overflow")?)
                    .map_err(|_| "vertex index overflow")?;
                triangles.push([b0, b1, t1]);
                triangles.push([b0, t1, t0]);
            }
        }
        cursor = cursor
            .checked_add(ring_len)
            .ok_or("vertex index overflow")?;
    }

    if !is_closed {
        let end_base = seg_count.checked_mul(n).ok_or("vertex index overflow")?;
        for &[a, b, c] in &cap_tris {
            let a0 = u32::try_from(a).map_err(|_| "vertex index overflow")?;
            let b0 = u32::try_from(b).map_err(|_| "vertex index overflow")?;
            let c0 = u32::try_from(c).map_err(|_| "vertex index overflow")?;
            let a1 = u32::try_from(end_base.checked_add(a).ok_or("vertex index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let b1 = u32::try_from(end_base.checked_add(b).ok_or("vertex index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            let c1 = u32::try_from(end_base.checked_add(c).ok_or("vertex index overflow")?)
                .map_err(|_| "vertex index overflow")?;
            triangles.push([a0, c0, b0]);
            triangles.push([a1, b1, c1]);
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
