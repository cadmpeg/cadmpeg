// SPDX-License-Identifier: Apache-2.0
//! Certify spatial Sketch profile sets against the far caps of an Extrude
//! transition.
//!
//! The selected profiles of one spatial Sketch lie on one plane. Each profile
//! is one closed boundary of lines, circles and circular arcs. The Extrude
//! transition inserts planar faces parallel to that plane; those at the
//! offset farthest from it repeat the swept region there. The profile set is
//! certified when every far face has proven carriers and the outline of the
//! union of the profiles and the outline of the union of the far faces cover
//! each other, carrier by carrier over their whole intervals.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    face_outlines_cover_caps, far_caps, parallel_sense, parallel_vectors, push_polyline, Cap,
    CapPlane, PlaneFrame, Step,
};
use crate::design::geometry::loop_nesting::loops_lie_apart;
use crate::design::geometry::signed_polygon_area;
use crate::design::sketches::{SpatialSketch, SpatialSketchEntity, SpatialSketchGeometry};
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::scalar::PositiveLength;
use std::f64::consts::TAU;

pub(in crate::design::profile_select) fn profiles_agree(
    sketch: &SpatialSketch,
    entities: &[SpatialSketchEntity],
    selected: &[u32],
    histories: &[AsmHistory],
    state_ids: (i64, i64),
    tolerance: f64,
) -> bool {
    let Some((frame, caps)) = profile_caps(sketch, entities, selected, tolerance) else {
        return false;
    };
    let Some(step) = Step::of(histories, state_ids) else {
        return false;
    };
    let inserted = &step.transition.topology.faces.inserted;
    let farthest = CapPlane::Farthest { reach: None };
    let Some((far, faces)) = far_caps(&frame, &step.after, inserted, farthest, tolerance) else {
        return false;
    };
    far.abs() > tolerance
        && !faces.iter().any(Cap::assumed)
        && face_outlines_cover_caps(&caps, &faces, tolerance)
}

/// Whether the `selected` profiles of `sketch` lie on one plane and every two
/// of them provably lie apart there, so that their curves close into the loops
/// of these profiles and each loop bounds a region of its own.
pub(in crate::design::profile_select) fn profiles_lie_apart(
    sketch: &SpatialSketch,
    entities: &[SpatialSketchEntity],
    selected: &[u32],
    tolerance: f64,
) -> bool {
    profile_caps(sketch, entities, selected, tolerance).is_some_and(|(_, caps)| {
        loops_lie_apart(caps.into_iter().map(|cap| cap.pieces).collect(), tolerance)
    })
}

/// The plane of the `selected` profiles of `sketch` and their boundaries on
/// it. `None` when the profiles do not lie on one plane or a boundary is no cap.
fn profile_caps(
    sketch: &SpatialSketch,
    entities: &[SpatialSketchEntity],
    selected: &[u32],
    tolerance: f64,
) -> Option<(PlaneFrame, Vec<Cap>)> {
    let profile = |index: &u32| sketch.profiles.get(usize::try_from(*index).ok()?);
    let first = selected.first().and_then(profile)?;
    let frame = PlaneFrame::of_plane(first.origin.get(), Vector3::from(first.normal))?;
    let mut by_id = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    cadmpeg_core::decode::extend_unique(
        &mut by_id,
        entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id)
            .map(|entity| (entity.id(), entity)),
    );
    let mut caps = Vec::new();
    for index in selected {
        let profile = profile(index)?;
        if !parallel_vectors(Vector3::from(profile.normal), frame.normal())
            || frame.height(profile.origin.get()).abs() > tolerance
        {
            return None;
        }
        caps.push(profile_cap(&frame, profile, &by_id, tolerance)?);
    }
    Some((frame, caps))
}

