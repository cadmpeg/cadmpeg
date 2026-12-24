// SPDX-License-Identifier: Apache-2.0
//! The revolutions of a design, as their records state them.

use crate::design::profiles::PlanarProfileRef;
use crate::design::sketches::SketchEntity;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::math::{Point3, Vector3};

use cadmpeg_ir::topology::Face;
use cadmpeg_ir::units::UnitVector3;

use crate::design::feature_project::revolve::{
    face_axis, leans_against, record_axis, runs_against, AxisSources,
};
use crate::design::profile_select::named_curves::named_curves;
use crate::design::profile_select::SketchProfileResolution;
use crate::ids::native_stream;
use crate::records::feature::path_features::DesignRevolveConstruction;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::feature::swept_selection::DesignAxisSense;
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
    /// Whether a resolver filled the profile under an assumption.
    pub(crate) inferred: bool,
    pub(crate) axis: Option<AxisValue>,
    /// What the direction of the axis is assumed from.
    pub(crate) axis_sense: Option<DesignAxisSense>,
    /// Whether the axis runs against the turn, as the plane and the boundary
    /// of a planar face profile show.
    pub(crate) face_against: Option<bool>,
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
            inferred: false,
            axis: sole(DesignOperandRole::ROLE_0X21).and_then(|group| axis(scope, group, sources)),
            axis_sense: None,
            face_against: None,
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

/// Give each revolution that has no profile yet the planar faces of its
/// preceding state that its profile group selects.
pub(crate) fn bind_face_profiles(
    revolutions: &mut [Revolution<'_>],
    groups: &[DesignConstructionOperandGroup],
    faces: &[DesignFaceOperand],
) {
    for revolution in revolutions {
        if revolution.profile.is_some() {
            continue;
        }
        let Some(group) = groups.iter().find(|group| group.id == revolution.group) else {
            continue;
        };
        revolution.profile =
            crate::design::face_resolve::group_faces(revolution.scope, group, faces).and_then(
                |(state, slots)| {
                    PlanarProfileRef::historical_faces(state, slots, vec![group.id.clone()]).ok()
                },
            );
    }
}

/// Direct each axis along the turn. A full turn from the profile has no
/// direction. Where the profile shows no side of the axis, the direction is
/// assumed.
pub(crate) fn orient(
    revolutions: &mut [Revolution<'_>],
    groups: &[DesignConstructionOperandGroup],
    resolution: &SketchProfileResolution<'_>,
) {
    let tolerances = (resolution.linear_tolerance, resolution.angular_tolerance);
    for revolution in revolutions {
        let stored = revolution.stored;
        if stored.turns_full() {
            continue;
        }
        let Some(axis) = revolution.axis.take() else {
            continue;
        };
        let against = revolution
            .profile
            .as_ref()
            .and_then(|profile| {
                let sketch = profile.sketch()?;
                runs_against(
                    axis.origin.get(),
                    *axis.direction.as_raw(),
                    resolution.sketches.iter().find(|held| held.id == *sketch)?,
                    profile,
                    resolution.sketch_entities,
                    stored.reversed,
                    tolerances,
                )
            })
            .or(revolution.face_against);
        let against = against.unwrap_or_else(|| {
            let line = (axis.origin.get(), *axis.direction.as_raw());
            let (against, sense) = assumed_sense(revolution, line, groups, resolution);
            revolution.axis_sense = Some(sense);
            against
        });
        let direction = if against {
            let [x, y, z] = <[f64; 3]>::from(*axis.direction.negated().as_raw());
            // Adding zero turns a negative zero into a plain zero.
            UnitVector3::new(Vector3::new(x + 0.0, y + 0.0, z + 0.0))
        } else {
            Some(axis.direction)
        };
        revolution.axis = direction.map(|direction| AxisValue { direction, ..axis });
    }
}

/// Whether `line` most likely runs against the turn of `revolution`, whose
/// profile shows no side of it, and what this follows.
fn assumed_sense(
    revolution: &Revolution<'_>,
    line: (Point3, Vector3),
    groups: &[DesignConstructionOperandGroup],
    resolution: &SketchProfileResolution<'_>,
) -> (bool, DesignAxisSense) {
    let group = groups.iter().find(|group| group.id == revolution.group);
    let named = group.and_then(|group| named_curves(group, resolution));
    let held = revolution
        .profile
        .as_ref()
        .and_then(PlanarProfileRef::sketch);
    let held = held.or(named.as_ref().map(|(sketch, _)| sketch));
    let sketch = held.and_then(|id| resolution.sketches.iter().find(|sketch| sketch.id == *id));
    let Some(sketch) = sketch else {
        return (false, DesignAxisSense::SelectedLine);
    };
    let leans = |admits: &dyn Fn(&SketchEntity) -> bool| {
        let curves = resolution
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id && admits(entity));
        let tolerances = (resolution.linear_tolerance, resolution.angular_tolerance);
        leans_against(line, sketch, curves, revolution.stored.reversed, tolerances)
    };
    let names = |entity: &SketchEntity| {
        named
            .as_ref()
            .is_some_and(|(_, curves)| curves.contains(entity.id()))
    };
    if let Some(against) = leans(&names) {
        (against, DesignAxisSense::NamedCurves)
    } else if let Some(against) = leans(&|entity| !entity.construction) {
        (against, DesignAxisSense::SketchCurves)
    } else {
        (false, DesignAxisSense::SelectedLine)
    }
}

#[cfg(test)]
mod tests;
