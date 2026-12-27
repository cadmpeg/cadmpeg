// SPDX-License-Identifier: Apache-2.0
//! The outlines of the regions of a Sketch, as lines, arcs and chords.

use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::planar::segment::PlanarSegment;
use cadmpeg_ir::math::Point2;

use super::super::{
    carrier_pieces_contain, distance, sides_of_middle, Aabb2, Sampled, SIDE_OFFSET,
};
use crate::design::geometry::{boundary_use_carrier, boundary_use_samples};
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::profiles::SketchProfileBoundaryUse;

/// The chords that stand for one use of a curve that is no line or arc.
const CHORDS: u32 = 64;
/// How much farther than the middle of its part a curve can lie from a chord.
const CHORD_SLACK: f64 = 4.0;

pub(super) type UseKey<'a> = (&'a SketchEntityId, u64, u64);

pub(super) fn use_key(use_: &SketchProfileBoundaryUse) -> UseKey<'_> {
    let [a, b] = use_.parameter_range.endpoints();
    (&use_.entity, a.min(b).to_bits(), a.max(b).to_bits())
}

/// One use of a curve on the boundary of a region.
pub(super) struct Side<'a> {
    pub(super) key: UseKey<'a>,
    /// One line or arc, or the chords of another curve.
    parts: Vec<PlanarSegment>,
    /// How far the curve can lie from its chords. Zero for a line or an arc.
    slack: f64,
    /// Whether the parts run in the direction of the curve.
    is_forward: bool,
}

impl<'a> Side<'a> {
    fn of(
        use_: &'a SketchProfileBoundaryUse,
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Result<Option<Self>, CodecError> {
        let (entities, work) = (resolution.entities, Some(resolution.profile_work));
        let key = use_key(use_);
        let [from, to] = use_.parameter_range.endpoints();
        let is_forward = from <= to;
        if let Some(carrier) = boundary_use_carrier(use_, entities, work) {
            return Ok(Some(Self {
                key,
                parts: vec![carrier],
                slack: 0.0,
                is_forward,
            }));
        }
        let points = boundary_use_samples(use_, entities, work, 2 * CHORDS, resolution.ctx)?;
        let Some(points) = points else {
            return Ok(None);
        };
        let mut parts = Vec::new();
        let mut apart = 0.0_f64;
        for ends in points.windows(3).step_by(2) {
            let [start, middle, end] = [ends[0], ends[1], ends[2]];
            let chord = PlanarSegment::Line { start, end };
            apart = apart.max(chord.distance(middle));
            parts.push(chord);
        }
        Ok((apart.is_finite() && !parts.is_empty()).then_some(Self {
            key,
            parts,
            slack: CHORD_SLACK * apart,
            is_forward,
        }))
    }

    /// The points on the two sides of the middle of the curve.
    fn beside_middle(&self, tolerance: f64) -> Option<(Point2, Point2)> {
        sides_of_middle(self.middle(), SIDE_OFFSET * (self.slack + tolerance))
    }

    /// Whether `area` lies on the left of the curve in its own direction.
    pub(super) fn has_on_left(&self, area: &Area, tolerance: f64) -> Option<bool> {
        let (first, second) = self.beside_middle(tolerance)?;
        // The first point lies on the left of a line and outside an arc.
        let is_first_left = match self.middle() {
            PlanarSegment::Line { .. } => true,
            PlanarSegment::Arc {
                start_angle,
                end_angle,
                ..
            } => end_angle < start_angle,
        };
        match [first, second].map(|point| area.holds(point, tolerance)) {
            [Some(true), Some(false)] => Some(is_first_left == self.is_forward),
            [Some(false), Some(true)] => Some(is_first_left != self.is_forward),
            _ => None,
        }
    }

    /// The parameter of the curve at the middle of its part.
    pub(super) fn middle_parameter(&self) -> f64 {
        let (_, low, high) = self.key;
        f64::midpoint(f64::from_bits(low), f64::from_bits(high))
    }

    pub(super) fn length(&self) -> f64 {
        self.parts
            .iter()
            .map(|part| match part {
                PlanarSegment::Line { start, end } => distance(*start, *end),
                PlanarSegment::Arc {
                    radius,
                    start_angle,
                    end_angle,
                    ..
                } => radius.get() * (end_angle - start_angle).abs(),
            })
            .sum()
    }

    /// The part of the curve at its middle.
    pub(super) fn middle(&self) -> &PlanarSegment {
        &self.parts[self.parts.len() / 2]
    }

    pub(super) fn distance(&self, point: Point2) -> f64 {
        self.parts
            .iter()
            .map(|part| part.distance(point))
            .fold(f64::INFINITY, f64::min)
    }
}

/// The boundary of one region with its holes.
pub(super) struct Outline<'a> {
    pub(super) sides: Vec<Side<'a>>,
}

