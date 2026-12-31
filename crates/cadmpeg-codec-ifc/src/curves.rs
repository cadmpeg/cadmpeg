// SPDX-License-Identifier: Apache-2.0
//! ISO 16739-1 2D/3D curve sampling and parametric profile decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::on_circle;
use std::f64::consts::TAU;

use crate::geom_math::{
    axis2_placement_2d, axis2_placement_3d, bridge_holes_2d, cartesian_point_2d,
    cartesian_point_3d, cross, cross_2d, direction_3d, dot, ear_clip_2d, normalize,
    one_based_usize, points_close_2d, read_point_list_2d, read_point_list_3d, scale,
    signed_area_2d, strip_closing_duplicate_2d, sub, Vec2, Vec3, CIRCLE_SEGMENTS,
};
use crate::parse::{EntityGraph, EntityRecord, IfcValue};

// resource-cap: MAX_CURVE_DEPTH = 1
const MAX_CURVE_DEPTH: usize = 16;

const FILLET_SEGMENTS_PER_CORNER: u32 = 4;
const ARC_COLLINEAR_TOL: f64 = 1e-12;
const COINCIDENT_POINT_SQ_3D: f64 = 1e-18;
const TRIM_ANGLE_FULL_TOL: f64 = 1e-9;
const MIN_SEG_LEN_TOL: f64 = 1e-12;
const MIN_FILLET_RADIUS_TOL: f64 = 1e-9;

/// Decoded 2D profile consisting of an outer loop and zero or more inner void loops.
#[derive(Debug, Clone)]
pub(crate) struct Profile2D {
    pub(crate) outer: Vec<Vec2>,
    pub(crate) voids: Vec<Vec<Vec2>>,
}

/// Normalized and cap-triangulated 2D profile ready for extrusion/revolution sweeps.
pub(crate) struct PreparedProfile {
    pub(crate) all_pts: Vec<Vec2>,
    pub(crate) outer: Vec<Vec2>,
    pub(crate) voids: Vec<Vec<Vec2>>,
    pub(crate) cap_tris: Vec<[usize; 3]>,
}

/// Normalizes a `Profile2D` so outer loop is CCW and all voids are CW.
pub(crate) fn prepare_profile_mesh_data(
    mut profile: Profile2D,
) -> Result<PreparedProfile, &'static str> {
    if profile.outer.len() < 3 {
        return Err("profile has fewer than 3 vertices");
    }
    if signed_area_2d(&profile.outer) < 0.0 {
        profile.outer.reverse();
    }
    let mut voids = Vec::new();
    for mut v in profile.voids {
        if v.len() < 3 {
            continue;
        }
        if signed_area_2d(&v) > 0.0 {
            v.reverse();
        }
        voids.push(v);
    }

    let mut all_pts: Vec<Vec2> = profile.outer.clone();
    let outer_ids: Vec<usize> = (0..profile.outer.len()).collect();
    let mut holes_for_bridge: Vec<(Vec<Vec2>, Vec<usize>)> = Vec::with_capacity(voids.len());
    for v in &voids {
        let base = all_pts.len();
        let mut h_ids = Vec::with_capacity(v.len());
        for (i, &p) in v.iter().enumerate() {
            all_pts.push(p);
            h_ids.push(base.checked_add(i).ok_or("vertex index overflow")?);
        }
        holes_for_bridge.push((v.clone(), h_ids));
    }

    let (merged_2d, merged_ids) = if holes_for_bridge.is_empty() {
        (profile.outer.clone(), outer_ids)
    } else {
        bridge_holes_2d(profile.outer.clone(), outer_ids, holes_for_bridge)
    };
    let raw_cap = ear_clip_2d(&merged_2d);
    if raw_cap.is_empty() {
        return Err("profile triangulation produced no triangles");
    }
    let cap_tris = raw_cap
        .into_iter()
        .map(|[a, b, c]| [merged_ids[a], merged_ids[b], merged_ids[c]])
        .collect();
    Ok(PreparedProfile {
        all_pts,
        outer: profile.outer,
        voids,
        cap_tris,
    })
}

