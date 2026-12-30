// SPDX-License-Identifier: Apache-2.0
//! The geometry of the V1 records that precede the openNURBS classes.

use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector;

use super::{
    curve_carrier, stated_tolerance, surface_carrier, V1NurbsBrep, V1NurbsCurve, V1NurbsCurveGroup,
    V1NurbsSurface,
};
use crate::brep::{
    RawBrep, RawBrepCarrier, RawBrepEdge, RawBrepFace, RawBrepLoop, RawBrepTrim, RawBrepVertex,
    RawLoopKind, RawTrimIso, RawTrimKind, ValidatedRawBrep,
};
use crate::chunks::Chunk;
use crate::geometry_error::GeometryError;
use crate::nurbs_join::join_nurbs_segments;
use crate::settings::{CoordinateLane, Interval, MillimeterScale};
use crate::surfaces::{nurbs_curve, nurbs_surface, stored_poles, validate_stored_domain};

fn order(value: i32) -> Result<usize, GeometryError> {
    usize::try_from(value)
        .ok()
        .filter(|order| *order >= 2)
        .ok_or_else(|| GeometryError::unpositioned("V1 NURBS order is invalid"))
}

fn count(value: i32) -> Result<usize, GeometryError> {
    usize::try_from(value)
        .map_err(|_| GeometryError::unpositioned("V1 NURBS control count is invalid"))
}

pub(super) fn curve(
    source: &V1NurbsCurve,
    scale: MillimeterScale,
    offset: usize,
) -> Result<NurbsCurve, GeometryError> {
    let order = order(source.order)?;
    validate_stored_domain(&source.knots, order, source.control_values.len(), offset)?;
    let poles = stored_poles(
        &source.control_values,
        source.dimension,
        source.rational,
        scale,
        offset,
    )?;
    nurbs_curve(order, &source.knots, poles, offset)
}

pub(super) fn surface(
    source: &V1NurbsSurface,
    scale: MillimeterScale,
    offset: usize,
) -> Result<NurbsSurface, GeometryError> {
    let orders = [order(source.orders[0])?, order(source.orders[1])?];
    let counts = [
        count(source.control_counts[0])?,
        count(source.control_counts[1])?,
    ];
    validate_stored_domain(&source.u_knots, orders[0], counts[0], offset)?;
    validate_stored_domain(&source.v_knots, orders[1], counts[1], offset)?;
    let poles = stored_poles(
        &source.control_values,
        source.dimension,
        source.rational,
        scale,
        offset,
    )?;
    nurbs_surface(
        orders,
        counts,
        [&source.u_knots, &source.v_knots],
        poles,
        offset,
    )
}

fn joined(
    source: &V1NurbsCurveGroup,
    scale: MillimeterScale,
    offset: usize,
) -> Result<RawBrepCarrier, GeometryError> {
    let mut segments = Vec::new();
    for segment in &source.segments {
        segments.push(curve(segment, scale, offset)?);
    }
    Ok(curve_carrier(join_nurbs_segments(&segments, offset)?))
}

