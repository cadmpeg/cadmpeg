// SPDX-License-Identifier: Apache-2.0
//! Read the regions that the stored step of a Cut or a Join changes, without
//! the stored rings.
//!
//! The step decides each region that it changes or leaves. Over the other
//! regions nothing changes, so the body is the same with and without them. The
//! planes that the step makes at one end of its change prove that the changed
//! regions are the whole change: they lie over these regions alone and have
//! their area.

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;

use super::super::{
    carrier_pieces_contain, chosen_regions, distance, refined_samples, sides_of_middle, PlaneFrame,
    SIDE_OFFSET,
};
use super::{
    copies_another_body, curves_around, holds_corners, outlines, sample_point, shown_by, Change,
    Cover, Height, Heights, Picked, Shown, Span, State, MAX_COLUMN_FACES, PERPENDICULAR_WALL,
};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::geometry::atomic_regions_with;
use crate::design::geometry::elliptical_arcs::EllipticalArcs;
use crate::design::profile_select::transition_check::areas_and_length;
use crate::design::profile_select::{ResolvedProfileSelection, ScopedExtrudeProfileResolution};
use crate::design::profiles::PlanarProfileRef;
use crate::design::sketches::Sketch;

/// The regions that a step changes, and what it shows about the others.
pub(in crate::design::profile_select) struct LoneRegions {
    pub(in crate::design::profile_select) profile: PlanarProfileRef,
    /// How many regions the step neither changes nor leaves.
    pub(in crate::design::profile_select) idle: usize,
    /// A point in each region that the step leaves: its reach holds material
    /// there that a Cut takes, or air that a Join takes.
    pub(in crate::design::profile_select) left_points: Vec<Point2>,
    /// The curves around these regions and around no other one.
    pub(in crate::design::profile_select) left_curves: FastSet<SketchEntityId>,
}

/// The regions that the step of a Cut or a Join changes, when they explain its
/// whole change.
pub(in crate::design::profile_select) fn changed_regions_alone(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    travel: &ExtrudeTravel,
) -> Result<Option<LoneRegions>, CodecError> {
    if !matches!(
        travel.operation,
        DesignExtrudeOperation::Cut | DesignExtrudeOperation::Join
    ) {
        return Ok(None);
    }
    let frame = PlaneFrame::of_sketch(sketch);
    let Some((change, before)) = Change::of_step(&frame, resolution, states, travel) else {
        return Ok(None);
    };
    let step = (&frame, &change, &*before);
    let without_arcs =
        EllipticalArcs::Outside.within(sketch, resolution.entities, resolution.profile_work);
    for arcs in [EllipticalArcs::Edges, without_arcs] {
        let shown = alone_with(sketch, resolution, step, travel, arcs)?;
        if shown.is_some() || arcs == without_arcs {
            return Ok(shown);
        }
    }
    Ok(None)
}

/// As [`changed_regions_alone`], in the arrangement that takes the elliptical
/// arcs of the Sketch as `arcs` states.
fn alone_with(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    (frame, change, before): (&PlaneFrame, &Change, &AsmHistoricalTopology),
    travel: &ExtrudeTravel,
    arcs: EllipticalArcs,
) -> Result<Option<LoneRegions>, CodecError> {
    let tolerance = resolution.linear_tolerance;
    let work = resolution.profile_work;
    let Some(regions) = atomic_regions_with(
        sketch,
        resolution.entities,
        arcs,
        tolerance,
        work,
        resolution.ctx,
    )?
    else {
        return Ok(None);
    };
    let sampled = refined_samples(sketch, resolution, (&regions[..], arcs));
    let Some(outlines) = outlines(&sampled, resolution.entities, work, tolerance) else {
        return Ok(None);
    };
    let arrangement = (sampled.as_slice(), outlines.as_slice());
    let Some(Shown { changed, idle, .. }) = shown_by(change, travel, arrangement, tolerance) else {
        return Ok(None);
    };
    let selected = changed
        .iter()
        .map(|picked| picked.region)
        .collect::<Vec<_>>();
    let has_whole_holes = selected.iter().all(|region| {
        let sample = &sampled[*region];
        let holes = sample.region.holes.as_ref();
        holes.is_some_and(|holes| holes.is_empty() == sample.nested.is_empty())
    });
    let within = selected
        .iter()
        .map(|region| outlines[*region].segments())
        .collect::<Vec<_>>();
    if !has_whole_holes
        || !holds_corners(
            change,
            &sampled,
            &selected,
            (resolution.entities, work),
            tolerance,
        )
        || change.changes_beside(&within, tolerance) != Some(false)
        || (travel.operation == DesignExtrudeOperation::Join
            && copies_another_body(
                (&State::new(frame, before, tolerance), change),
                &sampled,
                &changed,
                tolerance,
            ))
    {
        return Ok(None);
    }
    let Some(ResolvedProfileSelection::Regions(regions)) =
        chosen_regions(&sampled, &selected, tolerance, work)
    else {
        return Ok(None);
    };
    let Some(measured) = areas_and_length(&regions, sketch, resolution) else {
        return Ok(None);
    };
    if !caps_cover(change, &changed, (&within, measured), tolerance) {
        return Ok(None);
    }
    let kept = selected
        .iter()
        .chain(&idle)
        .copied()
        .collect::<FastSet<_>>();
    let left = (0..sampled.len())
        .filter(|region| !kept.contains(region))
        .collect::<Vec<_>>();
    let left_points = left
        .iter()
        .map(|region| sample_point(&sampled, *region, &outlines[*region], tolerance))
        .collect::<Option<Vec<_>>>();
    let Some(left_points) = left_points else {
        return Ok(None);
    };
    let around_kept = curves_around(&sampled, kept.iter().copied());
    let left_curves = curves_around(&sampled, left)
        .difference(&around_kept)
        .map(|curve| (*curve).clone())
        .collect();
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions)
        .ok()
        .map(|profile| LoneRegions {
            profile,
            idle: idle.len(),
            left_points,
            left_curves,
        }))
}