/// Decodes any supported ISO 16739-1 2D profile entity into outer and void loops.
pub(crate) fn decode_profile_2d(
    graph: &EntityGraph,
    profile: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<Profile2D, &'static str> {
    match profile.type_name.as_str() {
        "IFCRECTANGLEPROFILEDEF" => {
            let x_dim = profile.number_arg(3).ok_or("missing XDim")? * length_to_mm;
            let y_dim = profile.number_arg(4).ok_or("missing YDim")? * length_to_mm;
            if !x_dim.is_finite() || !y_dim.is_finite() || x_dim <= 0.0 || y_dim <= 0.0 {
                return Err("rectangle dimensions must be finite and positive");
            }
            let outer = rounded_rect_2d(x_dim, y_dim, 0.0);
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &outer),
                voids: Vec::new(),
            })
        }
        "IFCRECTANGLEHOLLOWPROFILEDEF" => {
            let x_dim = profile.number_arg(3).ok_or("missing XDim")? * length_to_mm;
            let y_dim = profile.number_arg(4).ok_or("missing YDim")? * length_to_mm;
            let wall = profile.number_arg(5).ok_or("missing WallThickness")? * length_to_mm;
            if !x_dim.is_finite()
                || !y_dim.is_finite()
                || !wall.is_finite()
                || x_dim <= 0.0
                || y_dim <= 0.0
                || wall <= 0.0
            {
                return Err("rectangle hollow dimensions must be finite and positive");
            }
            let inner_x = x_dim - 2.0 * wall;
            let inner_y = y_dim - 2.0 * wall;
            if inner_x <= 0.0 || inner_y <= 0.0 {
                return Err("rectangle hollow WallThickness exceeds half dimension");
            }
            let inner_r = profile
                .number_arg(6)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map_or(0.0, |v| v * length_to_mm);
            let outer_r = profile
                .number_arg(7)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map_or(0.0, |v| v * length_to_mm);
            let outer = rounded_rect_2d(x_dim, y_dim, outer_r);
            let inner = rounded_rect_2d(inner_x, inner_y, inner_r);
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &outer),
                voids: vec![apply_profile_position_2d(
                    graph,
                    profile.ref_arg(2),
                    length_to_mm,
                    &inner,
                )],
            })
        }
        "IFCCIRCLEPROFILEDEF" => {
            let radius = profile.number_arg(3).ok_or("missing Radius")? * length_to_mm;
            if !radius.is_finite() || radius <= 0.0 {
                return Err("circle radius must be finite and positive");
            }
            let pts = sample_ellipse_2d(radius, radius);
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &pts),
                voids: Vec::new(),
            })
        }
        "IFCCIRCLEHOLLOWPROFILEDEF" => {
            let radius = profile.number_arg(3).ok_or("missing Radius")? * length_to_mm;
            if !radius.is_finite() || radius <= 0.0 {
                return Err("circle radius must be finite and positive");
            }
            let outer = sample_ellipse_2d(radius, radius);
            let mut voids = Vec::new();
            if let Some(raw_wall) = profile.number_arg(4) {
                let wall = raw_wall * length_to_mm;
                if wall.is_finite() && wall > 0.0 {
                    let inner_r = radius - wall;
                    if inner_r > 0.0 {
                        let inner = sample_ellipse_2d(inner_r, inner_r);
                        voids.push(apply_profile_position_2d(
                            graph,
                            profile.ref_arg(2),
                            length_to_mm,
                            &inner,
                        ));
                    }
                }
            }
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &outer),
                voids,
            })
        }
        "IFCELLIPSEPROFILEDEF" => {
            let rx = profile.number_arg(3).ok_or("missing SemiAxis1")? * length_to_mm;
            let ry = profile.number_arg(4).ok_or("missing SemiAxis2")? * length_to_mm;
            if !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
                return Err("ellipse semi-axes must be finite and positive");
            }
            let pts = sample_ellipse_2d(rx, ry);
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &pts),
                voids: Vec::new(),
            })
        }
        "IFCISHAPEPROFILEDEF" => {
            let w = profile.number_arg(3).ok_or("missing OverallWidth")? * length_to_mm;
            let d = profile.number_arg(4).ok_or("missing OverallDepth")? * length_to_mm;
            let tw = profile.number_arg(5).ok_or("missing WebThickness")? * length_to_mm;
            let tf = profile.number_arg(6).ok_or("missing FlangeThickness")? * length_to_mm;
            if !w.is_finite()
                || !d.is_finite()
                || !tw.is_finite()
                || !tf.is_finite()
                || w <= 0.0
                || d <= 0.0
                || tw <= 0.0
                || tf <= 0.0
                || tw >= w
                || 2.0 * tf >= d
            {
                return Err("invalid I-shape profile dimensions");
            }
            let hw = w * 0.5;
            let hd = d * 0.5;
            let htw = tw * 0.5;
            let pts = [
                [-hw, -hd],
                [hw, -hd],
                [hw, -hd + tf],
                [htw, -hd + tf],
                [htw, hd - tf],
                [hw, hd - tf],
                [hw, hd],
                [-hw, hd],
                [-hw, hd - tf],
                [-htw, hd - tf],
                [-htw, -hd + tf],
                [-hw, -hd + tf],
            ];
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &pts),
                voids: Vec::new(),
            })
        }
        "IFCLSHAPEPROFILEDEF" => {
            let d = profile.number_arg(3).ok_or("missing Depth")? * length_to_mm;
            let w = profile.number_arg(4).map_or(d, |raw| raw * length_to_mm);
            let t = profile.number_arg(5).ok_or("missing Thickness")? * length_to_mm;
            if !w.is_finite()
                || !d.is_finite()
                || !t.is_finite()
                || w <= 0.0
                || d <= 0.0
                || t <= 0.0
                || t >= w
                || t >= d
            {
                return Err("invalid L-shape profile dimensions");
            }
            let hw = w * 0.5;
            let hd = d * 0.5;
            let pts = [
                [-hw, -hd],
                [hw, -hd],
                [hw, -hd + t],
                [-hw + t, -hd + t],
                [-hw + t, hd],
                [-hw, hd],
            ];
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &pts),
                voids: Vec::new(),
            })
        }
        "IFCTSHAPEPROFILEDEF" => {
            let d = profile.number_arg(3).ok_or("missing Depth")? * length_to_mm;
            let fw = profile.number_arg(4).ok_or("missing FlangeWidth")? * length_to_mm;
            let tw = profile.number_arg(5).ok_or("missing WebThickness")? * length_to_mm;
            let tf = profile.number_arg(6).ok_or("missing FlangeThickness")? * length_to_mm;
            if !d.is_finite()
                || !fw.is_finite()
                || !tw.is_finite()
                || !tf.is_finite()
                || d <= 0.0
                || fw <= 0.0
                || tw <= 0.0
                || tf <= 0.0
                || tw >= fw
                || tf >= d
            {
                return Err("invalid T-shape profile dimensions");
            }
            let hw = fw * 0.5;
            let hd = d * 0.5;
            let htw = tw * 0.5;
            let pts = [
                [-htw, -hd],
                [htw, -hd],
                [htw, hd - tf],
                [hw, hd - tf],
                [hw, hd],
                [-hw, hd],
                [-hw, hd - tf],
                [-htw, hd - tf],
            ];
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &pts),
                voids: Vec::new(),
            })
        }
        "IFCUSHAPEPROFILEDEF" => {
            let d = profile.number_arg(3).ok_or("missing Depth")? * length_to_mm;
            let fw = profile.number_arg(4).ok_or("missing FlangeWidth")? * length_to_mm;
            let tw = profile.number_arg(5).ok_or("missing WebThickness")? * length_to_mm;
            let tf = profile.number_arg(6).ok_or("missing FlangeThickness")? * length_to_mm;
            if !d.is_finite()
                || !fw.is_finite()
                || !tw.is_finite()
                || !tf.is_finite()
                || d <= 0.0
                || fw <= 0.0
                || tw <= 0.0
                || tf <= 0.0
                || tw >= fw
                || 2.0 * tf >= d
            {
                return Err("invalid U-shape profile dimensions");
            }
            let hw = fw * 0.5;
            let hd = d * 0.5;
            let pts = [
                [-hw, -hd],
                [hw, -hd],
                [hw, -hd + tf],
                [-hw + tw, -hd + tf],
                [-hw + tw, hd - tf],
                [hw, hd - tf],
                [hw, hd],
                [-hw, hd],
            ];
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &pts),
                voids: Vec::new(),
            })
        }
        "IFCCSHAPEPROFILEDEF" => {
            let d = profile.number_arg(3).ok_or("missing Depth")? * length_to_mm;
            let w = profile.number_arg(4).ok_or("missing Width")? * length_to_mm;
            let t = profile.number_arg(5).ok_or("missing WallThickness")? * length_to_mm;
            let g = profile.number_arg(6).map_or(0.0, |raw| raw * length_to_mm);
            if !d.is_finite()
                || !w.is_finite()
                || !t.is_finite()
                || !g.is_finite()
                || d <= 0.0
                || w <= 0.0
                || t <= 0.0
                || 2.0 * t >= w
                || 2.0 * t >= d
                || 2.0 * g >= d
            {
                return Err("invalid C-shape profile dimensions");
            }
            let hw = w * 0.5;
            let hd = d * 0.5;
            let pts: Vec<Vec2> = if g > t {
                vec![
                    [-hw, -hd],
                    [hw, -hd],
                    [hw, -hd + g],
                    [hw - t, -hd + g],
                    [hw - t, -hd + t],
                    [-hw + t, -hd + t],
                    [-hw + t, hd - t],
                    [hw - t, hd - t],
                    [hw - t, hd - g],
                    [hw, hd - g],
                    [hw, hd],
                    [-hw, hd],
                ]
            } else {
                vec![
                    [-hw, -hd],
                    [hw, -hd],
                    [hw, -hd + t],
                    [-hw + t, -hd + t],
                    [-hw + t, hd - t],
                    [hw, hd - t],
                    [hw, hd],
                    [-hw, hd],
                ]
            };
            Ok(Profile2D {
                outer: apply_profile_position_2d(graph, profile.ref_arg(2), length_to_mm, &pts),
                voids: Vec::new(),
            })
        }
        "IFCARBITRARYCLOSEDPROFILEDEF" | "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
            let curve_id = profile.ref_arg(2).ok_or("missing OuterCurve reference")?;
            let curve = graph.get(curve_id).ok_or("OuterCurve entity not found")?;
            let mut outer = decode_curve_2d(graph, curve, length_to_mm, angle_to_rad, 0)?;
            strip_closing_duplicate_2d(&mut outer);
            let mut voids = Vec::new();
            if profile.type_name == "IFCARBITRARYPROFILEDEFWITHVOIDS" {
                if let Some(inner_refs) = profile.list_arg(3) {
                    for inner_ref in inner_refs {
                        let Some(inner_id) = inner_ref.as_ref_id() else {
                            continue;
                        };
                        let Some(inner_curve) = graph.get(inner_id) else {
                            continue;
                        };
                        let mut loop_pts =
                            decode_curve_2d(graph, inner_curve, length_to_mm, angle_to_rad, 0)?;
                        strip_closing_duplicate_2d(&mut loop_pts);
                        if loop_pts.len() >= 3 {
                            voids.push(loop_pts);
                        }
                    }
                }
            }
            Ok(Profile2D { outer, voids })
        }
        _ => Err("unsupported extrusion profile type"),
    }
}

