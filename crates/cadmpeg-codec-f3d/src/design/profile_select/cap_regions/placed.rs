// SPDX-License-Identifier: Apache-2.0
//! Read the profile of a new body whose Sketch lies in another component.
//!
//! The profile group stores the placements of both components at the pick. They
//! take the Sketch into the component of the Extrude, where the body is. Both
//! end sections of the body then have one outline, and curves of the Sketch run
//! along each edge of the start section. These curves bound the regions, one
//! for each face of the start section.

use std::collections::HashSet;
use std::f64::consts::TAU;

use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::planar::segment::PlanarSegment;
use cadmpeg_ir::transform::Transform;

use super::{
    distance, edge_piece, face_cap, face_outlines_cover_caps, oriented_loops, parallel_plane,
    polygon_area, push_polyline, HistoricalTopologyIndex, ParallelPlane, PlaneFrame, Step,
};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchFrame, SketchGeometry};

struct Curve<'a> {
    id: &'a SketchEntityId,
    segment: PlanarSegment,
}

/// A curve along an edge.
struct Run<'a> {
    id: &'a SketchEntityId,
    /// The part of the edge that the curve covers, as distances from its start.
    span: [f64; 2],
    /// The parameter of the curve at the start of the edge.
    first: f64,
    /// The change of that parameter over a distance of one.
    rate: f64,
}

impl Run<'_> {
    fn parameter(&self, along: f64) -> f64 {
        self.first + self.rate * along
    }
}

fn line_or_arc(geometry: &SketchGeometry) -> Option<PlanarSegment> {
    match geometry.curve()? {
        PlanarCurve::Circle { center, radius } => Some(PlanarSegment::Arc {
            center: center.get(),
            radius: *radius,
            start_angle: 0.0,
            end_angle: TAU,
        }),
        _ => geometry.segment(),
    }
}

fn placed_frame(frame: &SketchFrame, placement: Transform) -> Option<PlaneFrame> {
    let placed = SketchFrame::new(
        placement.apply_point(frame.origin.get())?.get(),
        placement.apply_vector(frame.normal.get())?.get(),
        placement.apply_vector(frame.u_axis.get())?.get(),
    )?;
    Some(PlaneFrame::of_frame(placed))
}

/// The regions that the start section of the new body shows, when each of the
/// curves `named` meets its outline.
pub(in crate::design::profile_select) fn new_body_regions(
    sketch: &Sketch,
    places: &DesignProfilePlaces,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    travel: &ExtrudeTravel,
    named: &HashSet<SketchEntityId>,
) -> Option<PlanarProfileRef> {
    let tolerance = resolution.linear_tolerance;
    let heights = travel.heights()?;
    if (heights[1] - heights[0]).abs() <= tolerance {
        return None;
    }
    let placement = places
        .source
        .placement_in(&places.own)
        .filter(Transform::is_proper_rigid)?;
    let frame = placed_frame(&sketch.frame, placement)?;
    let step = Step::of(resolution.histories, state_ids)?;
    let faces = &step.transition.topology.faces;
    if !faces.deleted.is_empty() || !faces.updated.is_empty() {
        return None;
    }
    let index = HistoricalTopologyIndex::new(&step.after);
    let [start, end] = sections(&frame, &index, &faces.inserted, heights, tolerance)?;
    let caps = |faces: &[i64]| {
        faces
            .iter()
            .map(|face| face_cap(&frame, &index, *face, tolerance))
            .collect::<Option<Vec<_>>>()
    };
    let start_caps = caps(&start)?;
    if !face_outlines_cover_caps(&start_caps, &caps(&end)?, tolerance) {
        return None;
    }
    let curves = resolution
        .entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id && !entity.construction)
        .filter_map(|entity| {
            Some(Curve {
                id: entity.id(),
                segment: line_or_arc(&entity.geometry)?,
            })
        })
        .collect::<Vec<_>>();
    let edges = start_caps
        .iter()
        .flat_map(|cap| &cap.pieces)
        .collect::<Vec<_>>();
    let compared = curves
        .len()
        .checked_add(edges.len())
        .and_then(|each| each.checked_mul(named.len()));
    if !resolution.profile_work.charge_walks(compared) {
        return None;
    }
    let on_outline = |id: &SketchEntityId| {
        curves
            .iter()
            .find(|curve| curve.id == id)
            .is_some_and(|curve| edges.iter().any(|edge| meets(edge, curve, tolerance)))
    };
    if !named.iter().all(on_outline) {
        return None;
    }
    let regions = start
        .iter()
        .map(|face| {
            face_region(
                sketch,
                resolution,
                (&frame, &index),
                *face,
                (&curves, named),
            )
        })
        .collect::<Option<Vec<_>>>()?;
    PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok()
}

