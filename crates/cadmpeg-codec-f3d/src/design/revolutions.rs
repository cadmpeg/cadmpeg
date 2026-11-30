// SPDX-License-Identifier: Apache-2.0
//! The revolutions of a design, as their records state them.

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::features::profiles::PlanarProfileRef;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::PositiveAngle;
use cadmpeg_ir::sketches::{Sketch, SketchEntity};
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::units::UnitVector3;

use crate::design::feature_project::revolve::{face_axis, record_axis, runs_against, AxisSources};
use crate::ids::native_stream;
use crate::records::feature::path_features::{DesignRevolveConstruction, DesignRevolveTravel};
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;

/// One revolution. The resolvers fill its profile and direct its axis.
pub(crate) struct Revolution<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) stored: &'a DesignRevolveConstruction,
    /// The group that selects the profile.
    pub(crate) group: String,
    pub(crate) profile: Option<PlanarProfileRef>,
    pub(crate) axis: Option<AxisValue>,
}

/// The records of the revolutions of a design.
pub(crate) struct Sources<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) axes: AxisSources<'a>,
    pub(crate) body: (&'a [Face], &'a [Surface]),
}

/// The revolutions among `scopes` that one group gives a profile.
pub(crate) fn read<'a>(
    scopes: &'a [DesignParameterScope],
    sources: &Sources<'_>,
) -> Vec<Revolution<'a>> {
    let read = |scope: &'a DesignParameterScope| {
        let DesignScopePayload::Revolve(Some(stored)) = scope.payload() else {
            return None;
        };
        let sole = |role| {
            let mut held = sources.groups.iter().filter(|group| {
                native_stream(&group.id) == native_stream(&scope.id)
                    && group.scope_record_index == scope.record_index
                    && group.role() == role
            });
            let group = held.next()?;
            held.next().is_none().then_some(group)
        };
        Some(Revolution {
            scope,
            stored,
            group: sole(DesignOperandRole::PROFILE)?.id.clone(),
            profile: None,
            axis: sole(DesignOperandRole::ROLE_0X21).and_then(|group| axis(scope, group, sources)),
        })
    };
    scopes.iter().filter_map(read).collect()
}

fn axis(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    sources: &Sources<'_>,
) -> Option<AxisValue> {
    let [member] = group.members() else {
        return None;
    };
    match record_axis(scope, group, member.value, &sources.axes) {
        Some((axis, _)) => Some(axis),
        None => face_axis(
            scope,
            group,
            member.value,
            sources.axes.entities,
            sources.faces,
            sources.body,
            sources.axes.types,
        ),
    }
}

/// Direct each axis along the turn. A full turn from the profile has no
/// direction. Where the profile shows none, no axis is stated.
pub(crate) fn orient(
    revolutions: &mut [Revolution<'_>],
    sketches: &[Sketch],
    entities: &[SketchEntity],
    tolerances: (f64, f64),
) {
    for revolution in revolutions {
        let stored = revolution.stored;
        if stored.second_side.is_none()
            && matches!(stored.travel, DesignRevolveTravel::Angle(angle)
                if angle == PositiveAngle::FULL_TURN)
        {
            continue;
        }
        let Some(axis) = revolution.axis.take() else {
            continue;
        };
        let against = revolution.profile.as_ref().and_then(|profile| {
            let (PlanarProfileRef::Sketch(sketch)
            | PlanarProfileRef::SketchProfiles { sketch, .. }
            | PlanarProfileRef::SketchRegions { sketch, .. }
            | PlanarProfileRef::SketchEntities { sketch, .. }) = profile
            else {
                return None;
            };
            runs_against(
                axis.origin.get(),
                *axis.direction.as_raw(),
                sketches.iter().find(|held| held.id == *sketch)?,
                profile,
                entities,
                stored.reversed,
                tolerances,
            )
        });
        revolution.axis = against.and_then(|against| {
            Some(AxisValue {
                direction: if against {
                    let [x, y, z] = <[f64; 3]>::from(*axis.direction.negated().as_raw());
                    // Adding zero turns a negative zero into a plain zero.
                    UnitVector3::new(Vector3::new(x + 0.0, y + 0.0, z + 0.0))?
                } else {
                    axis.direction
                },
                ..axis
            })
        });
    }
}

#[cfg(test)]
mod tests;
