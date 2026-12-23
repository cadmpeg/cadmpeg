// SPDX-License-Identifier: Apache-2.0
//! The faces that limit extrusions, where a current plane shows them.

use std::collections::HashMap;

use crate::design::face_resolve::FaceSelection;
use cadmpeg_core::CodecError;

use super::extrude_target::Targets;
use super::face_selections::extrude_selection_state;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{
    extrude_start_plane_candidate, extrude_target_plane_candidate, retain_face_operand_resolution,
    selected_limit, ExtrudeFaceResolution,
};
use crate::design::sketches::Sketch;
use crate::history_records::AsmHistory;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;
use cadmpeg_core::collections::unique_values;

pub(crate) struct Inputs<'a> {
    pub(crate) resolution: ExtrudeFaceResolution<'a>,
    /// What the groups select that stored caps decide.
    pub(crate) targets: &'a Targets,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
}

/// State on the operands of each start and end group that selects no face yet
/// the face that a plane shows.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    sketches: &[Sketch],
    inputs: &mut Inputs<'_>,
) -> Result<(), CodecError> {
    let groups = inputs.resolution.groups;
    let groups = unique_values(groups.iter().map(|group| (group.id.as_str(), group)));
    let held = |id: &str, role| {
        let group = groups.get(id).copied().flatten()?;
        (group.extrude_face_role() == Some(role)).then_some(group)
    };
    for extrusion in extrusions {
        let Some(sketch) = extrusion
            .profile
            .planar()
            .and_then(|planar| planar.sketch())
            .and_then(|id| sketches.iter().find(|sketch| sketch.id == *id))
        else {
            continue;
        };
        if let TravelStart::Faces { group, .. } = &extrusion.travel.start {
            if let Some(group) = held(group, DesignExtrudeFaceRole::Start) {
                if unselected(extrusion, group, inputs)? {
                    if let Some(face) =
                        extrude_start_plane_candidate(group, &inputs.resolution, sketch)
                    {
                        retain_face_operand_resolution(group, inputs.resolution.operands, &face);
                    }
                }
            }
        }
        let ends = match &extrusion.travel.sides {
            TravelSides::One(end) => vec![(end, 1.0)],
            TravelSides::Two(first, second) => vec![(first, 1.0), (second, -1.0)],
            TravelSides::Symmetric(_) | TravelSides::Unread => Vec::new(),
        };
        let Some(sign) = extrusion.travel.sign() else {
            continue;
        };
        for (end, side) in ends {
            let TravelEnd::Faces { group, .. } = end else {
                continue;
            };
            let Some(group) = held(group, DesignExtrudeFaceRole::Termination) else {
                continue;
            };
            if !unselected(extrusion, group, inputs)? {
                continue;
            }
            let sweep = sketch.frame.normal.get().scale(sign * side);
            let origin = sketch.frame.origin.get();
            if let Some(face) =
                extrude_target_plane_candidate(group, &inputs.resolution, origin, sweep)
            {
                retain_face_operand_resolution(group, inputs.resolution.operands, &face);
            }
        }
    }
    Ok(())
}

/// Whether neither the stored caps nor the operands of `group` show the faces
/// that it selects.
fn unselected(
    extrusion: &Extrusion<'_>,
    group: &DesignConstructionOperandGroup,
    inputs: &Inputs<'_>,
) -> Result<bool, CodecError> {
    let scope = extrusion.scope;
    if let Some(target) = inputs
        .targets
        .get(&scope.id)
        .filter(|target| target.group == group.id)
    {
        return Ok(target.face.is_none());
    }
    let mut selection = selected_limit(scope, group, inputs.resolution.operands)?;
    if let Some(state) = extrude_selection_state(scope, inputs.scope_histories, inputs.histories) {
        let history = &inputs.histories[state.history];
        let transition = history.states()[state.state].transition.as_ref();
        if let Some(transition) = transition.filter(|_| {
            history
                .topology(&history.states()[state.previous])
                .is_some()
        }) {
            super::selection::bind_face_selection(
                &mut selection,
                scope,
                inputs.resolution.groups,
                inputs.resolution.operands,
                &transition.topology.faces.updated,
            );
        }
    }
    Ok(matches!(selection, FaceSelection::Native(_)))
}

#[cfg(test)]
mod tests;
