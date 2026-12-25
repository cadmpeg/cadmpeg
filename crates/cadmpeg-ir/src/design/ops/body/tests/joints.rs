// SPDX-License-Identifier: Apache-2.0
//! Shared joint connector fixture helper.

use super::ordered;
use crate::design::names::NameKind;
use crate::design::ops::shared::tests::generated::{
    axis_construction, frame_construction, plane_construction, point_construction,
};
use crate::design::ops::shared::JointConnector;

pub(super) fn connectors() -> Vec<JointConnector> {
    vec![
        JointConnector::Frame(frame_construction(NameKind::Face)),
        JointConnector::Plane(plane_construction(NameKind::Face)),
        JointConnector::Axis(axis_construction(NameKind::Face)),
        JointConnector::Point(point_construction(NameKind::Face)),
        JointConnector::Entity(ordered(60)),
    ]
}