fn profile_cap(
    frame: &PlaneFrame,
    profile: &crate::design::sketches::SpatialSketchProfile,
    by_id: &cadmpeg_f3d_native::history_records::fast_map::FastMap<
        &cadmpeg_ir::design::ids::SpatialSketchEntityId,
        Option<&SpatialSketchEntity>,
    >,
    tolerance: f64,
) -> Option<Cap> {
    let mut pieces = Vec::new();
    for use_ in &profile.boundary {
        let entity = by_id.get(&use_.entity).copied().flatten()?;
        pieces.push(boundary_piece(
            frame,
            &entity.geometry,
            use_.reversed,
            tolerance,
        )?);
    }
    let mut ring = Vec::new();
    let mut corners = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        let (start, end) = piece.ends();
        let next_piece = pieces
            .get(index.checked_add(1_usize)?)
            .or_else(|| pieces.first())?;
        let (next, _) = next_piece.ends();
        if super::distance(end, next) > tolerance {
            return None;
        }
        corners.push(start);
        push_polyline(piece, &mut ring);
    }
    if ring.len() < 3 {
        return None;
    }
    let area = signed_polygon_area(&ring).abs();
    (area > tolerance * tolerance).then(|| {
        let measured = vec![None; pieces.len()];
        Cap::new(vec![ring], pieces, corners, area, measured)
    })
}

fn boundary_piece(
    frame: &PlaneFrame,
    geometry: &SpatialSketchGeometry,
    reversed: bool,
    tolerance: f64,
) -> Option<PlanarSegment> {
    let on_plane = |height: f64| height.abs() <= tolerance;
    match geometry {
        SpatialSketchGeometry::Line { start, end } => {
            let (start, end) = (start.get(), end.get());
            if !on_plane(frame.height(start)) || !on_plane(frame.height(end)) {
                return None;
            }
            let (start, end) = (frame.project(start), frame.project(end));
            let line = PlanarSegment::Line { start, end };
            Some(if reversed { line.reversed() } else { line })
        }
        SpatialSketchGeometry::Circle {
            center,
            normal,
            reference_direction,
            radius,
        } => arc_piece(
            frame,
            ArcCurve {
                center: center.get(),
                normal: Vector3::from(*normal),
                reference: Vector3::from(*reference_direction),
                radius: *radius,
                start: 0.0,
                end: TAU,
            },
            reversed,
            tolerance,
        ),
        SpatialSketchGeometry::Arc {
            center,
            normal,
            reference_direction,
            radius,
            start_angle,
            end_angle,
        } => arc_piece(
            frame,
            ArcCurve {
                center: center.get(),
                normal: Vector3::from(*normal),
                reference: Vector3::from(*reference_direction),
                radius: *radius,
                start: start_angle.get(),
                end: end_angle.get(),
            },
            reversed,
            tolerance,
        ),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct ArcCurve {
    center: cadmpeg_ir::math::Point3,
    normal: Vector3,
    reference: Vector3,
    radius: PositiveLength,
    start: f64,
    end: f64,
}

fn arc_piece(
    frame: &PlaneFrame,
    arc: ArcCurve,
    reversed: bool,
    tolerance: f64,
) -> Option<PlanarSegment> {
    let sense = parallel_sense(arc.normal, frame.normal())?;
    if frame.height(arc.center).abs() > tolerance
        || arc.radius.get().partial_cmp(&tolerance) != Some(std::cmp::Ordering::Greater)
        || arc.end.partial_cmp(&arc.start) != Some(std::cmp::Ordering::Greater)
    {
        return None;
    }
    let center = frame.project(arc.center);
    let reference = frame.project(arc.center.translated(arc.reference, 1.0));
    let base = (reference.v - center.v).atan2(reference.u - center.u);
    let turn = match sense {
        cadmpeg_ir::topology::Sense::Forward => 1.0,
        cadmpeg_ir::topology::Sense::Reversed => -1.0,
    };
    let start = base + turn * arc.start;
    let piece = PlanarSegment::Arc {
        center,
        radius: arc.radius,
        start_angle: start,
        end_angle: start + turn * (arc.end - arc.start),
    };
    Some(if reversed { piece.reversed() } else { piece })
}

#[cfg(test)]
mod tests;