/// The inserted faces at each of the two heights. `None` when a face parallel to
/// the Sketch is at another height, or a height has none.
pub(super) fn sections(
    frame: &PlaneFrame,
    index: &HistoricalTopologyIndex<'_>,
    inserted: &[i64],
    heights: [f64; 2],
    tolerance: f64,
) -> Option<[Vec<i64>; 2]> {
    let mut sections = [Vec::new(), Vec::new()];
    for face in inserted {
        let at = match parallel_plane(index, *face, frame.normal) {
            ParallelPlane::At(origin) => frame.height(origin),
            ParallelPlane::Elsewhere => continue,
            ParallelPlane::Unreadable => return None,
        };
        let section = heights
            .iter()
            .position(|height| (at - height).abs() <= tolerance)?;
        sections[section].push(*face);
    }
    sections
        .iter()
        .all(|section| !section.is_empty())
        .then_some(sections)
}

fn meets(edge: &PlanarSegment, curve: &Curve<'_>, tolerance: f64) -> bool {
    let (first, last) = curve.segment.ends();
    let (start, end) = edge.ends();
    [first, last]
        .into_iter()
        .any(|point| edge.distance(point) <= tolerance)
        || [start, end]
            .into_iter()
            .any(|point| curve.segment.distance(point) <= tolerance)
}

