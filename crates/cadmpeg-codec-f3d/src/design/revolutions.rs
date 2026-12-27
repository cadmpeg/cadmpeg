// SPDX-License-Identifier: Apache-2.0
//! The revolutions of a design, as their records state them.

use crate::design::profiles::{PlanarProfileRef, ProfileRef};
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
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::path_features::DesignRevolveConstruction;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::feature::swept_selection::DesignAxisSense;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

pub(crate) struct Revolution<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) stored: &'a DesignRevolveConstruction,
    pub(crate) group: String,
    pub(crate) profile: Option<ProfileRef>,
    pub(crate) inferred: bool,
    pub(crate) axis: Option<AxisValue>,
    pub(crate) axis_sense: Option<DesignAxisSense>,
    pub(crate) face_against: Option<bool>,
    /// Whether an operand group selects in another component.
    pub(crate) elsewhere: bool,
}

pub(crate) struct Sources<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) axes: AxisSources<'a>,
    pub(crate) body: (&'a [Face], &'a [Surface]),
    /// The groups that select in another component.
    pub(crate) places: &'a [(String, DesignProfilePlaces)],
}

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
        let elsewhere = sources.groups.iter().any(|group| {
            native_stream(&group.id) == native_stream(&scope.id)
                && group.scope_record_index == scope.record_index
                && sources.places.iter().any(|(id, _)| *id == group.id)
        });
        Some(Revolution {
            scope,
            stored,
            group: sole(DesignOperandRole::PROFILE)?.id.clone(),
            profile: None,
            inferred: false,
            axis: sole(DesignOperandRole::ROLE_0X21).and_then(|group| axis(scope, group, sources)),
            axis_sense: None,
            face_against: None,
            elsewhere,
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
            crate::design::face_resolve::group_faces(revolution.scope, group, faces)
                .and_then(|(state, slots)| {
                    PlanarProfileRef::historical_faces(state, slots, vec![group.id.clone()]).ok()
                })
                .map(ProfileRef::Planar);
    }
}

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
            .and_then(ProfileRef::planar)
            .and_then(|profile| {
                let sketch = profile.sketch()?;
                runs_against(
                    axis.origin.get(),
                    *axis.direction.as_raw(),
                    resolution
                        .paths
                        .sketches
                        .iter()
                        .find(|held| held.id == *sketch)?,
                    profile,
                    resolution.paths.sketch_entities,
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
        .and_then(ProfileRef::planar)
        .and_then(PlanarProfileRef::sketch);
    let held = held.or(named.as_ref().map(|(sketch, _)| sketch));
    let sketch = held.and_then(|id| {
        resolution
            .paths
            .sketches
            .iter()
            .find(|sketch| sketch.id == *id)
    });
    let Some(sketch) = sketch else {
        return (false, DesignAxisSense::SelectedLine);
    };
    let leans = |admits: &dyn Fn(&SketchEntity) -> bool| {
        let curves = resolution
            .paths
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
