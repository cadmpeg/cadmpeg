// SPDX-License-Identifier: Apache-2.0
//! The floor of a Cut that leaves the body at a side.

use std::collections::BTreeSet;

use super::{frame, holds_the_stored_loops, is_solid, outer_loop, Inputs, Region, Shown, Step};
use crate::design::decode::operands::sketch_profiles::SketchlessProfile;
use crate::design::extrusions::Extrusion;
use crate::design::profile_select::cap_regions::outline::{
    face_beside, outline, plane, wall_runs_along, within,
};
use crate::design::profile_select::cap_regions::HistoricalTopologyIndex;
use crate::design::sketches::SketchFrame;
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// The part of space between the end face of an Extrude and the plane that it
/// starts in.
pub(super) struct Swept<'a> {
    pub(super) frame: SketchFrame,
    pub(super) regions: &'a [Region],
    /// The heights of the end face and of the start plane along the normal.
    pub(super) heights: [f64; 2],
    pub(super) tolerance: f64,
}

impl Swept<'_> {
    fn holds(&self, point: Point3) -> bool {
        let place = self.frame.project(point);
        self.reaches(point, self.tolerance)
            && self
                .regions
                .iter()
                .any(|region| within(place, region) || self.meets(place, region))
    }

    /// Whether `point` lies inside, away from each bound.
    pub(super) fn encloses(&self, point: Point3) -> bool {
        let place = self.frame.project(point);
        self.reaches(point, -self.tolerance)
            && self
                .regions
                .iter()
                .any(|region| within(place, region) && !self.meets(place, region))
    }

    fn reaches(&self, point: Point3, margin: f64) -> bool {
        let height = point
            .vector_from(super::ORIGIN)
            .dot(self.frame.normal.get());
        let [end, start] = self.heights;
        height >= end.min(start) - margin && height <= end.max(start) + margin
    }

    fn meets(&self, place: Point2, region: &Region) -> bool {
        region
            .iter()
            .flatten()
            .any(|piece| piece.distance(place) <= self.tolerance)
    }
}

