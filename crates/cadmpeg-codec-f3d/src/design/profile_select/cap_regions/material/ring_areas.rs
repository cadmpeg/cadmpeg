// SPDX-License-Identifier: Apache-2.0
//! Read the regions of a Sketch within the areas that stored rings enclose with
//! curves that are construction geometry now.
//!
//! A construction curve divides no region, so a region of today can reach past
//! the stored area where such a curve bounded it. Every other side of the area
//! is a side of the regions. The stored step confirms them: it changes material
//! over at least one of them and nowhere else, it leaves nothing in its reach
//! over any of them, and the corners of its new side walls lie on their outline.
//! The rings state the regions over which the step has nothing to change.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::absent_curves::construction_curves::RingAreas;
use super::super::super::region_outline::outline_uses;
use super::super::{deepest_point, placed, ring_uses};
use super::{
    atomic_regions_with, boundary_use_carrier, carrier_pieces_contain, chosen_regions,
    copies_another_body, fits_travel, refined_samples, ring_bounds, sides_of_middle, Change,
    CodecError, DesignExtrudeOperation, EllipticalArcs, ExtrudeTravel, NetOutline, Over, Picked,
    PlanarProfileRef, PlanarSegment, PlaneFrame, Point2, ResolvedProfileSelection, Sampled,
    ScopedExtrudeProfileResolution, Span, State, MAX_COLUMN_FACES, SIDE_OFFSET,
};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;

