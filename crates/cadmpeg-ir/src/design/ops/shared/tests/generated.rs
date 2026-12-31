// SPDX-License-Identifier: Apache-2.0
//! Samples whose picks are generated entities, for the assembly, body, and
//! dress-up operation tests.

use super::fixtures::{named, point, text};
use crate::design::construction::{
    kinds, AxisValue, Construction, ConstructionKind, FrameAxis, FrameValue, PlaneValue,
};
use crate::design::names::{NameKind, TopoName};
use crate::design::ops::shared::{InstanceOrientation, PathReference};
use crate::design::selection::{MemberOrder, PickTarget, Picked, Selection};
use crate::scalar::UnitVector3;

fn picked(kind: NameKind, key: u32) -> Picked {
    Picked::new(PickTarget::Entity(TopoName::Generated {
        kind,
        feature: super::fixtures::id("feature", key),
        role: None,
        generator: None,
        index: None,
    }))
}

pub(in crate::design::ops) fn face_selection<O: MemberOrder>(key: u32) -> Selection<O> {
    named(picked(NameKind::Face, key))
}

pub(in crate::design::ops) fn edge_selection<O: MemberOrder>(key: u32) -> Selection<O> {
    named(picked(NameKind::Edge, key))
}

pub(in crate::design::ops) fn construction<K: ConstructionKind>(
    input: NameKind,
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction::new(
        vec![crate::test_support::design::coincident_input(named(
            picked(input, 90),
        ))],
        resolved,
    )
}

pub(in crate::design::ops) fn point_construction(input: NameKind) -> Construction<kinds::Point> {
    construction(input, Some(point(1.0, 2.0, 3.0)))
}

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