pub(super) fn brep(
    source: &V1NurbsBrep,
    chunk: &Chunk,
    scale: MillimeterScale,
) -> Result<ValidatedRawBrep, GeometryError> {
    let offset = chunk.header_start;
    let interval = |domain: [FiniteReal; 2]| Interval(FiniteVector::from(domain));
    let length = |tolerance: FiniteReal| stated_tolerance(tolerance.get() * scale.value());
    let mut brep = RawBrep::default();
    for curve in &source.curves_2d {
        brep.c2
            .push(Some(joined(curve, MillimeterScale::IDENTITY, offset)?));
    }
    for curve in &source.curves_3d {
        brep.c3.push(Some(joined(curve, scale, offset)?));
    }
    for source in &source.surfaces {
        brep.surfaces
            .push(Some(surface_carrier(surface(source, scale, offset)?)));
    }
    for vertex in &source.vertices {
        brep.vertices.push(RawBrepVertex {
            index: vertex.index,
            point: CoordinateLane::Derived(vertex.point.map(|value| value.get() * scale.value())),
            edges: vertex.edge_indices.clone(),
            tolerance: length(vertex.tolerance),
            source_range: chunk.range(),
        });
    }
    for edge in &source.edges {
        let domain = interval(edge.domain);
        brep.edges.push(RawBrepEdge {
            index: edge.index,
            curve: edge.curve_3d_index,
            proxy_reversed: false,
            proxy_domain: domain,
            vertices: edge.vertex_indices,
            trims: edge.trim_indices.clone(),
            tolerance: length(edge.tolerance),
            domain,
            source_range: chunk.range(),
        });
    }
    for trim in &source.trims {
        let domain = interval(trim.domain);
        brep.trims.push(RawBrepTrim {
            index: trim.index,
            curve: Some(trim.curve_2d_index),
            proxy_domain: domain,
            edge: (trim.edge_index >= 0).then_some(trim.edge_index),
            vertices: trim.vertex_indices,
            reversed_3d: trim.reversed_3d,
            trim_type: match trim.trim_type {
                1 => RawTrimKind::Boundary,
                2 => RawTrimKind::Mated,
                3 => RawTrimKind::Seam,
                4 => RawTrimKind::Singular,
                _ => RawTrimKind::Unknown,
            },
            iso: RawTrimIso::None,
            loop_index: trim.loop_index,
            tolerances: trim.tolerances.map(|value| stated_tolerance(value.get())),
            domain,
            proxy_reversed: false,
            reserved: Vec::new(),
            legacy_tolerances: [
                stated_tolerance(trim.tolerance_2d.get()),
                length(trim.tolerance_3d),
            ],
            source_range: chunk.range(),
        });
    }
    for boundary in &source.loops {
        brep.loops.push(RawBrepLoop {
            index: boundary.index,
            trims: boundary.trim_indices.clone(),
            loop_type: match boundary.loop_type {
                1 => RawLoopKind::Outer,
                2 => RawLoopKind::Inner,
                3 => RawLoopKind::Slit,
                _ => RawLoopKind::Unknown,
            },
            face: boundary.face_index,
            source_range: chunk.range(),
        });
    }
    let mut face_map = std::collections::HashMap::new();
    let mut dropped_faces = std::collections::HashSet::new();
    let mut needs_remap = false;
    for face in &source.faces {
        if face.loop_indices.is_empty() {
            dropped_faces.insert(face.index);
            needs_remap = true;
            brep.losses.push(
                crate::loss::RhinoLossCode::TopologyBrepFallback.note(format_args!(
                    "pre-class Brep face {} has no boundary loops and was given up",
                    face.index
                )),
            );
            continue;
        }
        let Ok(next_index) = i32::try_from(brep.faces.len()) else {
            return Err(crate::geometry_error::error(
                offset,
                "pre-class Brep face index overflow",
            ));
        };
        if face.index != next_index {
            needs_remap = true;
        }
        face_map.insert(face.index, next_index);
        brep.faces.push(RawBrepFace {
            index: next_index,
            loops: face.loop_indices.clone(),
            surface: face.surface_index,
            reversed_surface: face.reversed,
            material_channel: 0,
            uuid: None,
            color: None,
            source_range: chunk.range(),
        });
    }
    if brep.faces.is_empty() && !source.faces.is_empty() {
        return Err(crate::geometry_error::error(
            offset,
            "no face of the pre-class Brep has boundary loops",
        ));
    }
    if !dropped_faces.is_empty() {
        let mut dropped_loops = std::collections::HashSet::new();
        brep.loops.retain(|boundary| {
            let drop = dropped_faces.contains(&boundary.face);
            if drop {
                dropped_loops.insert(boundary.index);
            }
            !drop
        });
        if !dropped_loops.is_empty() {
            let mut dropped_edges = std::collections::HashSet::new();
            let mut kept_edges = std::collections::HashSet::new();
            brep.trims.retain(|trim| {
                let drop = dropped_loops.contains(&trim.loop_index);
                if let Some(edge) = trim.edge {
                    if drop {
                        dropped_edges.insert(edge);
                    } else {
                        kept_edges.insert(edge);
                    }
                }
                !drop
            });
            brep.edges.retain(|edge| {
                !dropped_edges.contains(&edge.index) || kept_edges.contains(&edge.index)
            });
            for face in &mut brep.faces {
                face.loops.retain(|index| !dropped_loops.contains(index));
            }
        }
    }
    if needs_remap {
        for boundary in &mut brep.loops {
            if let Some(&mapped) = face_map.get(&boundary.face) {
                boundary.face = mapped;
            }
        }
    }
    ValidatedRawBrep::try_new(brep)
}
