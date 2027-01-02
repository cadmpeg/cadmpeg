// SPDX-License-Identifier: Apache-2.0
//! The end face of a Join that the body bounds at a side.

use std::collections::BTreeSet;

use super::floors::Swept;
use super::{frame, holds_the_stored_loops, is_solid, outer_loop, Inputs, Region, Shown, Step};
use crate::design::decode::operands::sketch_profiles::SketchlessProfile;
use crate::design::extrusions::Extrusion;
use crate::design::profile_select::cap_regions::outline::{
    face_beside, outline, wall_runs_along, OutlineEdge,
};
use crate::design::profile_select::cap_regions::HistoricalTopologyIndex;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::math::Vector3;

/// The faces at one loop of an end face.
struct Around {
    /// Whether each wall runs on past the end face.
    runs_on: Vec<bool>,
    made: BTreeSet<i64>,
}

impl Inputs<'_> {
    /// The profile of a Join of lost faces that makes end faces in one plane and
    /// the walls back from them, and no other face. A wall that the body had and
    /// that runs on past the end bounds the outer loop where the profile can
    /// reach into the body. The Join of this profile is the stored one when each
    /// point that the step makes or removes lies between the end and the start
    /// plane, and no point of the body stays inside.
    pub(super) fn bounded_end(
        &self,
        selection: &SketchlessProfile,
        extrusion: &Extrusion<'_>,
        step: &Step,
    ) -> Option<Shown> {
        let travel = &extrusion.travel;
        if selection.cached_faces.is_none()
            || selection.is_turned
            || travel.operation != DesignExtrudeOperation::Join
            || !is_solid(extrusion)
        {
            return None;
        }
        let start = travel.start_height()?;
        let length = self.stored_length(extrusion, false)?;
        let normal = selection.normal.unit()?;
        let ahead = normal.scale(length.signum());
        let index = HistoricalTopologyIndex::new(&step.after);
        let made = self.made_faces(step, &index);
        let ends = self.parallel_faces(&step.after, &index, &made, normal, length.signum());
        let &(_, end) = ends.first()?;
        if !ends.iter().all(|(_, height)| self.level(*height, end)) {
            return None;
        }
        let walls = made
            .into_iter()
            .filter(|face| !ends.iter().any(|(held, _)| held == face))
            .collect::<BTreeSet<_>>();
        let frame = frame(normal, end - length - start)?;
        let mut met = BTreeSet::new();
        let mut regions = Vec::new();
        let mut is_bounded = false;
        for (face, _) in ends {
            let loops = outline(frame, &index, face, self.linear_tolerance)?;
            let outer = outer_loop(&loops)?;
            let mut region = Region::new();
            for (at, ring) in loops.iter().enumerate() {
                let around = self.around(&index, (face, ring.as_slice()), &walls, ahead)?;
                met.extend(around.made);
                let pieces = ring.iter().map(|edge| edge.piece).collect::<Vec<_>>();
                let bounds = around.runs_on.iter().any(|on| *on);
                if at == outer {
                    is_bounded |= bounds;
                    region.insert(0, pieces);
                } else if !bounds {
                    region.push(pieces);
                } else if !around.runs_on.iter().all(|on| *on) {
                    return None;
                }
            }
            regions.push(region);
        }
        if !is_bounded || met != walls || !holds_the_stored_loops(&regions, selection, true) {
            return None;
        }
        let swept = Swept {
            frame,
            regions: &regions,
            heights: [end, end - length],
            tolerance: self.linear_tolerance,
        };
        let is_whole = self.changes_points_in(&swept, &step.after, &step.before)
            && self.changes_points_in(&swept, &step.before, &step.after)
            && !step
                .after
                .point_positions
                .iter()
                .any(|row| swept.encloses(row.position));
        is_whole.then_some(Shown {
            frame,
            regions,
            met: false,
        })
    }

    /// The walls at `ring` of `face`. `None` where a face there is no wall
    /// along `ahead`, or where a wall that the step makes runs on.
    fn around(
        &self,
        index: &HistoricalTopologyIndex<'_>,
        (face, ring): (i64, &[OutlineEdge]),
        walls: &BTreeSet<i64>,
        ahead: Vector3,
    ) -> Option<Around> {
        let mut around = Around {
            runs_on: Vec::new(),
            made: BTreeSet::new(),
        };
        for edge in ring {
            let place = (face, edge.edge);
            let beside = face_beside(index, place)?;
            let runs_on = wall_runs_along(index, place, ahead, self.linear_tolerance)?;
            if walls.contains(&beside) {
                if runs_on {
                    return None;
                }
                around.made.insert(beside);
            }
            around.runs_on.push(runs_on);
        }
        Some(around)
    }
}
