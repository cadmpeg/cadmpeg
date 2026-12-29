// SPDX-License-Identifier: Apache-2.0
//! The holes that a Cut makes in the face that it enters.

use std::collections::BTreeSet;

use super::growth::has_the_stored_pieces;
use super::{
    frame, holds_the_stored_loops, is_solid_from_the_profile, outer_loop, Inputs, Shown, Step,
};
use crate::design::decode::operands::sketch_profiles::SketchlessProfile;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::Extrusion;
use crate::design::profile_select::cap_regions::outline::{face_beside, outline, wall_runs_along};
use crate::design::profile_select::cap_regions::HistoricalTopologyIndex;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;

impl Inputs<'_> {
    /// The profile of a Cut that runs through all or up to a face and makes the
    /// walls of whole holes and no other face. All holes start in one plane
    /// across the travel. A profile plane anywhere before that one gives the
    /// same Cut, and the plane itself is taken.
    pub(super) fn mouths(
        &self,
        selection: &SketchlessProfile,
        extrusion: &Extrusion<'_>,
        step: &Step,
    ) -> Option<Shown> {
        let travel = &extrusion.travel;
        if travel.operation != DesignExtrudeOperation::Cut
            || !matches!(
                travel.sides,
                TravelSides::One(TravelEnd::ThroughAll | TravelEnd::Faces { .. })
            )
            || !is_solid_from_the_profile(extrusion)
        {
            return None;
        }
        let normal = selection.normal.unit()?;
        let ahead = travel.sign()?;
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
        let mut walls = BTreeSet::new();
        let mut rings = Vec::new();
        for (face, height) in entered {
            let across = frame(normal, height)?;
            let loops = outline(across, &index, face, self.linear_tolerance)?;
            let outer = outer_loop(&loops)?;
            for (at, ring) in loops.iter().enumerate() {
                let around = ring
                    .iter()
                    .map(|edge| face_beside(&index, (face, edge.edge)))
                    .collect::<Option<BTreeSet<_>>>()?;
                if around.is_disjoint(&made) {
                    continue;
                }
                if at == outer || !around.is_subset(&made) {
                    return None;
                }
                for edge in ring {
                    let wall = (face, edge.edge);
                    if !wall_runs_along(&index, wall, direction, self.linear_tolerance)? {
                        return None;
                    }
                }
                let (first, _) = *plane.get_or_insert((height, across));
                if !self.level(first, height) {
                    return None;
                }
                walls.extend(around);
                rings.push(ring.iter().map(|edge| edge.piece).collect::<Vec<_>>());
            }
        }
        let (_, frame) = plane?;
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
}
