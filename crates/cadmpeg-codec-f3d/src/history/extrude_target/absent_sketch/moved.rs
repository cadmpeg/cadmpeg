// SPDX-License-Identifier: Apache-2.0
//! The face that an Extrude moves as a whole.

use super::floors::Swept;
use super::{frame, holds_the_stored_loops, is_solid, Inputs, Region, Shown, Step};
use crate::design::decode::operands::sketch_profiles::SketchlessProfile;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::Extrusion;
use crate::design::profile_select::cap_regions::outline::{is_wall, level_height};
use crate::design::profile_select::cap_regions::HistoricalTopologyIndex;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::math::Vector3;

/// The profile that a moved face shows.
pub(super) struct Moved {
    pub(super) shown: Shown,
    /// The signed distance of the face after the step from the profile plane,
    /// along the profile normal. For a face that leans within the linear
    /// tolerance, it is the middle of its heights.
    pub(super) end: f64,
}

/// The one face across the profile normal that a state has and the other state
/// lacks.
struct Level {
    outward: f64,
    height: f64,
    region: Region,
}

impl Inputs<'_> {
    /// The profile of a Join or a Cut that replaces one face by another one with
    /// its outline, at the stored distance or in the direction of a target. Each
    /// other face that the step makes or removes is a wall between the two, and
    /// no point of the body stays inside.
    pub(super) fn moved(
        &self,
        selection: &SketchlessProfile,
        extrusion: &Extrusion<'_>,
        step: &Step,
    ) -> Option<Moved> {
        let travel = &extrusion.travel;
        let gains = match travel.operation {
            DesignExtrudeOperation::Join => 1.0,
            DesignExtrudeOperation::Cut => -1.0,
            DesignExtrudeOperation::NewBody | DesignExtrudeOperation::Intersect => return None,
        };
        if !is_solid(extrusion) || selection.is_turned && selection.cached_faces.is_some() {
            return None;
        }
        let normal = selection.normal.unit()?;
        let to = self.sole_level((&step.after, &step.before), normal)?;
        let from = self.sole_level((&step.before, &step.after), normal)?;
        let moved = to.height - from.height;
        if to.outward * from.outward <= 0.0 || moved * to.outward * gains <= 0.0 {
            return None;
        }
        let start = match &travel.sides {
            TravelSides::One(TravelEnd::Distance { .. }) => {
                let length = self.stored_length(extrusion, false)?;
                if !self.level(length.abs(), moved.abs()) {
                    return None;
                }
                if length * moved > 0.0 {
                    from.height
                } else {
                    to.height
                }
            }
            TravelSides::One(TravelEnd::Faces { .. }) if travel.sign()? * moved > 0.0 => {
                from.height
            }
            _ => return None,
        };
        let regions = vec![from.region];
        if !self.same_outline(&regions, std::slice::from_ref(&to.region))
            || !holds_the_stored_loops(&regions, selection, true)
        {
            return None;
        }
        let profile = start - travel.start_height()?;
        let frame = frame(normal, profile)?;
        let swept = Swept {
            frame,
            regions: &regions,
            heights: [from.height, to.height],
            tolerance: self.linear_tolerance,
        };
        let is_whole = self.changes_points_in(&swept, &step.after, &step.before)
            && self.changes_points_in(&swept, &step.before, &step.after)
            && !step
                .after
                .point_positions
                .iter()
                .any(|row| swept.encloses(row.position));
        is_whole.then_some(Moved {
            shown: Shown {
                frame,
                regions,
                met: false,
            },
            end: to.height - profile,
        })
    }

    /// The one face across `normal` that `these` has and `those` lacks, where
    /// each other face that `these` has alone is a wall along `normal`. The end at
    /// a target can lean within the linear tolerance over the face. A face
    /// that takes the place of one in the same plane does not count.
    fn sole_level(
        &self,
        (these, those): (&AsmHistoricalTopology, &AsmHistoricalTopology),
        normal: Vector3,
    ) -> Option<Level> {
        let index = HistoricalTopologyIndex::new(these);
        let made = self.faces_alone((these, &index), those);
        let mut across = made.iter().filter_map(|face| {
            Some((
                *face,
                level_height(&index, *face, normal, self.linear_tolerance)?,
            ))
        });
        let (Some((face, height)), None) = (across.next(), across.next()) else {
            return None;
        };
        let outward = these.outward_normal(face)?.dot(normal);
        let walls = made.iter().filter(|made| **made != face);
        if !walls.copied().all(|wall| is_wall(&index, wall, normal)) {
            return None;
        }
        Some(Level {
            outward,
            height,
            region: self.region_of(frame(normal, height)?, &index, face)?,
        })
    }
}
