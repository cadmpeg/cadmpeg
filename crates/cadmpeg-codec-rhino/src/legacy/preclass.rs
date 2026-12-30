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
    let keep_faces = source
        .faces
        .iter()
        .map(|face| !face.loop_indices.is_empty())
        .collect::<Vec<_>>();
    for face in &source.faces {
        if face.loop_indices.is_empty() {
            brep.losses.push(
                crate::loss::RhinoLossCode::TopologyBrepFallback.note(format_args!(
                    "pre-class Brep face {} has no boundary loops and was given up",
                    face.index
                )),
            );
        }
        brep.faces.push(RawBrepFace {
            index: face.index,
            loops: face.loop_indices.clone(),
            surface: face.surface_index,
            reversed_surface: face.reversed,
            material_channel: 0,
            uuid: None,
            color: None,
            source_range: chunk.range(),
        });
    }
    if keep_faces.contains(&false) {
        if !keep_faces.contains(&true) {
            return Err(crate::geometry_error::error(
                offset,
                "no face of the pre-class Brep has boundary loops",
            ));
        }
        let slot = |index: i32| usize::try_from(index).ok();
        let kept_at = |keep: &[bool], index: i32| {
            slot(index)
                .and_then(|pos| keep.get(pos))
                .copied()
                .unwrap_or(true)
        };
        let keep_loops = brep
            .loops
            .iter()
            .map(|boundary| kept_at(&keep_faces, boundary.face))
            .collect::<Vec<_>>();
        let keep_trims = brep
            .trims
            .iter()
            .map(|trim| kept_at(&keep_loops, trim.loop_index))
            .collect::<Vec<_>>();
        let mut keep_edges = vec![true; brep.edges.len()];
        for keeping in [false, true] {
            for (trim, _) in brep
                .trims
                .iter()
                .zip(&keep_trims)
                .filter(|(_, kept)| **kept == keeping)
            {
                if let Some(kept) = trim
                    .edge
                    .and_then(slot)
                    .and_then(|edge| keep_edges.get_mut(edge))
                {
                    *kept = keeping;
                }
            }
        }
        let faces = crate::brep::compact(&mut brep.faces, &keep_faces, offset)?;
        let loops = crate::brep::compact(&mut brep.loops, &keep_loops, offset)?;
        let trims = crate::brep::compact(&mut brep.trims, &keep_trims, offset)?;
        let edges = crate::brep::compact(&mut brep.edges, &keep_edges, offset)?;
        let moved = |places: &[i32], index: &mut i32| {
            if let Some(place) = slot(*index).and_then(|pos| places.get(pos)) {
                *index = *place;
            }
        };
        let keep_and_move = |items: &mut Vec<i32>, keep: &[bool], places: &[i32]| {
            items.retain(|index| kept_at(keep, *index));
            items.iter_mut().for_each(|index| moved(places, index));
        };
        fn old_positions(keep: &[bool]) -> impl Iterator<Item = usize> + '_ {
            keep.iter()
                .enumerate()
                .filter(|(_, kept)| **kept)
                .map(|(old_pos, _)| old_pos)
        }
        let update_stated = |stated: &mut i32, old_pos: usize, new_pos: i32| {
            if i32::try_from(old_pos).ok() == Some(*stated) {
                *stated = new_pos;
            }
        };
        for ((new_pos, old_pos), face) in (0..).zip(old_positions(&keep_faces)).zip(&mut brep.faces)
        {
            update_stated(&mut face.index, old_pos, new_pos);
            keep_and_move(&mut face.loops, &keep_loops, &loops);
        }
        for ((new_pos, old_pos), boundary) in
            (0..).zip(old_positions(&keep_loops)).zip(&mut brep.loops)
        {
            update_stated(&mut boundary.index, old_pos, new_pos);
            moved(&faces, &mut boundary.face);
            keep_and_move(&mut boundary.trims, &keep_trims, &trims);
        }
        for ((new_pos, old_pos), trim) in (0..).zip(old_positions(&keep_trims)).zip(&mut brep.trims)
        {
            update_stated(&mut trim.index, old_pos, new_pos);
            moved(&loops, &mut trim.loop_index);
            if let Some(edge) = &mut trim.edge {
                moved(&edges, edge);
            }
        }
        for ((new_pos, old_pos), edge) in (0..).zip(old_positions(&keep_edges)).zip(&mut brep.edges)
        {
            update_stated(&mut edge.index, old_pos, new_pos);
            keep_and_move(&mut edge.trims, &keep_trims, &trims);
        }
        for vertex in &mut brep.vertices {
            keep_and_move(&mut vertex.edges, &keep_edges, &edges);
        }
    }
    ValidatedRawBrep::try_new(brep)
}
