// SPDX-License-Identifier: Apache-2.0
//! The faces that limit extrusions, where a current plane shows them.

use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::features::extents::{ExtrudeExtent, ExtrudeSide, ExtrudeStart, LinearTermination};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::topology::Face;

use super::extrude_start_offset::{along_travel, travel};
use super::extrude_target::Targets;
use super::face_selections::extrude_selection_state;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{
    extrude_start_plane_candidate, extrude_target_plane_candidate, model_face_outward,
    retain_face_operand_resolution, selected_limit, ExtrudeFaceResolution,
};
use crate::design::sketches::Sketch;
use crate::design::unique;
use crate::history_records::AsmHistory;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;

pub(crate) struct Inputs<'a> {
    pub(crate) resolution: ExtrudeFaceResolution<'a>,
    /// What the groups select that stored caps decide.
    pub(crate) targets: &'a Targets,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
}

/// State on the operands of each start and end group that selects no face yet
/// the face that a plane shows. Returns these faces by group.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    sketches: &[Sketch],
    inputs: &mut Inputs<'_>,
) -> Result<HashMap<String, FaceId>, CodecError> {
    let groups = inputs.resolution.groups;
    let groups = unique(groups.iter().map(|group| (group.id.as_str(), group)));
    let held = |id: &str, role| {
        let group = groups.get(id).copied().flatten()?;
        (group.extrude_face_role() == Some(role)).then_some(group)
    };
    let mut bound = HashMap::new();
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
                        inputs.retain(group, face, &mut bound);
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
                inputs.retain(group, face, &mut bound);
            }
        }
    }
    Ok(bound)
}

impl Inputs<'_> {
    fn retain(
        &mut self,
        group: &DesignConstructionOperandGroup,
        face: FaceId,
        bound: &mut HashMap<String, FaceId>,
    ) {
        if retain_face_operand_resolution(group, self.resolution.operands, &face) {
            bound.insert(group.id.clone(), face);
        }
    }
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

/// Copy the faces of `bound` to the features of the v10 arena.
pub(crate) fn arena(
    features: &mut [Feature],
    bound: &HashMap<String, FaceId>,
    sketches: &[Sketch],
    (faces, surfaces): (&[Face], &[Surface]),
    angular_tolerance: f64,
) {
    let resolved = |selection: &FaceSelection| {
        let FaceSelection::Native(native) = selection else {
            return None;
        };
        let face = bound.get(native)?;
        Some((
            face,
            FaceSelection::Resolved {
                faces: vec![face.clone()],
                native: native.clone(),
            },
        ))
    };
    let end = |side: &mut ExtrudeSide| {
        if let LinearTermination::ToFace { face, .. } = &mut side.termination {
            if let Some((_, selection)) = resolved(face) {
                *face = selection;
            }
        }
    };
    for feature in features {
        feature.evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::Extrude {
                profile,
                direction,
                start,
                extent,
                ..
            }) = definition
            else {
                return;
            };
            if let ExtrudeStart::FromFace { face, offset } = start {
                if let Some((held, selection)) = resolved(face) {
                    let along = offset.and_then(|stored| {
                        along_travel(
                            stored,
                            model_face_outward(held, faces, surfaces)?,
                            travel(profile, direction, sketches)?,
                            angular_tolerance,
                        )
                    });
                    *offset = along.or(*offset);
                    *face = selection;
                }
            }
            match extent {
                ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } => end(side),
                ExtrudeExtent::TwoSided { first, second } => {
                    end(first);
                    end(second);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
