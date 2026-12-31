// SPDX-License-Identifier: Apache-2.0
//! The faces that limit extrusions, where a current plane shows them.

use crate::design::scope_histories::ScopeHistories;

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
use cadmpeg_core::decode::unique_index;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole;

pub(crate) struct Inputs<'a> {
    pub(crate) resolution: ExtrudeFaceResolution<'a>,
    pub(crate) targets: &'a Targets,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
}

pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    sketches: &[Sketch],
    inputs: &mut Inputs<'_>,
) -> Result<(), CodecError> {
    let groups = inputs.resolution.groups;
    let groups = unique_index(groups.iter().map(|group| (group.id.as_str(), group)));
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
            let along =
                |sweep| extrude_target_plane_candidate(group, &inputs.resolution, origin, sweep);
            // The target plane gives the direction of a one-sided travel.
            let face = along(sweep).or_else(|| {
                matches!(extrusion.travel.sides, TravelSides::One(_))
                    .then(|| along(sweep.scale(-1.0)))
                    .flatten()
            });
            if let Some(face) = face {
                retain_face_operand_resolution(group, inputs.resolution.operands, &face);
            }
        }
    }
    Ok(())
}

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
    let operands = inputs.resolution.places.list(inputs.resolution.operands);
    let mut selection = selected_limit(scope, group, &operands)?;
    if let Some(state) = extrude_selection_state(
        scope,
        inputs.scope_histories.of(&scope.id),
        inputs.histories,
    ) {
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
                &operands,
                &transition.topology.faces.updated,
            );
        }
    }
    Ok(matches!(selection, FaceSelection::Native(_)))
}

#[cfg(test)]
mod tests;