impl Outline<'_> {
    pub(super) fn area(&self) -> Area {
        let mut area = Area {
            pieces: Vec::new(),
            loose: Vec::new(),
        };
        for side in &self.sides {
            area.pieces.extend_from_slice(&side.parts);
            if side.slack > 0.0 {
                area.loose
                    .extend(side.parts.iter().map(|part| (*part, side.slack)));
            }
        }
        area
    }
}

/// The area of a region.
pub(super) struct Area {
    pieces: Vec<PlanarSegment>,
    /// The chords in `pieces`, with the distance at which the curve can lie.
    loose: Vec<(PlanarSegment, f64)>,
}

impl Area {
    pub(super) fn bounds(&self) -> Aabb2 {
        self.pieces
            .iter()
            .map(|piece| Aabb2::from(piece.bounds()))
            .fold(Aabb2::EMPTY, Aabb2::union)
    }

    /// Whether the area holds a point. `None` beside a curve that is read as
    /// chords.
    pub(super) fn holds(&self, point: Point2, tolerance: f64) -> Option<bool> {
        let is_clear =
            |(chord, slack): &(PlanarSegment, f64)| chord.distance(point) > slack + tolerance;
        self.loose
            .iter()
            .all(is_clear)
            .then(|| carrier_pieces_contain(&self.pieces, point, tolerance))
    }

    pub(super) fn is_interior(&self, point: Point2, tolerance: f64) -> bool {
        self.holds(point, tolerance) == Some(true) && self.is_off_outline(point, tolerance)
    }

    pub(super) fn is_off_outline(&self, point: Point2, tolerance: f64) -> bool {
        self.pieces
            .iter()
            .all(|piece| piece.distance(point) > tolerance)
    }
}

/// The outline of each region. `None` when a curve has no points.
pub(super) fn outlines<'a>(
    sampled: &'a [Sampled<'a>],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Vec<Outline<'a>>>, CodecError> {
    let mut out = Vec::with_capacity(sampled.len());
    for (index, region) in sampled.iter().enumerate() {
        let mut sides = Vec::new();
        for ring in std::iter::once(index).chain(region.nested.iter().copied()) {
            for use_ in &sampled[ring].region.boundary {
                let Some(side) = Side::of(use_, resolution)? else {
                    return Ok(None);
                };
                sides.push(side);
            }
        }
        out.push(Outline { sides });
    }
    Ok(Some(out))
}

/// The points of `region` that are read, and the points beside it that lie in
/// no region.
pub(super) fn probes<'a>(
    region: &Sampled<'_>,
    outline: &Outline<'a>,
    uses: &HashMap<UseKey<'a>, Option<()>>,
    tolerance: f64,
) -> (Vec<Point2>, Vec<Point2>) {
    let area = outline.area();
    let mut inside = Vec::new();
    if area.holds(region.point, tolerance) == Some(true) {
        inside.push(region.point);
    }
    let mut outside = Vec::new();
    for side in &outline.sides {
        let Some((left, right)) = side.beside_middle(tolerance) else {
            continue;
        };
        let (inner, outer) = match [left, right].map(|point| area.holds(point, tolerance)) {
            [Some(true), Some(false)] => (left, right),
            [Some(false), Some(true)] => (right, left),
            _ => continue,
        };
        inside.push(inner);
        if uses.get(&side.key) == Some(&Some(())) {
            outside.push(outer);
        }
    }
    (inside, outside)
}
