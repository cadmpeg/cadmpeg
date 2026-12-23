// SPDX-License-Identifier: Apache-2.0
//! Samples whose picks are generated entities, for the assembly, body, and
//! dress-up operation tests.

use std::collections::BTreeMap;

use super::fixtures::{lit, named, point, text};
use crate::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, ConstructionKind, FrameAxis, FrameValue,
    InputReference, InputRole, PlaneValue, Relation, Subject,
};
use crate::design::names::{NameKind, TopoName};
use crate::design::ops::shared::{
    InstanceOrientation, PathAxisControl, PathReference, PathRollControl,
};
use crate::design::selection::{MemberOrder, PickTarget, Picked, Selection};
use crate::units::UnitVector3;

fn picked(kind: NameKind, key: u32) -> Picked {
    Picked {
        target: PickTarget::Entity(TopoName::Generated {
            kind,
            feature: super::fixtures::id("feature", key),
            role: None,
            generator: None,
            index: None,
        }),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

/// A named selection of one generated face.
pub(in crate::design::ops) fn face_selection<O: MemberOrder>(key: u32) -> Selection<O> {
    named(picked(NameKind::Face, key))
}

/// A named selection of one generated edge.
pub(in crate::design::ops) fn edge_selection<O: MemberOrder>(key: u32) -> Selection<O> {
    named(picked(NameKind::Edge, key))
}

/// A construction with one `Coincident` input, a generated entity of `input`,
/// and no step after it.
pub(in crate::design::ops) fn construction<K: ConstructionKind>(
    input: NameKind,
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(named(picked(input, 90)))),
            value: None,
            reversed: None,
        }],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }
}

pub(in crate::design::ops) fn point_construction(input: NameKind) -> Construction<kinds::Point> {
    construction(input, Some(point(1.0, 2.0, 3.0)))
}

/// Each instance orientation; `native` names the one this crate does not read.
pub(in crate::design::ops) fn instance_orientations(native: &str) -> Vec<InstanceOrientation> {
    vec![
        InstanceOrientation::Fixed,
        InstanceOrientation::Follow,
        InstanceOrientation::Frenet,
        InstanceOrientation::Rolled {
            reference: PathReference::PlaneNormal,
            reference_axis: FrameAxis::Y,
            seed_axis: None,
        },
        InstanceOrientation::Rolled {
            reference: PathReference::Direction(Box::new(direction_construction(NameKind::Face))),
            reference_axis: FrameAxis::Z,
            seed_axis: Some(Box::new(direction_construction(NameKind::Face))),
        },
        InstanceOrientation::Native(text(native)),
    ]
}

pub(in crate::design::ops) fn direction_construction(
    input: NameKind,
) -> Construction<kinds::Direction> {
    construction(input, Some(UnitVector3::Z_AXIS))
}

pub(in crate::design::ops) fn axis_construction(input: NameKind) -> Construction<kinds::Axis> {
    construction(
        input,
        Some(AxisValue {
            origin: point(0.0, 0.0, 0.0),
            direction: UnitVector3::Z_AXIS,
        }),
    )
}

pub(in crate::design::ops) fn plane_construction(input: NameKind) -> Construction<kinds::Plane> {
    construction(
        input,
        Some(PlaneValue {
            origin: point(0.0, 0.0, 0.0),
            normal: UnitVector3::Z_AXIS,
            x_axis: UnitVector3::X_AXIS,
        }),
    )
}

pub(in crate::design::ops) fn frame_construction(input: NameKind) -> Construction<kinds::Frame> {
    construction(
        input,
        Some(FrameValue {
            origin: point(0.0, 0.0, 1.0),
            x_axis: UnitVector3::X_AXIS,
            y_axis: UnitVector3::Y_AXIS,
            z_axis: UnitVector3::Z_AXIS,
        }),
    )
}

pub(in crate::design::ops) fn path_axis_controls() -> Vec<PathAxisControl> {
    vec![
        PathAxisControl::Free,
        PathAxisControl::FollowPath {
            axis: FrameAxis::X,
            flip: Some(lit(false)),
        },
        PathAxisControl::FollowPath {
            axis: FrameAxis::Y,
            flip: None,
        },
    ]
}

pub(in crate::design::ops) fn path_roll_controls() -> Vec<PathRollControl> {
    let up = |axis, flip| PathRollControl::UpVector {
        vector: Box::new(direction_construction(NameKind::Face)),
        axis,
        flip,
    };
    vec![
        PathRollControl::Free,
        up(FrameAxis::Z, Some(lit(true))),
        up(FrameAxis::Y, None),
    ]
}