/// Samples a supported 2D curve into a polyline.
pub(crate) fn decode_curve_2d(
    graph: &EntityGraph,
    curve: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
    depth: usize,
) -> Result<Vec<Vec2>, &'static str> {
    if depth >= MAX_CURVE_DEPTH {
        return Err("curve nesting exceeded depth limit");
    }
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
                push_unique_2d(&mut pts, pt);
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
                    let Some(idx_list) = inner.as_list() else {
                        return Err("malformed IFCINDEXEDPOLYCURVE segment index list");
                    };
                    match name {
                        "IFCLINEINDEX" => {
                            for idx_val in idx_list {
                                let idx = one_based_usize(idx_val, list_pts.len())?;
                                push_unique_2d(&mut pts, list_pts[idx]);
                            }
                        }
                        "IFCARCINDEX" => {
                            if idx_list.len() != 3 {
                                return Err("IFCARCINDEX must contain exactly 3 indices");
                            }
                            let i1 = one_based_usize(&idx_list[0], list_pts.len())?;
                            let i2 = one_based_usize(&idx_list[1], list_pts.len())?;
                            let i3 = one_based_usize(&idx_list[2], list_pts.len())?;
                            for p in sample_arc_3pt_2d(list_pts[i1], list_pts[i2], list_pts[i3]) {
                                push_unique_2d(&mut pts, p);
                            }
                        }
                        _ => return Err("unsupported IFCINDEXEDPOLYCURVE segment type"),
                    }
                }
                Ok(pts)
            } else {
                Ok(list_pts)
            }
        }
        "IFCCOMPOSITECURVE" => {
            let segs = curve
                .list_arg(0)
                .ok_or("IFCCOMPOSITECURVE missing Segments")?;
            let next_depth = depth
                .checked_add(1)
                .ok_or("curve nesting exceeded depth limit")?;
            let mut pts = Vec::new();
            for seg_ref in segs {
                let seg_id = seg_ref
                    .as_ref_id()
                    .ok_or("IFCCOMPOSITECURVE segment is not a reference")?;
                let seg_rec = graph
                    .get(seg_id)
                    .ok_or("IFCCOMPOSITECURVESEGMENT not found")?;
                if seg_rec.type_name != "IFCCOMPOSITECURVESEGMENT" {
                    return Err("expected IFCCOMPOSITECURVESEGMENT");
                }
                let same_sense = seg_rec.bool_arg(1).unwrap_or(true);
                let parent_id = seg_rec
                    .ref_arg(2)
                    .ok_or("IFCCOMPOSITECURVESEGMENT missing ParentCurve")?;
                let parent = graph.get(parent_id).ok_or("ParentCurve not found")?;
                let mut seg_pts =
                    decode_curve_2d(graph, parent, length_to_mm, angle_to_rad, next_depth)?;
                if !same_sense {
                    seg_pts.reverse();
                }
                for p in seg_pts {
                    push_unique_2d(&mut pts, p);
                }
            }
            Ok(pts)
        }
        "IFCTRIMMEDCURVE" => decode_trimmed_curve_2d(graph, curve, length_to_mm, angle_to_rad),
        "IFCCIRCLE" => {
            let radius = curve.number_arg(1).ok_or("IFCCIRCLE missing Radius")? * length_to_mm;
            if !radius.is_finite() || radius <= 0.0 {
                return Err("IFCCIRCLE radius must be finite and positive");
            }
            let local = sample_ellipse_2d(radius, radius);
            Ok(apply_profile_position_2d(
                graph,
                curve.ref_arg(0),
                length_to_mm,
                &local,
            ))
        }
        "IFCELLIPSE" => {
            let rx = curve.number_arg(1).ok_or("IFCELLIPSE missing SemiAxis1")? * length_to_mm;
            let ry = curve.number_arg(2).ok_or("IFCELLIPSE missing SemiAxis2")? * length_to_mm;
            if !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
                return Err("IFCELLIPSE semi-axes must be finite and positive");
            }
            let local = sample_ellipse_2d(rx, ry);
            Ok(apply_profile_position_2d(
                graph,
                curve.ref_arg(0),
                length_to_mm,
                &local,
            ))
        }
        _ => Err("unsupported 2D curve type"),
    }
}