/// Whether the planes along the Sketch that the step makes at one end of its
/// change lie over the changed regions alone and have their area. `within` are
/// the boundaries of these regions, and `area` and `around` their area and the
/// length of their boundaries.
fn caps_cover(
    change: &Change,
    changed: &[Picked],
    (within, (area, around)): (&[Vec<PlanarSegment>], (f64, f64)),
    tolerance: f64,
) -> bool {
    common_ends(changed, tolerance)
        .into_iter()
        .flatten()
        .filter_map(|height| caps_at(change, height, within, tolerance))
        .any(|(caps, edges)| (caps - area).abs() <= tolerance * (edges + around))
}

/// The low and the high end of the change, where the change over every read point
/// of the regions ends at one height.
fn common_ends(changed: &[Picked], tolerance: f64) -> [Option<f64>; 2] {
    let columns = changed
        .iter()
        .flat_map(|picked| &picked.columns)
        .map(|(_, spans)| Some([spans.first()?[0], spans.last()?[1]]))
        .collect::<Option<Vec<Span>>>()
        .unwrap_or_default();
    [0, 1].map(|end| {
        let height = columns.first()?[end];
        columns
            .iter()
            .all(|column| (column[end] - height).abs() <= tolerance)
            .then_some(height)
    })
}

/// The area of the planes along the Sketch that the step makes at `height`, and
/// the length of their edges. `None` when there is none, when one is not read,
/// or when one lies over a place off the regions `within`.
fn caps_at(
    change: &Change,
    height: f64,
    within: &[Vec<PlanarSegment>],
    tolerance: f64,
) -> Option<(f64, f64)> {
    let is_cap = |own: &Height| {
        matches!(own, Height::Plane { height: at, slope, .. }
            if (at - height).abs() <= tolerance
                && slope.iter().all(|rise| rise.abs() <= PERPENDICULAR_WALL))
    };
    let pieces = within.iter().map(Vec::len).sum::<usize>();
    let mut caps = None::<(f64, f64)>;
    for face in change.after.faces() {
        if !change.inserted.contains(&face.face) {
            continue;
        }
        let sheet = match &face.cover {
            Cover::Sheet(sheet) if is_cap(&sheet.height) => sheet,
            Cover::Unread {
                heights: Heights::Surface(own),
                ..
            } if is_cap(own) => return None,
            Cover::Sheet(_) | Cover::Half(_) | Cover::Unread { .. } => continue,
        };
        let compared = pieces
            .checked_add(sheet.pieces.len())?
            .checked_mul(sheet.middles.len())?;
        if !sheet.loose.is_empty() || compared > MAX_COLUMN_FACES {
            return None;
        }
        let mut beside = sheet
            .middles
            .iter()
            .filter_map(|piece| sides_of_middle(piece, SIDE_OFFSET * tolerance))
            .flat_map(|(left, right)| [left, right])
            .filter(|point| carrier_pieces_contain(&sheet.pieces, *point, tolerance));
        let is_within = |point: Point2| {
            within
                .iter()
                .any(|region| carrier_pieces_contain(region, point, tolerance))
        };
        if !beside.all(is_within) {
            return None;
        }
        let (own, edges) = area_within(&sheet.pieces, tolerance)?;
        let (area, length) = caps.unwrap_or_default();
        caps = Some((area + own, length + edges));
    }
    caps
}

/// The area of a face whose loops are `pieces`, one loop after another, and the
/// length of the loops. `None` when a loop does not close.
pub(super) fn area_within(pieces: &[PlanarSegment], tolerance: f64) -> Option<(f64, f64)> {
    let mut areas = Vec::new();
    let mut length = 0.0;
    let mut open = None::<(Point2, Point2, f64)>;
    for piece in pieces {
        let (start, end) = piece.ends();
        let (first, last, doubled) = open.take().unwrap_or((start, start, 0.0));
        if distance(last, start) > tolerance {
            return None;
        }
        let doubled = doubled + piece.doubled_area(first);
        length += piece.length();
        if distance(first, end) <= tolerance {
            areas.push(0.5 * doubled.abs());
        } else {
            open = Some((first, end, doubled));
        }
    }
    let outer = areas.iter().copied().max_by(f64::total_cmp)?;
    let holes = areas.iter().sum::<f64>() - outer;
    open.is_none().then_some((outer - holes, length))
}
