// SPDX-License-Identifier: Apache-2.0
//! The extrusions of a design, as their records state them.

use std::collections::{BTreeMap, HashMap};

use crate::design::profiles::ProfileRef;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::{
    design::ids::FeatureId,
    features::{Feature, FeatureDefinition, FeatureOperation},
};

use crate::design::extrude_travel::{self, ExtrudeTravel};
use crate::design::feature_project::extrude::extrude_profile;
use crate::design::feature_project::scope_order::authored_scope_ordinals_per_stream;
use crate::design::unique;
use crate::ids::native_stream;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;

/// One extrusion. The resolvers narrow its profile to what the sketches and
/// the states of the design show that it selects.
pub(crate) struct Extrusion<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) feature: FeatureId,
    pub(crate) profile: ProfileRef,
    /// Whether a resolver narrowed the profile under an assumption.
    pub(crate) inferred: bool,
    pub(crate) travel: ExtrudeTravel,
    /// What the states show beside the profile.
    pub(crate) properties: BTreeMap<NonBlankString, String>,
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
    let authored = authored_scope_ordinals_per_stream(scopes, sources.timelines)?;
    let parameters = unique(sources.parameters.iter().map(|parameter| {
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
                feature: crate::ids::neutral_feature_id(scope),
                profile,
                inferred: false,
                travel,
                properties: BTreeMap::new(),
            });
        }
    }
    Ok(extrusions)
}

/// Copy the profiles of `extrusions` to the features of the v10 arena.
pub(crate) fn arena(
    features: &mut [Feature],
    extrusions: &[Extrusion<'_>],
) -> Result<(), CodecError> {
    let by_scope = extrusions
        .iter()
        .map(|extrusion| (extrusion.scope.id.as_str(), extrusion))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let Some(extrusion) = feature
            .native_ref
            .as_deref()
            .and_then(|scope| by_scope.get(scope))
        else {
            continue;
        };
        let copy = extrusion.profile.arena(&extrusion.feature)?;
        let mut copied = false;
        feature.evaluation.edit(|definition, _| {
            if let FeatureDefinition::Operation(FeatureOperation::Extrude { profile, .. }) =
                definition
            {
                *profile = copy;
                copied = true;
            }
        });
        if copied {
            for (key, value) in &extrusion.properties {
                feature
                    .source_properties
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