/// Samples a supported 3D curve into a polyline (used for `IFCSWEPTDISKSOLID`).
pub(crate) fn decode_curve_3d(
    graph: &EntityGraph,
    curve: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
    depth: usize,
) -> Result<Vec<Vec3>, &'static str> {
    if depth >= MAX_CURVE_DEPTH {
        return Err("curve nesting exceeded depth limit");
    }
    match curve.type_name.as_str() {
        "IFCPOLYLINE" => {
            let refs = curve.list_arg(0).ok_or("IFCPOLYLINE missing Points")?;
            let mut pts = Vec::with_capacity(refs.len());
            for r in refs {
                let id = r
                    .as_ref_id()
                    .ok_or("IFCPOLYLINE point is not a reference")?;
                let pt = cartesian_point_3d(graph, id, length_to_mm)
                    .ok_or("IFCPOLYLINE references invalid point")?;
                push_unique_3d(&mut pts, pt);
            }
            Ok(pts)
        }
        "IFCINDEXEDPOLYCURVE" => {
            let list_id = curve
                .ref_arg(0)
                .ok_or("IFCINDEXEDPOLYCURVE missing Points reference")?;
            let list_rec = graph.get(list_id).ok_or("point list entity not found")?;
            let list_pts: Vec<Vec3> = if list_rec.type_name == "IFCCARTESIANPOINTLIST2D" {
                read_point_list_2d(graph, list_id, length_to_mm)?
                    .into_iter()
                    .map(|[x, y]| [x, y, 0.0])
                    .collect()
            } else {
                read_point_list_3d(graph, list_id, length_to_mm)?
            };
            if let Some(segments) = curve.list_arg(1) {
                let mut pts = Vec::new();
                for seg in segments {
                    let (name, inner) = seg.unwrap_typed();
                    let Some(idx_list) = inner.as_list() else {
                        return Err("malformed IFCINDEXEDPOLYCURVE segment index list");
                    };
                    match name {
                        "IFCLINEINDEX" => {
                            for idx_val in idx_list {
                                let idx = one_based_usize(idx_val, list_pts.len())?;
                                push_unique_3d(&mut pts, list_pts[idx]);
                            }
                        }
                        "IFCARCINDEX" => {
                            if idx_list.len() != 3 {
                                return Err("IFCARCINDEX must contain exactly 3 indices");
                            }
                            let i1 = one_based_usize(&idx_list[0], list_pts.len())?;
                            let i2 = one_based_usize(&idx_list[1], list_pts.len())?;
                            let i3 = one_based_usize(&idx_list[2], list_pts.len())?;
                            for p in sample_arc_3pt_3d(list_pts[i1], list_pts[i2], list_pts[i3]) {
                                push_unique_3d(&mut pts, p);
                            }
                        }
                        _ => return Err("unsupported IFCINDEXEDPOLYCURVE segment type"),
                    }
                }
                Ok(pts)
            } else {
                Ok(list_pts)
            }
        }
        "IFCCOMPOSITECURVE" => {
            let segs = curve
                .list_arg(0)
                .ok_or("IFCCOMPOSITECURVE missing Segments")?;
            let next_depth = depth
                .checked_add(1)
                .ok_or("curve nesting exceeded depth limit")?;
            let mut pts = Vec::new();
            for seg_ref in segs {
                let seg_id = seg_ref
                    .as_ref_id()
                    .ok_or("IFCCOMPOSITECURVE segment is not a reference")?;
                let seg_rec = graph
                    .get(seg_id)
                    .ok_or("IFCCOMPOSITECURVESEGMENT not found")?;
                if seg_rec.type_name != "IFCCOMPOSITECURVESEGMENT" {
                    return Err("expected IFCCOMPOSITECURVESEGMENT");
                }
                let same_sense = seg_rec.bool_arg(1).unwrap_or(true);
                let parent_id = seg_rec
                    .ref_arg(2)
                    .ok_or("IFCCOMPOSITECURVESEGMENT missing ParentCurve")?;
                let parent = graph.get(parent_id).ok_or("ParentCurve not found")?;
                let mut seg_pts =
                    decode_curve_3d(graph, parent, length_to_mm, angle_to_rad, next_depth)?;
                if !same_sense {
                    seg_pts.reverse();
                }
                for p in seg_pts {
                    push_unique_3d(&mut pts, p);
                }
            }
            Ok(pts)
        }
        "IFCTRIMMEDCURVE" => decode_trimmed_curve_3d(graph, curve, length_to_mm, angle_to_rad),
        "IFCCIRCLE" => {
            let radius = curve.number_arg(1).ok_or("IFCCIRCLE missing Radius")? * length_to_mm;
            if !radius.is_finite() || radius <= 0.0 {
                return Err("IFCCIRCLE radius must be finite and positive");
            }
            let local = sample_ellipse_2d(radius, radius);
            let mut pts = lift_curve_with_placement(graph, curve.ref_arg(0), length_to_mm, &local);
            if let Some(&first) = pts.first() {
                pts.push(first);
            }
            Ok(pts)
        }
        "IFCELLIPSE" => {
            let rx = curve.number_arg(1).ok_or("IFCELLIPSE missing SemiAxis1")? * length_to_mm;
            let ry = curve.number_arg(2).ok_or("IFCELLIPSE missing SemiAxis2")? * length_to_mm;
            if !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
                return Err("IFCELLIPSE semi-axes must be finite and positive");
            }
            let local = sample_ellipse_2d(rx, ry);
            let mut pts = lift_curve_with_placement(graph, curve.ref_arg(0), length_to_mm, &local);
            if let Some(&first) = pts.first() {
                pts.push(first);
            }
            Ok(pts)
        }
        "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" => {
            let nurbs = crate::nurbs_eval::decode_ifc_nurbs_curve(graph, curve, length_to_mm)
                .map_err(|_| "invalid NURBS 3D curve")?;
            crate::brep::sample_nurbs_curve_3d(&nurbs)
        }
        _ => Err("unsupported 3D curve type"),
    }
}

