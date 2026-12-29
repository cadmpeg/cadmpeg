// SPDX-License-Identifier: Apache-2.0
//! The loops in which the walls of a drafted extrusion meet the body.

use std::collections::BTreeSet;

use super::growth::has_the_stored_pieces;
use super::{frame, holds_the_stored_loops, is_solid, Inputs, Shown, Step};
use crate::design::decode::operands::sketch_profiles::SketchlessProfile;
use crate::design::extrusions::Extrusion;
use crate::design::profile_select::cap_regions::outline::heights_along;
use crate::design::profile_select::cap_regions::HistoricalTopologyIndex;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;

impl Inputs<'_> {
    /// The profile of a drafted Join or Cut that makes walls and end faces and
    /// no other face. The end faces give the plane that the extrusion starts
    /// in. Its section there has the size of the profile, and the walls meet a
    /// face of the body along it.
    pub(super) fn feet(
        &self,
        selection: &SketchlessProfile,
        extrusion: &Extrusion<'_>,
        step: &Step,
    ) -> Option<Shown> {
        let travel = &extrusion.travel;
        if !is_solid(extrusion) {
            return None;
        }
        let offset = travel.start_height()?;
        let length = self.stored_length(extrusion, true)?;
        let ahead = length.signum();
        let outward = match travel.operation {
            DesignExtrudeOperation::Join => ahead,
            DesignExtrudeOperation::Cut => -ahead,
            DesignExtrudeOperation::NewBody | DesignExtrudeOperation::Intersect => return None,
        };
        let normal = selection.normal.unit()?;
        let index = HistoricalTopologyIndex::new(&step.after);
        let mut walls = step
            .after
            .faces
            .iter()
            .copied()
            .filter(|face| !step.before.faces.contains(face))
            .collect::<BTreeSet<_>>();
        let across = self.parallel_faces(&step.after, &index, &step.changed, normal, outward);
        let (ends, held) = across
            .into_iter()
            .partition::<Vec<_>, _>(|(face, _)| walls.contains(face));
        let &(_, end) = ends.first()?;
        if !ends.iter().all(|(_, height)| self.level(*height, end)) {
            return None;
        }
        for (face, _) in &ends {
            walls.remove(face);
        }
        let start = end - length;
        for wall in &walls {
            let [low, high] = heights_along(&index, *wall, normal)?;
            if !self.level(low, start.min(end)) || !self.level(high, start.max(end)) {
                return None;
            }
        }
        let section = frame(normal, start)?;
        let mut met = BTreeSet::new();
        let mut rings = Vec::new();
        for (face, _) in held.iter().filter(|(_, height)| self.level(*height, start)) {
            for (around, ring) in self.inner_loops(section, &index, *face, &walls)? {
                met.extend(around);
                rings.push(ring.iter().map(|edge| edge.piece).collect::<Vec<_>>());
            }
        }
        if met != walls
            || rings.len() != ends.len()
            || !has_the_stored_pieces(&rings, &selection.groups)
        {
            return None;
        }
        let regions = rings.into_iter().map(|ring| vec![ring]).collect::<Vec<_>>();
        holds_the_stored_loops(&regions, &selection.groups, true).then_some(Shown {
            frame: frame(normal, start - offset)?,
            regions,
            met: false,
        })
    }
}