fn face_region(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    (frame, index): (&PlaneFrame, &HistoricalTopologyIndex<'_>),
    face: i64,
    (curves, named): (&[Curve<'_>], &HashSet<SketchEntityId>),
) -> Option<SketchProfileRegion> {
    let tolerance = resolution.linear_tolerance;
    let mut rings = Vec::new();
    for edges in oriented_loops(index, face)? {
        let mut polygon = Vec::new();
        let mut uses = Vec::new();
        for (edge, from, to) in edges {
            let (piece, _) = edge_piece(frame, index, face, edge, (from, to), tolerance)?;
            push_polyline(&piece, &mut polygon);
            uses.extend(uses_along(
                &piece,
                curves,
                named,
                tolerance,
                resolution.profile_work,
            )?);
        }
        rings.push((polygon_area(&polygon), uses));
    }
    let outer = rings
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.0.abs().total_cmp(&b.0.abs()))
        .map(|(position, _)| position)?;
    let mut rings = rings
        .into_iter()
        .enumerate()
        .map(|(position, (area, mut uses))| {
            if (area > 0.0) != (position == outer) {
                uses.reverse();
                for use_ in &mut uses {
                    use_.reversed = !use_.reversed;
                }
            }
            uses
        })
        .collect::<Vec<_>>();
    let exterior = rings.swap_remove(outer);
    let holes = rings;
    resolution.profile_work.trimmed_sketch_region(
        sketch,
        resolution.entities,
        &exterior,
        &holes,
        tolerance,
    )?;
    SketchProfileRegion::trimmed(exterior, holes).ok()
}

/// The parts of the curves that run along the whole of `edge`, in its direction.
/// Of several curves on one part, one that the stored rings name comes first, then
/// the one that runs farthest, then the first in the order of the identifiers.
fn uses_along(
    edge: &PlanarSegment,
    curves: &[Curve<'_>],
    named: &HashSet<SketchEntityId>,
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<SketchProfileBoundaryUse>> {
    let length = length(edge);
    if length <= tolerance || !work.charge_walks(Some(curves.len())) {
        return None;
    }
    let runs = curves
        .iter()
        .flat_map(|curve| runs(edge, curve, tolerance))
        .collect::<Vec<_>>();
    let mut uses = Vec::new();
    let mut at = 0.0;
    while length - at > tolerance {
        if !work.charge_walks(Some(runs.len())) {
            return None;
        }
        let run = runs
            .iter()
            .filter(|run| run.span[0] <= at + tolerance && run.span[1] > at + tolerance)
            .max_by(|a, b| {
                let reach = |run: &Run<'_>| run.span[1].min(length);
                named
                    .contains(a.id)
                    .cmp(&named.contains(b.id))
                    .then(reach(a).total_cmp(&reach(b)))
                    .then_with(|| b.id.cmp(a.id))
            })?;
        let to = run.span[1].min(length);
        let [first, last] = [at.max(run.span[0]), to].map(|along| run.parameter(along));
        uses.push(SketchProfileBoundaryUse {
            entity: run.id.clone(),
            parameter_range: DirectedParameterRange::new([first.min(last), first.max(last)])
                .ok()?,
            reversed: last < first,
        });
        at = to;
    }
    Some(uses)
}

fn length(segment: &PlanarSegment) -> f64 {
    match *segment {
        PlanarSegment::Line { start, end } => distance(start, end),
        PlanarSegment::Arc {
            radius,
            start_angle,
            end_angle,
            ..
        } => radius.get() * (end_angle - start_angle).abs(),
    }
}

fn runs<'a>(edge: &PlanarSegment, curve: &Curve<'a>, tolerance: f64) -> Vec<Run<'a>> {
    match (*edge, curve.segment) {
        (PlanarSegment::Line { start, end }, PlanarSegment::Line { start: a, end: b }) => {
            let length = distance(start, end);
            let (du, dv) = ((end.u - start.u) / length, (end.v - start.v) / length);
            let [from, to] = [a, b].map(|point| {
                let (u, v) = (point.u - start.u, point.v - start.v);
                (u * du + v * dv, (u * dv - v * du).abs())
            });
            if from.1 > tolerance || to.1 > tolerance || (to.0 - from.0).abs() <= tolerance {
                return Vec::new();
            }
            let rate = 1.0 / (to.0 - from.0);
            vec![Run {
                id: curve.id,
                span: [from.0.min(to.0), from.0.max(to.0)],
                first: -from.0 * rate,
                rate,
            }]
        }
        (
            PlanarSegment::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            },
            PlanarSegment::Arc {
                center: other,
                radius: other_radius,
                start_angle: a,
                end_angle: b,
            },
        ) => {
            let radius = radius.get();
            if distance(center, other) > tolerance
                || (radius - other_radius.get()).abs() > tolerance
            {
                return Vec::new();
            }
            let turn = (end_angle - start_angle).signum();
            let extent = (b - a).abs();
            if extent >= TAU {
                return vec![Run {
                    id: curve.id,
                    span: [0.0, f64::INFINITY],
                    first: start_angle.rem_euclid(TAU),
                    rate: turn / radius,
                }];
            }
            let entry = if turn > 0.0 { a.min(b) } else { a.max(b) };
            let offset = (turn * (entry - start_angle)).rem_euclid(TAU);
            [offset, offset - TAU]
                .into_iter()
                .map(|offset| Run {
                    id: curve.id,
                    span: [offset * radius, (offset + extent) * radius],
                    first: entry - turn * offset,
                    rate: turn / radius,
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