/// Trims a sampled 3D directrix polyline by optional `StartParam`/`EndParam`.
///
/// For `IFCPOLYLINE`, parameters follow ISO 16739-1 segment indexing (`[0, n-1]`).
/// For composite/trimmed/indexed curves, parameters inside `[0, 1]` trim by
/// normalized arc length when `end <= 1.0`.
pub(crate) fn trim_directrix_3d(
    pts: &[Vec3],
    basis_type: &str,
    start_param: Option<f64>,
    end_param: Option<f64>,
) -> Result<Vec<Vec3>, &'static str> {
    if pts.len() < 2 || (start_param.is_none() && end_param.is_none()) {
        return Ok(pts.to_vec());
    }
    let last_idx = pts.len().checked_sub(1).ok_or("empty directrix")?;
    let max_seg =
        cadmpeg_core::convert::f64_from_i64(i64::try_from(last_idx).unwrap_or(0)).unwrap_or(1.0);
    let t0 = start_param.unwrap_or(0.0);
    let t1 = end_param.unwrap_or(if basis_type == "IFCPOLYLINE" {
        max_seg
    } else {
        1.0
    });
    if !t0.is_finite() || !t1.is_finite() || t1 <= t0 {
        return Err("invalid StartParam/EndParam range");
    }

    if basis_type == "IFCPOLYLINE" {
        let clamped0 = t0.clamp(0.0, max_seg);
        let clamped1 = t1.clamp(0.0, max_seg);
        if clamped1 <= clamped0 {
            return Err("StartParam/EndParam range outside polyline");
        }
        return Ok(slice_polyline_by_segment_param(pts, clamped0, clamped1));
    }

    // Normalized [0, 1] arc-length trimming for non-polyline curves.
    if t0 >= 0.0 && t1 <= 1.0 {
        return Ok(slice_polyline_by_fraction(pts, t0, t1));
    }
    Ok(pts.to_vec())
}