/// A point inside a region, also inside one with a spline around it. `None`
/// when no point is clear of its boundary.
pub(super) fn point_inside(
    sampled: &[Sampled<'_>],
    index: usize,
    tolerance: f64,
) -> Option<Point2> {
    sampled[index].point.or_else(|| {
        let rings = std::iter::once(index)
            .chain(sampled[index].nested.iter().copied())
            .map(|ring| {
                let polyline = sampled[ring].region.polyline.as_slice();
                Some((polyline, ring_bounds(polyline)?))
            })
            .collect::<Option<Vec<_>>>()?;
        deepest_point(rings.into_iter(), tolerance)
            .filter(|(_, depth)| *depth > tolerance)
            .map(|(point, _)| point)
    })
}

/// The regions with a point in the areas.
fn regions_in(
    areas: &RingAreas<'_>,
    sampled: &[Sampled<'_>],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Vec<usize>>, CodecError> {
    let mut selected = Vec::new();
    for index in 0..sampled.len() {
        let Some(point) = point_inside(sampled, index, resolution.linear_tolerance) else {
            continue;
        };
        match areas.hold(point, resolution)? {
            Some(true) => selected.push(index),
            Some(false) => {}
            None => return Ok(None),
        }
    }
    Ok((!selected.is_empty()).then_some(selected))
}

/// Whether the regions within `outline` differ from the areas only past the
/// construction curves around the areas.
fn keeps_sides(
    areas: &RingAreas<'_>,
    outline: &[PlanarSegment],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<bool, CodecError> {
    let ScopedExtrudeProfileResolution {
        entities,
        linear_tolerance: tolerance,
        profile_work: work,
        ..
    } = resolution;
    let Some(sides) = outline_uses(&areas.areas) else {
        return Ok(false);
    };
    for side in sides {
        let Some(curve) = work.find_entity(entities, &side.entity) else {
            return Ok(false);
        };
        let is_kept = curve.construction
            || boundary_use_carrier(side, entities, Some(work))
                .is_some_and(|piece| piece.covered_by(outline, tolerance));
        if !is_kept {
            return Ok(false);
        }
    }
    for piece in outline {
        if areas.hold(piece.middle(), resolution)? != Some(false) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The regions over which `change` shows work of the step, when it confirms all
/// regions `selected`, which lie within `outlines`.
fn confirmed(
    change: &Change,
    travel: &ExtrudeTravel,
    sampled: &[Sampled<'_>],
    selected: &[usize],
    outlines: &[Vec<PlanarSegment>],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Option<Vec<Picked>> {
    let tolerance = resolution.linear_tolerance;
    let sides = outlines.iter().map(Vec::len).sum::<usize>();
    let points = sides.checked_mul(2_usize)?.checked_add(selected.len())?;
    let faces = change.before.faces.checked_add(change.after.faces)?;
    let charged = resolution
        .profile_work
        .charge_walks(points.checked_mul(sides));
    if !charged || points.checked_mul(faces)? > MAX_COLUMN_FACES {
        return None;
    }
    let is_in =
        |outline: &[PlanarSegment], point| carrier_pieces_contain(outline, point, tolerance);
    let mut readings = Vec::with_capacity(selected.len());
    for (region, outline) in selected.iter().zip(outlines) {
        let beside = outline
            .iter()
            .filter_map(|piece| sides_of_middle(piece, SIDE_OFFSET * tolerance))
            .flat_map(|(left, right)| [left, right]);
        let mut read = Vec::new();
        for point in sampled[*region].point.into_iter().chain(beside) {
            let over = change.over(point, tolerance).ok()?;
            if is_in(outline, point) {
                read.extend(over.map(|over| (point, over)));
            } else if matches!(over, Some(Over::Changed(_)))
                && !outlines.iter().any(|outline| is_in(outline, point))
            {
                return None;
            }
        }
        readings.push((*region, read));
    }
    let columns = readings
        .iter()
        .flat_map(|(_, read)| read)
        .filter_map(|(_, over)| match over {
            Over::Changed(spans) => Some([spans.first()?[0], spans.last()?[1]]),
            Over::Same(_) | Over::Beside(_) => None,
        })
        .collect::<Vec<Span>>();
    let reach = columns
        .iter()
        .copied()
        .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])?;
    let leaves = |(_, over): &(Point2, Over)| change.leaves(over, reach, tolerance);
    if !fits_travel(travel, &columns, reach, tolerance)
        || readings.iter().any(|(_, read)| read.iter().any(leaves))
        || change.changes_beside(outlines, tolerance)?
    {
        return None;
    }
    Some(
        readings
            .into_iter()
            .filter_map(|(region, read)| {
                let columns = read
                    .into_iter()
                    .filter_map(|(point, over)| match over {
                        Over::Changed(spans) => Some((point, spans)),
                        Over::Same(_) | Over::Beside(_) => None,
                    })
                    .collect::<Vec<_>>();
                (!columns.is_empty()).then_some(Picked { region, columns })
            })
            .collect(),
    )
}

/// The regions of today within the areas of the rings, when the stored step of
/// the Extrude confirms them.
pub(in crate::design::profile_select) fn regions_within(
    areas: &RingAreas<'_>,
    places: Option<&DesignProfilePlaces>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    travel: &ExtrudeTravel,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let ScopedExtrudeProfileResolution {
        entities,
        linear_tolerance: tolerance,
        profile_work: work,
        ..
    } = resolution;
    let sketch = areas.sketch;
    let frame = match places {
        Some(places) => placed::frame(sketch, places),
        None => Some(PlaneFrame::of_sketch(sketch)),
    };
    let Some(frame) = frame else {
        return Ok(None);
    };
    let Some((change, before)) = Change::of_step(&frame, resolution, states, travel) else {
        return Ok(None);
    };
    let arcs = EllipticalArcs::Outside;
    let Some(regions) =
        atomic_regions_with(sketch, entities, arcs, tolerance, work, resolution.ctx)?
    else {
        return Ok(None);
    };
    let sampled = refined_samples(sketch, resolution, (&regions[..], arcs));
    let Some(selected) = regions_in(areas, &sampled, resolution)? else {
        return Ok(None);
    };
    let has_whole_holes = selected.iter().all(|region| {
        let sample = &sampled[*region];
        let holes = sample.region.holes.as_ref();
        holes.is_some_and(|holes| holes.is_empty() == sample.nested.is_empty())
    });
    let outlines = selected
        .iter()
        .map(|region| {
            ring_uses(&sampled, *region)
                .map(|(use_, _)| boundary_use_carrier(use_, entities, Some(work)))
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>();
    let net = NetOutline::of(&sampled, &selected, entities, work, tolerance);
    let outline = net.carriers.into_iter().collect::<Option<Vec<_>>>();
    let (true, Some(outlines), Some(outline)) = (has_whole_holes, outlines, outline) else {
        return Ok(None);
    };
    if !keeps_sides(areas, &outline, resolution)? {
        return Ok(None);
    }
    let Some(shown) = confirmed(&change, travel, &sampled, &selected, &outlines, resolution) else {
        return Ok(None);
    };
    let has_corners = change.corners.iter().all(|corner| {
        let mut pieces = outline.iter();
        pieces.any(|piece| piece.distance(*corner) <= tolerance)
    });
    if !has_corners
        || travel.operation == DesignExtrudeOperation::Join
            && copies_another_body(
                (&State::new(&frame, &before, tolerance), &change),
                &sampled,
                &shown,
                tolerance,
            )
    {
        return Ok(None);
    }
    let Some(ResolvedProfileSelection::Regions(regions)) =
        chosen_regions(&sampled, &selected, tolerance, work)
    else {
        return Ok(None);
    };
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok())
}
