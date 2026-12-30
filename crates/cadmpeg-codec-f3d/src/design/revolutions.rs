// SPDX-License-Identifier: Apache-2.0
//! The revolutions of a design, as their records state them.

use std::collections::HashMap;

use crate::design::datum::axis::solved_line;
use crate::design::datum::entity_scopes::EntityScopes;
use crate::design::decode::meta::is_construction_axis_entity;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::sketches::SketchEntity;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::math::{Point3, Vector3};

use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::Face;

use crate::design::face_resolve::{group_faces, FaceGroupMembers};
use crate::design::feature_project::revolve::{
    face_axis, leans_against, record_axis, runs_against, AxisSources,
};
use crate::design::profile_select::named_curves::named_curves;
use crate::design::profile_select::SketchProfileResolution;
use crate::design::scope_members::{Operands, ScopeGroups};
use cadmpeg_f3d_native::history_records::same_axis_line;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::path_features::DesignRevolveConstruction;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::feature::swept_selection::DesignAxisSense;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

pub(crate) struct Revolution<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) stored: &'a DesignRevolveConstruction,
    pub(crate) group: String,
    pub(crate) profile: Option<ProfileRef>,
    pub(crate) inferred: bool,
    /// Whether `axis` is the line that the selection stores and that its entity
    /// does not state.
    pub(crate) axis_stored: bool,
    pub(crate) axis: Option<AxisValue>,
    pub(crate) axis_sense: Option<DesignAxisSense>,
    pub(crate) face_against: Option<bool>,
    /// The history state and the faces that the readable members of a face
    /// profile select. They show a side of the axis also where the profile is
    /// not stated.
    pub(crate) side_faces: Option<(i64, Vec<i64>)>,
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
    let groups = ScopeGroups::of(sources.groups);
    let read = |scope: &'a DesignParameterScope| {
        let DesignScopePayload::Revolve(Some(stored)) = scope.payload() else {
            return None;
        };
        let sole = |role| {
            let held = groups.of_scope(scope).iter().copied();
            cadmpeg_f3d_native::records::feature::scope_layout::sole(
                held.filter(|group| group.role() == role),
            )
        };
        let elsewhere = groups
            .of_scope(scope)
            .iter()
            .any(|group| sources.places.iter().any(|(id, _)| *id == group.id));
        Some(Revolution {
            scope,
            stored,
            group: sole(DesignOperandRole::PROFILE)?.id.clone(),
            profile: None,
            inferred: false,
            axis_stored: false,
            axis: sole(DesignOperandRole::ROLE_0X21).and_then(|group| axis(scope, group, sources)),
            axis_sense: None,
            face_against: None,
            side_faces: None,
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

/// Give each Revolve without an axis the line that its sole axis group stores in
/// `lines`, which holds the lines by group.
pub(crate) fn state_stored_lines(
    revolutions: &mut [Revolution<'_>],
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    selections: (&[DesignEntitySelectionOperand], &[SegmentType]),
    lines: &HashMap<String, AxisValue>,
) {
    if lines.is_empty() {
        return;
    }
    let datums = EntityScopes::new(scopes);
    for revolution in revolutions {
        if revolution.axis.is_some() {
            continue;
        }
        let scope = revolution.scope;
        let mut held = groups.iter().filter(|group| {
            native_stream(&group.id) == native_stream(&scope.id)
                && group.scope_record_index == scope.record_index
                && group.role() == DesignOperandRole::ROLE_0X21
        });
        let (Some(group), None) = (held.next(), held.next()) else {
            continue;
        };
        let Some(line) = lines.get(&group.id) else {
            continue;
        };
        let solved = work_axis_line(scope, group, selections, (scopes, &datums));
        let on_work_axis = solved.is_some_and(|solved| {
            same_axis_line(
                (solved.origin.get(), solved.direction),
                (line.origin.get(), line.direction),
            )
        });
        revolution.axis_stored = !on_work_axis;
        revolution.axis = Some(line.clone());
    }
}

/// The solved line of the work axis that the sole member of `group` selects.
fn work_axis_line(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    (entities, types): (&[DesignEntitySelectionOperand], &[SegmentType]),
    (scopes, datums): (&[DesignParameterScope], &EntityScopes),
) -> Option<AxisValue> {
    let [member] = group.members() else {
        return None;
    };
    let stream = native_stream(&scope.id)?;
    let selection = entities.iter().find(|operand| {
        native_stream(&operand.id) == Some(stream)
            && operand.scope_record_index == scope.record_index
            && operand.group_record_index == group.record_index
            && operand.record_index() == member.value
            && operand.secondary().is_none()
    })?;
    let identity = selection.primary_identity;
    if !is_construction_axis_entity(types, stream, identity) {
        return None;
    }
    let record = datums.work_axis(stream, identity)?;
    let datum = scopes
        .iter()
        .find(|datum| native_stream(&datum.id) == Some(stream) && datum.record_index == record)?;
    solved_line(datum)
}

pub(crate) fn bind_face_profiles(
    revolutions: &mut [Revolution<'_>],
    groups: &[DesignConstructionOperandGroup],
    faces: &[DesignFaceOperand],
) {
    let faces = Operands::of(faces);
    for revolution in revolutions {
        if revolution.profile.is_some() {
            continue;
        }
        let Some(group) = groups.iter().find(|group| group.id == revolution.group) else {
            continue;
        };
        let slots = |members| group_faces(revolution.scope, group, &faces, members);
        revolution.side_faces = slots(FaceGroupMembers::Readable);
        revolution.profile = slots(FaceGroupMembers::Resolved)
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
