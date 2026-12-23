// SPDX-License-Identifier: Apache-2.0
//! The extrusions of a design, as their records state them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::design::profiles::ProfileRef;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;

use crate::design::decode::operands::tracked_curves::TrackedCurve;
use crate::design::extrude_travel::{self, ExtrudeTravel};
use crate::design::feature_project::extrude::extrude_profile;
use crate::ids::native_stream;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::collections::unique_values;

/// One extrusion. The resolvers narrow its profile to what the sketches and
/// the states of the design show that it selects.
#[derive(Clone)]
pub(crate) struct Extrusion<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) feature: FeatureId,
    pub(crate) profile: ProfileRef,
    /// Whether a resolver narrowed the profile under an assumption.
    pub(crate) inferred: bool,
    pub(crate) travel: ExtrudeTravel,
    /// Set when the stored profile names a curve that its Sketch lacks.
    pub(crate) absent_curves: Option<AbsentProfileCurves>,
    /// What the states show beside the profile.
    pub(crate) properties: BTreeMap<NonBlankString, String>,
}

/// What the records state about the curves that a stored profile names and
/// its Sketch does not hold.
#[derive(Clone)]
pub(crate) struct AbsentProfileCurves {
    /// Their primary identities.
    pub(crate) identities: BTreeSet<u64>,
    /// The curves that the tracked-results table of the extrusion names.
    pub(crate) tracked: Vec<TrackedCurve>,
}

/// The records of the extrusions of a design.
pub(crate) struct Sources<'a> {
    pub(crate) timelines: &'a [DesignFeatureTimeline],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) parameters: &'a [DesignParameter],
}

/// The extrusions that the timelines hold, where the records give their
/// prologue and their profile.
pub(crate) fn read<'a>(
    ctx: &DecodeContext<'_>,
    scopes: &'a [DesignParameterScope],
    sources: &Sources<'_>,
) -> Result<Vec<Extrusion<'a>>, CodecError> {
    let authored = crate::design::features::ordinals(scopes, sources.timelines).positions;
    let parameters = unique_values(sources.parameters.iter().map(|parameter| {
        let key = (native_stream(&parameter.id), parameter.record_index);
        (key, parameter)
    }));
    let mut owned = HashMap::<_, Vec<_>>::new();
    for owner in sources.owners {
        let stream = native_stream(owner.id());
        owned
            .entry((stream, owner.scope_record_index()))
            .or_default()
            .extend(
                parameters
                    .get(&(stream, owner.parameter_record_index()))
                    .copied()
                    .flatten(),
            );
    }
    let mut extrusions = Vec::new();
    for scope in scopes {
        let stream = native_stream(&scope.id);
        let key = (
            stream.unwrap_or(crate::ids::DEFAULT_STREAM),
            scope.record_index,
        );
        if scope.extrude_prologue().is_none() || !authored.contains_key(&key) {
            continue;
        }
        let groups = sources.groups.iter().filter(|group| {
            native_stream(&group.id) == stream && group.scope_record_index == scope.record_index
        });
        let parameters = owned.get(&(stream, scope.record_index));
        let travel = extrude_travel::read(scope, groups, parameters.map_or(&[], Vec::as_slice));
        let profile = extrude_profile(
            ctx,
            scope,
            sources.groups,
            sources.faces,
            sources.placements,
        )?;
        if let (Some(travel), Some(profile)) = (travel, profile) {
            extrusions.push(Extrusion {
                scope,
                feature: crate::record_ids::neutral_feature_id(scope),
                profile,
                inferred: false,
                travel,
                absent_curves: None,
                properties: BTreeMap::new(),
            });
        }
    }
    Ok(extrusions)
}

#[cfg(test)]
mod tests;
