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
use crate::design::feature_project::extrude::{extrude_profile, SketchPlacements};
use crate::design::scope_members::{Operands, ScopeGroups};
use cadmpeg_core::decode::unique_index;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

#[derive(Clone)]
pub(crate) struct Extrusion<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) feature: FeatureId,
    pub(crate) profile: ProfileRef,
    pub(crate) inferred: bool,
    pub(crate) travel: ExtrudeTravel,
    pub(crate) absent_curves: Option<AbsentProfileCurves>,
    /// The places of its component and of the component that holds its profile,
    /// when its sole profile group stores them.
    pub(crate) profile_places: Option<DesignProfilePlaces>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
}

#[derive(Clone)]
pub(crate) struct AbsentProfileCurves {
    pub(crate) identities: BTreeSet<u64>,
    pub(crate) tracked: Vec<TrackedCurve>,
}

pub(crate) struct Sources<'a> {
    pub(crate) timelines: &'a [DesignFeatureTimeline],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) parameters: &'a [DesignParameter],
}

pub(crate) fn read<'a>(
    ctx: &DecodeContext<'_>,
    scopes: &'a [DesignParameterScope],
    sources: &Sources<'_>,
) -> Result<Vec<Extrusion<'a>>, CodecError> {
    let authored = crate::design::features::ordinals(scopes, sources.timelines).positions;
    let parameters = unique_index(sources.parameters.iter().map(|parameter| {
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
    let groups = ScopeGroups::of(sources.groups);
    let faces = Operands::of(sources.faces);
    let mut placements = SketchPlacements::new();
    for placement in sources.placements {
        placements
            .entry((native_stream(&placement.id), placement.entity_id.as_str()))
            .or_insert(placement);
    }
    let mut extrusions = Vec::new();
    for scope in scopes {
        let stream = native_stream(&scope.id);
        let key = (
            stream.unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM),
            scope.record_index,
        );
        if scope.extrude_prologue().is_none() || !authored.contains_key(&key) {
            continue;
        }
        let own_groups = groups.of_scope(scope).iter().copied();
        let parameters = owned.get(&(stream, scope.record_index));
        let travel = extrude_travel::read(scope, own_groups, parameters.map_or(&[], Vec::as_slice));
        let profile = extrude_profile(ctx, scope, &groups, &faces, &placements)?;
        if let (Some(travel), Some(profile)) = (travel, profile) {
            extrusions.push(Extrusion {
                scope,
                feature: crate::record_ids::neutral_feature_id(scope),
                profile,
                inferred: false,
                travel,
                absent_curves: None,
                profile_places: None,
                properties: BTreeMap::new(),
            });
        }
    }
    Ok(extrusions)
}

#[cfg(test)]
mod tests;