fn slice_polyline_by_segment_param(pts: &[Vec3], t0: f64, t1: f64) -> Vec<Vec3> {
    let mut out = Vec::new();
    let Some(max_seg) = pts.len().checked_sub(1) else {
        return Vec::new();
    };
    for seg in 0..max_seg {
        let s0 =
            cadmpeg_core::convert::f64_from_i64(i64::try_from(seg).unwrap_or(0)).unwrap_or(0.0);
        let s1 = s0 + 1.0;
        if s1 < t0 || s0 > t1 {
            continue;
        }
        let a = t0.max(s0) - s0;
        let b = t1.min(s1) - s0;
        if b < a {
            continue;
        }
        let Some(next) = seg.checked_add(1) else {
            break;
        };
        let p0 = lerp_3d(pts[seg], pts[next], a);
        let p1 = lerp_3d(pts[seg], pts[next], b);
        push_unique_3d(&mut out, p0);
        push_unique_3d(&mut out, p1);
    }
    out
}

fn slice_polyline_by_fraction(pts: &[Vec3], f0: f64, f1: f64) -> Vec<Vec3> {
    let mut cum = Vec::with_capacity(pts.len());
    cum.push(0.0);
    let mut total = 0.0;
    for pair in pts.windows(2) {
        let d = dist_3d(pair[0], pair[1]);
        total += d;
        cum.push(total);
    }
    if total <= MIN_SEG_LEN_TOL {
        return pts.to_vec();
    }
    let s_start = f0 * total;
    let s_end = f1 * total;
    let mut out = Vec::new();
    for (idx, pair) in pts.windows(2).enumerate() {
        let seg_start = cum[idx];
        let Some(next) = idx.checked_add(1) else {
            break;
        };
        let seg_end = cum[next];
        let seg_len = seg_end - seg_start;
        if seg_len <= MIN_SEG_LEN_TOL || seg_end < s_start || seg_start > s_end {
            continue;
        }
        let a = ((s_start.max(seg_start) - seg_start) / seg_len).clamp(0.0, 1.0);
        let b = ((s_end.min(seg_end) - seg_start) / seg_len).clamp(0.0, 1.0);
        push_unique_3d(&mut out, lerp_3d(pair[0], pair[1], a));
        push_unique_3d(&mut out, lerp_3d(pair[0], pair[1], b));
    }
    out
}

fn decode_trimmed_curve_2d(
    graph: &EntityGraph,
    curve: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<Vec<Vec2>, &'static str> {
    let pts_3d = decode_trimmed_curve_3d(graph, curve, length_to_mm, angle_to_rad)?;
    Ok(pts_3d.into_iter().map(|[x, y, _]| [x, y]).collect())
}

fn decode_trimmed_curve_3d(
    graph: &EntityGraph,
    curve: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<Vec<Vec3>, &'static str> {
    let basis_id = curve
        .ref_arg(0)
        .ok_or("IFCTRIMMEDCURVE missing BasisCurve")?;
    let basis = graph.get(basis_id).ok_or("BasisCurve not found")?;
    let trim1 = curve.list_arg(1).ok_or("IFCTRIMMEDCURVE missing Trim1")?;
    let trim2 = curve.list_arg(2).ok_or("IFCTRIMMEDCURVE missing Trim2")?;
    let sense = curve.bool_arg(3).unwrap_or(true);
    let master = curve.enum_arg(4).unwrap_or("UNSPECIFIED");

    let (param1, pt1) = extract_trim_select(graph, trim1, length_to_mm);
    let (param2, pt2) = extract_trim_select(graph, trim2, length_to_mm);
    let prefer_cartesian = master == "CARTESIAN";

    match basis.type_name.as_str() {
        "IFCLINE" => {
            let p0 = basis
                .ref_arg(0)
                .and_then(|id| cartesian_point_3d(graph, id, length_to_mm))
                .ok_or("IFCLINE missing Pnt")?;
            let vec_id = basis.ref_arg(1).ok_or("IFCLINE missing Dir vector")?;
            let (dir, mag) = decode_vector_3d(graph, vec_id, length_to_mm)?;
            let step = scale(dir, mag);
            let start = if prefer_cartesian {
                pt1.or_else(|| {
                    param1.map(|t| {
                        [
                            p0[0] + t * step[0],
                            p0[1] + t * step[1],
                            p0[2] + t * step[2],
                        ]
                    })
                })
            } else {
                param1
                    .map(|t| {
                        [
                            p0[0] + t * step[0],
                            p0[1] + t * step[1],
                            p0[2] + t * step[2],
                        ]
                    })
                    .or(pt1)
            }
            .ok_or("IFCTRIMMEDCURVE on IFCLINE missing Trim1")?;
            let end = if prefer_cartesian {
                pt2.or_else(|| {
                    param2.map(|t| {
                        [
                            p0[0] + t * step[0],
                            p0[1] + t * step[1],
                            p0[2] + t * step[2],
                        ]
                    })
                })
            } else {
                param2
                    .map(|t| {
                        [
                            p0[0] + t * step[0],
                            p0[1] + t * step[1],
                            p0[2] + t * step[2],
                        ]
                    })
                    .or(pt2)
            }
            .ok_or("IFCTRIMMEDCURVE on IFCLINE missing Trim2")?;
            Ok(vec![start, end])
        }
        "IFCCIRCLE" | "IFCELLIPSE" => {
            let is_circle = basis.type_name == "IFCCIRCLE";
            let rx = basis
                .number_arg(1)
                .ok_or("conic missing Radius/SemiAxis1")?
                * length_to_mm;
            let ry = if is_circle {
                rx
            } else {
                basis.number_arg(2).ok_or("IFCELLIPSE missing SemiAxis2")? * length_to_mm
            };
            if !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
                return Err("conic radii must be finite and positive");
            }
            let (origin, x_ax, y_ax) = placement_frame_3d(graph, basis.ref_arg(0), length_to_mm);
            let angle_from_pt = |p: Vec3| -> f64 {
                let rel = sub(p, origin);
                let lx = dot(rel, x_ax) / rx;
                let ly = dot(rel, y_ax) / ry;
                ly.atan2(lx)
            };
            let a1 = if prefer_cartesian {
                pt1.map(angle_from_pt)
                    .or_else(|| param1.map(|t| t * angle_to_rad))
            } else {
                param1
                    .map(|t| t * angle_to_rad)
                    .or_else(|| pt1.map(angle_from_pt))
            }
            .ok_or("IFCTRIMMEDCURVE on conic missing Trim1")?;
            let a2 = if prefer_cartesian {
                pt2.map(angle_from_pt)
                    .or_else(|| param2.map(|t| t * angle_to_rad))
            } else {
                param2
                    .map(|t| t * angle_to_rad)
                    .or_else(|| pt2.map(angle_from_pt))
            }
            .ok_or("IFCTRIMMEDCURVE on conic missing Trim2")?;

            let raw_diff = a2 - a1;
            let sweep = if raw_diff.abs() >= TAU - TRIM_ANGLE_FULL_TOL {
                if sense {
                    TAU
                } else {
                    -TAU
                }
            } else if sense {
                let d = (a2 - a1).rem_euclid(TAU);
                if d <= TRIM_ANGLE_FULL_TOL {
                    TAU
                } else {
                    d
                }
            } else {
                let d = (a1 - a2).rem_euclid(TAU);
                if d <= TRIM_ANGLE_FULL_TOL {
                    -TAU
                } else {
                    -d
                }
            };
            let steps = arc_segment_count(sweep.abs());
            let mut pts = Vec::with_capacity(steps.checked_add(1).unwrap_or(steps));
            for i in 0..=steps {
                let frac = cadmpeg_core::convert::f64_from_i64(i64::try_from(i).unwrap_or(0))
                    .unwrap_or(0.0)
                    / cadmpeg_core::convert::f64_from_i64(i64::try_from(steps).unwrap_or(1))
                        .unwrap_or(1.0);
                let a = a1 + sweep * frac;
                let lx = rx * a.cos();
                let ly = ry * a.sin();
                pts.push([
                    origin[0] + lx * x_ax[0] + ly * y_ax[0],
                    origin[1] + lx * x_ax[1] + ly * y_ax[1],
                    origin[2] + lx * x_ax[2] + ly * y_ax[2],
                ]);
            }
            Ok(pts)
        }
        _ => Err("unsupported IFCTRIMMEDCURVE BasisCurve type"),
    }
}

