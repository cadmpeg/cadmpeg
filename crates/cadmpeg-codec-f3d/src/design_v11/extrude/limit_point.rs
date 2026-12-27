// SPDX-License-Identifier: Apache-2.0
//! The points at which an Extrude starts or ends (f3d.md §3.1).

use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputRole, PlaneValue, Relation, ScalarDimension,
    Subject,
};
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picked, Witness};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::units::FinitePoint3;

use super::super::body::Source;
use super::super::read::{named, LimitReach};
use super::super::selections;
use super::other_component::{POSE_ROTATION, POSE_TRANSLATION_MM};
use super::{Group, Measure};

pub(super) struct LimitPoint {
    pub(super) is_vertex: bool,
    selection: OrderedSelection,
    pub(super) position: FinitePoint3,
    /// The distance along the profile normal at which a new face of the
    /// Extrude lies.
    pub(super) height: Option<f64>,
}

impl LimitPoint {
    /// The plane parallel to the profile plane at the stored `offset` from the
    /// point, on the side of the new face.
    pub(super) fn offset_plane(
        &self,
        offset: &Measure,
        source: &Source<'_>,
    ) -> Option<Construction<kinds::Plane>> {
        let height = self.height.filter(|height| *height != 0.0)?;
        let distance = offset.length((height * offset.value).signum())?;
        let profile = source.read.profile_plane_value(source.scope)?;
        let normal = Vector3::from(profile.normal);
        let input = ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Offset,
            }),
            value: Some(ScalarDimension::Length(distance)),
            ..ConstructionInput::coincident(self.selection.clone())
        };
        let plane = PlaneValue {
            origin: FinitePoint3::new(self.position.get().translated(normal, height))?,
            ..profile
        };
        Some(Construction::new(vec![input], Some(plane)))
    }

    pub(super) fn construction(self) -> Construction<kinds::Point> {
        Construction::new(
            vec![ConstructionInput::coincident(self.selection)],
            Some(self.position),
        )
    }
}

/// The vertex or the sketch point that the one member of `group` selects.
pub(super) fn read(group: &Group, source: &Source<'_>) -> Option<LimitPoint> {
    if let Some(point) = elsewhere(group, source) {
        return Some(point);
    }
    let [member] = group.members() else {
        return None;
    };
    let mut inputs = source.scope.datum_inputs.iter();
    let input = inputs.find(|input| input.record_index == member.value)?;
    if let Some(id) = &input.point_native_id {
        let pick = named(source.read.sketch_entity(id)?, member.value);
        let selection = selections::selection(vec![pick]).ok()?;
        let position = source.read.point_position(&selection)?;
        return Some(LimitPoint {
            is_vertex: false,
            selection,
            position,
            height: None,
        });
    }
    let position = input.position?;
    let pick = Picked {
        witness: Some(Witness {
            point: Some(position),
            ..Witness::default()
        }),
        ..source.read.pick(source.scope, member.value)
    };
    Some(LimitPoint {
        is_vertex: true,
        selection: selections::selection(vec![pick]).ok()?,
        position,
        height: None,
    })
}

/// The vertex in another occurrence that `group` selects, where both
/// occurrences stand as they stood at the pick.
fn elsewhere(group: &Group, source: &Source<'_>) -> Option<LimitPoint> {
    let mut limits = source.scope.extrude_limit_vertices().iter();
    let limit = limits.find(|limit| limit.group_record_index == group.record_index)?;
    let reach =
        source
            .read
            .place_reach((&limit.own, &limit.target), source.component, source.home())?;
    let LimitReach {
        context,
        placement: Some(placement),
        own_confirmed: Some(true),
        ..
    } = reach
    else {
        return None;
    };
    let picked = limit.target.placement_in(&limit.own)?;
    if !placement.agrees_with(picked, POSE_TRANSLATION_MM, POSE_ROTATION) {
        return None;
    }
    let position = picked.apply_point(limit.position.get())?;
    // A pick without a context is in the frame of the Extrude.
    let witness = if context.is_some() {
        limit.position
    } else {
        position
    };
    let pick = Picked {
        context,
        witness: Some(Witness {
            point: Some(witness),
            ..Witness::default()
        }),
        ..named(PickTarget::Native { within: None }, limit.record_index)
    };
    Some(LimitPoint {
        is_vertex: true,
        selection: selections::selection(vec![pick]).ok()?,
        position,
        height: Some(limit.height.get()),
    })
}