impl Inputs<'_> {
    /// The profile of a Cut that makes a floor and the walls on it and no other
    /// face. An edge of the floor lies at such a wall, or at a flat face of the
    /// body, where the floor ends. An edge of a hole can also lie at a wall that
    /// the body had above the floor. The Cut of this profile is the stored one
    /// when each point that the step makes or removes lies between the floor and
    /// the plane that the Cut starts in.
    pub(super) fn floors(
        &self,
        selection: &SketchlessProfile,
        extrusion: &Extrusion<'_>,
        step: &Step,
    ) -> Option<Shown> {
        let travel = &extrusion.travel;
        if travel.operation != DesignExtrudeOperation::Cut || !is_solid(extrusion) {
            return None;
        }
        let start = travel.start_height()?;
        let length = self.stored_length(extrusion, false)?;
        let normal = selection.normal.unit()?;
        let ahead = normal.scale(length.signum());
        let index = HistoricalTopologyIndex::new(&step.after);
        let made = self.made_faces(step, &index);
        let floors = self.parallel_faces(&step.after, &index, &made, normal, -length.signum());
        let &(_, floor) = floors.first()?;
        if !floors.iter().all(|(_, height)| self.level(*height, floor)) {
            return None;
        }
        let walls = made
            .iter()
            .copied()
            .filter(|face| !floors.iter().any(|(held, _)| held == face))
            .collect::<BTreeSet<_>>();
        let frame = frame(normal, floor - length - start)?;
        let mut met = BTreeSet::new();
        let mut regions = Vec::new();
        for (face, _) in floors {
            let loops = outline(frame, &index, face, self.linear_tolerance)?;
            let outer = outer_loop(&loops)?;
            let mut region = Region::new();
            for (at, ring) in loops.iter().enumerate() {
                for edge in ring {
                    let place = (face, edge.edge);
                    let beside = face_beside(&index, place)?;
                    if walls.contains(&beside) {
                        if wall_runs_along(&index, place, ahead, self.linear_tolerance)? {
                            return None;
                        }
                        met.insert(beside);
                        continue;
                    }
                    if made.contains(&beside) {
                        return None;
                    }
                    if at != outer {
                        if wall_runs_along(&index, place, ahead, self.linear_tolerance)? {
                            return None;
                        }
                        continue;
                    }
                    plane(&index, beside)?;
                }
                let pieces = ring.iter().map(|edge| edge.piece).collect::<Vec<_>>();
                if at == outer {
                    region.insert(0, pieces);
                } else {
                    region.push(pieces);
                }
            }
            regions.push(region);
        }
        if met != walls || !holds_the_stored_loops(&regions, selection, true) {
            return None;
        }
        let swept = Swept {
            frame,
            regions: &regions,
            heights: [floor, floor - length],
            tolerance: self.linear_tolerance,
        };
        let is_whole = self.changes_points_in(&swept, &step.after, &step.before)
            && self.changes_points_in(&swept, &step.before, &step.after);
        is_whole.then_some(Shown {
            frame,
            regions,
            met: false,
        })
    }

    /// The faces that `step` makes, as [`Self::faces_alone`] tells them.
    pub(super) fn made_faces(&self, step: &Step, index: &HistoricalTopologyIndex<'_>) -> Vec<i64> {
        self.faces_alone((&step.after, index), &step.before)
    }

    /// The faces of `these` that `those` does not hold, without the ones that
    /// take the place of a face in the same plane.
    pub(super) fn faces_alone(
        &self,
        (these, index): (&AsmHistoricalTopology, &HistoricalTopologyIndex<'_>),
        those: &AsmHistoricalTopology,
    ) -> Vec<i64> {
        let other = HistoricalTopologyIndex::new(those);
        let gone = those
            .faces
            .iter()
            .copied()
            .filter(|face| !these.faces.contains(face))
            .filter_map(|face| outward_plane(those, &other, face))
            .collect::<Vec<_>>();
        these
            .faces
            .iter()
            .copied()
            .filter(|face| !those.faces.contains(face))
            .filter(|face| {
                let replaces = outward_plane(these, index, *face).is_some_and(|(origin, axis)| {
                    gone.iter().any(|(held, other)| {
                        super::super::aligned(axis, *other, self.angular_tolerance)
                            && axis.dot(*other) > 0.0
                            && self.level(origin.vector_from(*held).dot(*other), 0.0)
                    })
                });
                !replaces
            })
            .collect()
    }

    /// Whether each point that `step` makes or removes lies over the regions of
    /// `shown`, between the `ends` of the travel from the profile plane.
    pub(super) fn is_whole_cut(&self, shown: &Shown, step: &Step, ends: [f64; 2]) -> bool {
        let origin = shown.frame.origin.get().vector_from(super::ORIGIN);
        let plane = origin.dot(shown.frame.normal.get());
        let swept = Swept {
            frame: shown.frame,
            regions: &shown.regions,
            heights: ends.map(|end| plane + end),
            tolerance: self.linear_tolerance,
        };
        self.changes_points_in(&swept, &step.after, &step.before)
            && self.changes_points_in(&swept, &step.before, &step.after)
    }

    /// Whether `swept` holds each point of `these` that `those` lacks.
    pub(super) fn changes_points_in(
        &self,
        swept: &Swept<'_>,
        these: &AsmHistoricalTopology,
        those: &AsmHistoricalTopology,
    ) -> bool {
        let rows = KeyedRows::new(&those.point_positions);
        let same = |left: Point3, right: Point3| left.distance(right) <= self.linear_tolerance;
        these.point_positions.iter().all(|row| {
            rows.sole(row.point)
                .is_some_and(|held| same(held.position, row.position))
                || swept.holds(row.position)
                || those
                    .point_positions
                    .iter()
                    .any(|held| same(held.position, row.position))
        })
    }
}

/// A point of the plane of `face`, and the normal that points out of its body.
fn outward_plane(
    topology: &AsmHistoricalTopology,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
) -> Option<(Point3, Vector3)> {
    let (origin, _) = plane(index, face)?;
    Some((origin, topology.outward_normal(face)?.unit()?))
}