fn extract_trim_select(
    graph: &EntityGraph,
    list: &[IfcValue],
    length_to_mm: f64,
) -> (Option<f64>, Option<Vec3>) {
    let mut param = None;
    let mut point = None;
    for entry in list {
        match entry {
            IfcValue::Ref(id) => {
                if point.is_none() {
                    point = cartesian_point_3d(graph, *id, length_to_mm);
                }
            }
            val => {
                if param.is_none() {
                    param = val.as_number();
                }
            }
        }
    }
    (param, point)
}

fn decode_vector_3d(
    graph: &EntityGraph,
    id: u64,
    length_to_mm: f64,
) -> Result<(Vec3, f64), &'static str> {
    let rec = graph.get(id).ok_or("IFCVECTOR entity not found")?;
    if rec.type_name != "IFCVECTOR" {
        return Err("expected IFCVECTOR");
    }
    let dir_id = rec.ref_arg(0).ok_or("IFCVECTOR missing Orientation")?;
    let raw_dir = direction_3d(graph, dir_id).ok_or("IFCVECTOR invalid Orientation")?;
    let dir = normalize(raw_dir).ok_or("IFCVECTOR degenerate Orientation")?;
    let mag = rec.number_arg(1).ok_or("IFCVECTOR missing Magnitude")? * length_to_mm;
    if !mag.is_finite() {
        return Err("IFCVECTOR non-finite Magnitude");
    }
    Ok((dir, mag))
}

fn placement_frame_3d(
    graph: &EntityGraph,
    pos_ref: Option<u64>,
    length_to_mm: f64,
) -> (Vec3, Vec3, Vec3) {
    let Some(pos_id) = pos_ref else {
        return ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    };
    let Some(rec) = graph.get(pos_id) else {
        return ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    };
    match rec.type_name.as_str() {
        "IFCAXIS2PLACEMENT2D" => {
            let (o, x, y) = axis2_placement_2d(graph, rec, length_to_mm);
            ([o[0], o[1], 0.0], [x[0], x[1], 0.0], [y[0], y[1], 0.0])
        }
        "IFCAXIS2PLACEMENT3D" => {
            let Some(tf) = axis2_placement_3d(graph, rec, length_to_mm) else {
                return ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
            };
            let r = tf.rows();
            (
                [r[0][3], r[1][3], r[2][3]],
                [r[0][0], r[1][0], r[2][0]],
                [r[0][1], r[1][1], r[2][1]],
            )
        }
        _ => ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    }
}

