// SPDX-License-Identifier: Apache-2.0
//! The holes that a Cut makes in the face that it enters.

use std::collections::BTreeSet;

use super::growth::has_the_stored_pieces;
use super::{frame, holds_the_stored_loops, is_solid, Inputs, Shown, Step};
use crate::design::decode::operands::sketch_profiles::SketchlessProfile;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::profile_select::cap_regions::outline::{
    flat_face_top, heights_along, wall_runs_along,
};
use crate::design::profile_select::cap_regions::HistoricalTopologyIndex;
use crate::history::extrude_target::sole_target_ahead;
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::math::{Point3, Vector3};

/// The corners of a box with its edges along the model axes.
type Bounds = [Point3; 2];

impl Inputs<'_> {
    /// The profile of a Cut that makes the walls of whole holes and no other
    /// face. All holes start in one plane across the travel. A profile plane
    /// before that one gives the same Cut, and the plane itself is taken. A
    /// stored distance from that plane has to leave the body at the far ends of
    /// the holes.
    pub(super) fn mouths(
        &self,
        selection: &SketchlessProfile,
        extrusion: &Extrusion<'_>,
        step: &Step,
    ) -> Option<Shown> {
        let travel = &extrusion.travel;
        if travel.operation != DesignExtrudeOperation::Cut
            || travel.start != TravelStart::ProfilePlane
            || !is_solid(extrusion)
        {
            return None;
        }
        let length = match travel.sides {
            TravelSides::One(TravelEnd::ThroughAll | TravelEnd::Faces { .. }) => None,
            _ => Some(self.stored_length(extrusion, false)?),
        };
        let normal = selection.normal.unit()?;
        if matches!(travel.sides, TravelSides::One(TravelEnd::Faces { .. })) {
            // The target plane gives the direction of a one-sided travel to a
            // face, for both values of the stored byte.
            let sweep = normal.scale(travel.sign()?);
            return sole_target_ahead(sweep, travel, |sweep| {
                let ahead = sweep.dot(normal).signum();
                let shown = self.mouths_along(selection, step, normal, (ahead, None));
                shown.into_iter().collect()
            });
        }
        let ahead = length.or_else(|| travel.sign())?.signum();
        self.mouths_along(selection, step, normal, (ahead, length))
    }

    /// [`Inputs::mouths`] for a travel along `normal` times `ahead`.
    fn mouths_along(
        &self,
        selection: &SketchlessProfile,
        step: &Step,
        normal: Vector3,
        (ahead, length): (f64, Option<f64>),
    ) -> Option<Shown> {
        let direction = normal.scale(ahead);
        let index = HistoricalTopologyIndex::new(&step.after);
        let made = step
            .after
            .faces
            .iter()
            .copied()
            .filter(|face| !step.before.faces.contains(face))
            .collect::<BTreeSet<_>>();
        let entered = self.parallel_faces(&step.after, &index, &step.changed, normal, -ahead);
        let mut plane = None;
        let mut holes = Vec::new();
        let mut rings = Vec::new();
        for (face, height) in entered {
            let across = frame(normal, height)?;
            for (around, ring) in self.inner_loops(across, &index, face, &made)? {
                for edge in &ring {
                    let wall = (face, edge.edge);
                    if !wall_runs_along(&index, wall, direction, self.linear_tolerance)? {
                        return None;
                    }
                }
                let (first, _) = *plane.get_or_insert((height, across));
                if !self.level(first, height) {
                    return None;
                }
                holes.push(around);
                rings.push(ring.iter().map(|edge| edge.piece).collect::<Vec<_>>());
            }
        }
        let (height, frame) = plane?;
        if let Some(length) = length {
            let end = height * ahead + length.abs();
            if !self.leaves_the_body(step, &index, &holes, direction, end)? {
                return None;
            }
        }
        let walls = holes.into_iter().flatten().collect::<BTreeSet<_>>();
        if walls != made || !has_the_stored_pieces(&rings, &selection.groups) {
            return None;
        }
        let regions = rings.into_iter().map(|ring| vec![ring]).collect::<Vec<_>>();
        holds_the_stored_loops(&regions, &selection.groups, true).then_some(Shown {
            frame,
            regions,
            met: false,
        })
    }

    /// Whether a travel along `direction` to the height `end` reaches the far
    /// end of each of `holes` and meets no other face of the state behind it.
    /// `None` where a face has no known bounds and is no flat face that ends
    /// before the far end.
    fn leaves_the_body(
        &self,
        step: &Step,
        index: &HistoricalTopologyIndex<'_>,
        holes: &[BTreeSet<i64>],
        direction: Vector3,
        end: f64,
    ) -> Option<bool> {
        let tolerance = self.linear_tolerance;
        let history = &self.histories[step.history];
        let envelopes = history.face_envelopes(history.states().get(step.state)?)?;
        let rows = KeyedRows::new(&envelopes);
        let bounds = |face: i64| rows.sole(face).map(|row| [row.low, row.high]);
        for hole in holes {
            let far = hole
                .iter()
                .map(|wall| heights_along(index, *wall, direction))
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .fold(f64::NEG_INFINITY, |far, [_, high]| far.max(high));
            if far > end + tolerance {
                return Some(false);
            }
            let around = hole
                .iter()
                .map(|wall| bounds(*wall))
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .reduce(hull)?;
            let moved = around.map(|corner| corner.translated(direction, end - far));
            let swept = hull(around, moved);
            for face in step.after.faces.iter().filter(|face| !hole.contains(face)) {
                let Some(held) = bounds(*face) else {
                    if flat_face_top(index, *face, direction, tolerance)? <= far + tolerance {
                        continue;
                    }
                    return None;
                };
                let [low, high] = span(held, direction);
                if high > far + tolerance
                    && low < end - tolerance
                    && overlap(held, swept, tolerance)
                {
                    return Some(false);
                }
            }
        }
        Some(true)
    }
}

fn hull([low, high]: Bounds, [other_low, other_high]: Bounds) -> Bounds {
    [
        Point3::new(
            low.x.min(other_low.x),
            low.y.min(other_low.y),
            low.z.min(other_low.z),
        ),
        Point3::new(
            high.x.max(other_high.x),
            high.y.max(other_high.y),
            high.z.max(other_high.z),
        ),
    ]
}

/// The least and the greatest height along `direction` in a box.
fn span([low, high]: Bounds, direction: Vector3) -> [f64; 2] {
    [
        (low.x, high.x, direction.x),
        (low.y, high.y, direction.y),
        (low.z, high.z, direction.z),
    ]
    .into_iter()
    .map(|(low, high, along)| (low * along, high * along))
    .fold([0.0, 0.0], |[least, greatest], (one, other)| {
        [least + one.min(other), greatest + one.max(other)]
    })
}

/// Whether two boxes overlap by more than `tolerance` along each axis. A flat
/// box overlaps one that it cuts.
fn overlap([low, high]: Bounds, [other_low, other_high]: Bounds, tolerance: f64) -> bool {
    [
        (low.x, high.x, other_low.x, other_high.x),
        (low.y, high.y, other_low.y, other_high.y),
        (low.z, high.z, other_low.z, other_high.z),
    ]
    .into_iter()
    .all(|(low, high, other_low, other_high)| {
        low < other_high - tolerance && high > other_low + tolerance
    })
}
