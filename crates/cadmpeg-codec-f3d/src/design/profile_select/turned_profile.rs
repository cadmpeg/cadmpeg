// SPDX-License-Identifier: Apache-2.0
//! The profile and the axis of a Revolve whose selections state none, from the
//! new body that its full turn makes, or its profile from the material that the
//! full turn joins to an older body.

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::swept_selection::DesignAxisSense;
use cadmpeg_ir::report::loss::LossNote;

use super::cap_regions::turned::{axis_of_new_bodies, turned_regions, Turn};
use super::{
    histories_of_scope, states_of_scope, ScopedExtrudeProfileResolution, SketchProfileResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::revolutions::Revolution;

/// Give `revolution` the axis of its new body when its axis selection states
/// none, and return the regions that the new faces show when `profile` is a native
/// pick in a Sketch, with the loss that states the reading. A Revolve with an
/// operand in another component has neither.
pub(super) fn read(
    revolution: &mut Revolution<'_>,
    profile: &ProfileRef,
    resolution: &SketchProfileResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<(PlanarProfileRef, LossNote)>, CodecError> {
    let (scope, stored) = (revolution.scope, revolution.stored);
    let turn = match stored.operation {
        DesignExtrudeOperation::NewBody => Turn::NewBody,
        DesignExtrudeOperation::Join => Turn::Join,
        _ => return Ok(None),
    };
    if revolution.elsewhere || stored.solid == Some(false) || !stored.turns_full() {
        return Ok(None);
    }
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let Some(states) = states_of_scope(scope, histories) else {
        return Ok(None);
    };
    let scoped = ScopedExtrudeProfileResolution {
        histories,
        ..scoped
    };
    if turn == Turn::NewBody && revolution.axis.is_none() {
        revolution.axis = axis_of_new_bodies(scoped, states);
        revolution.axis_sense = revolution.axis.as_ref().map(|_| DesignAxisSense::NewBody);
    }
    let (ProfileRef::Planar(PlanarProfileRef::SketchSelection { sketch, .. }), Some(axis)) =
        (profile, revolution.axis.as_ref())
    else {
        return Ok(None);
    };
    let Some(sketch) = resolution
        .paths
        .sketches
        .iter()
        .find(|held| held.id == *sketch)
    else {
        return Ok(None);
    };
    let work = scoped.profile_work;
    let counts = work.counts();
    let shown = turned_regions(sketch, scoped, states, axis, turn)?;
    work.finish_selection();
    work.name_counted(&scope.id, counts);
    Ok(shown.map(|shown| {
        let feature = crate::record_ids::neutral_feature_id(scope);
        let reading = match turn {
            Turn::NewBody => "the new body of its full turn: the only regions of the Sketch on one side of the axis whose outline equals the curves that sweep the faces of the body",
            Turn::Join => "the material that its full turn joins: the only regions of the Sketch on one side of the axis whose outline equals the curves that sweep the new faces and the covered parts of older faces",
        };
        let loss = crate::loss::F3dLossCode::FeatureProfileTransitionRegionAssumed
            .note(format!(
                "Feature {feature} takes its profile from {reading} (DR-4294)."
            ))
            .with_entity(feature.as_str());
        (shown, loss)
    }))
}