fn lift_curve_with_placement(
    graph: &EntityGraph,
    pos_ref: Option<u64>,
    length_to_mm: f64,
    pts: &[Vec2],
) -> Vec<Vec3> {
    let (o, x, y) = placement_frame_3d(graph, pos_ref, length_to_mm);
    pts.iter()
        .map(|&[px, py]| {
            [
                o[0] + px * x[0] + py * y[0],
                o[1] + px * x[1] + py * y[1],
                o[2] + px * x[2] + py * y[2],
            ]
        })
        .collect()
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

fn sample_ellipse_2d(rx: f64, ry: f64) -> Vec<Vec2> {
    let count = usize::try_from(CIRCLE_SEGMENTS).unwrap_or(32);
    let mut pts = Vec::with_capacity(count);
    for i in 0..CIRCLE_SEGMENTS {
        let angle = TAU * f64::from(i) / f64::from(CIRCLE_SEGMENTS);
        pts.push([rx * angle.cos(), ry * angle.sin()]);
    }
    pts
}

fn rounded_rect_2d(x_dim: f64, y_dim: f64, raw_radius: f64) -> Vec<Vec2> {
    let hx = x_dim * 0.5;
    let hy = y_dim * 0.5;
    let r = raw_radius.clamp(0.0, hx.min(hy) * 0.99);
    if r <= MIN_FILLET_RADIUS_TOL {
        return vec![[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]];
    }
    let quarter = std::f64::consts::FRAC_PI_2;
    let corners = [
        ([hx - r, -hy + r], -quarter),
        ([hx - r, hy - r], 0.0),
        ([-hx + r, hy - r], quarter),
        ([-hx + r, -hy + r], std::f64::consts::PI),
    ];
    let mut pts = Vec::new();
    for (center, start_angle) in corners {
        for s in 0..=FILLET_SEGMENTS_PER_CORNER {
            let a = start_angle + quarter * f64::from(s) / f64::from(FILLET_SEGMENTS_PER_CORNER);
            let point = on_circle(Point2::new(center[0], center[1]), r, a);
            push_unique_2d(&mut pts, [point.u, point.v]);
        }
    }
    strip_closing_duplicate_2d(&mut pts);
    pts
}

/// Samples a circular arc passing through `p1`, `p2` (on arc), and `p3` in 2D.
fn sample_arc_3pt_2d(p1: Vec2, p2: Vec2, p3: Vec2) -> Vec<Vec2> {
    if cross_2d(p1, p2, p3).abs() <= ARC_COLLINEAR_TOL {
        return vec![p1, p2, p3];
    }
    let ax = p1[0];
    let ay = p1[1];
    let bx = p2[0];
    let by = p2[1];
    let cx = p3[0];
    let cy = p3[1];
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if !d.is_finite() || d.abs() <= ARC_COLLINEAR_TOL {
        return vec![p1, p2, p3];
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;
    let r = ((ax - ux) * (ax - ux) + (ay - uy) * (ay - uy)).sqrt();
    if !r.is_finite() || r <= ARC_COLLINEAR_TOL {
        return vec![p1, p2, p3];
    }
    let a1 = (ay - uy).atan2(ax - ux);
    let am = (by - uy).atan2(bx - ux);
    let a3 = (cy - uy).atan2(cx - ux);
    let d13 = (a3 - a1).rem_euclid(TAU);
    let d1m = (am - a1).rem_euclid(TAU);
    let sweep = if d1m < d13 { d13 } else { -(TAU - d13) };
    let steps = arc_segment_count(sweep.abs());
    let mut pts = Vec::with_capacity(steps.checked_add(1).unwrap_or(steps));
    for i in 0..steps {
        let frac = cadmpeg_core::convert::f64_from_i64(i64::try_from(i).unwrap_or(0))
            .unwrap_or(0.0)
            / cadmpeg_core::convert::f64_from_i64(i64::try_from(steps).unwrap_or(1)).unwrap_or(1.0);
        let a = a1 + sweep * frac;
        let point = on_circle(Point2::new(ux, uy), r, a);
        pts.push([point.u, point.v]);
    }
    pts.push(p3);
    pts
}

/// Samples a circular arc passing through `p1`, `p2` (on arc), and `p3` in 3D.
fn sample_arc_3pt_3d(p1: Vec3, p2: Vec3, p3: Vec3) -> Vec<Vec3> {
    let e1 = sub(p2, p1);
    let e2 = sub(p3, p1);
    let Some(normal) = normalize(cross(e1, e2)) else {
        return vec![p1, p2, p3];
    };
    let Some(u) = normalize(e1) else {
        return vec![p1, p2, p3];
    };
    let v = cross(normal, u);
    let proj = |p: Vec3| -> Vec2 {
        let rel = sub(p, p1);
        [dot(rel, u), dot(rel, v)]
    };
    sample_arc_3pt_2d(proj(p1), proj(p2), proj(p3))
        .into_iter()
        .map(|[x, y]| {
            [
                p1[0] + x * u[0] + y * v[0],
                p1[1] + x * u[1] + y * v[1],
                p1[2] + x * u[2] + y * v[2],
            ]
        })
        .collect()
}

fn arc_segment_count(abs_sweep_rad: f64) -> usize {
    let approx = (abs_sweep_rad / TAU * f64::from(CIRCLE_SEGMENTS)).ceil();
    if !approx.is_finite() || approx < 2.0 {
        return 2;
    }
    let max_segs = usize::try_from(CIRCLE_SEGMENTS).unwrap_or(32);
    let raw = cadmpeg_core::convert::truncate_f64_to_usize(approx).unwrap_or(max_segs);
    raw.clamp(2, max_segs)
}

fn push_unique_2d(pts: &mut Vec<Vec2>, pt: Vec2) {
    if pts
        .last()
        .is_none_or(|prev: &Vec2| !points_close_2d(*prev, pt))
    {
        pts.push(pt);
    }
}

fn push_unique_3d(pts: &mut Vec<Vec3>, pt: Vec3) {
    if pts
        .last()
        .is_none_or(|prev: &Vec3| dist_sq_3d(*prev, pt) > COINCIDENT_POINT_SQ_3D)
    {
        pts.push(pt);
    }
}

fn lerp_3d(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn dist_sq_3d(a: Vec3, b: Vec3) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}

fn dist_3d(a: Vec3, b: Vec3) -> f64 {
    dist_sq_3d(a, b).sqrt()
}
