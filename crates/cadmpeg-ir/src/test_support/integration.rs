// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `integration_tests` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::ids::PointId;
use crate::math::Point3;
use crate::provenance::SourceObjectAssociation;
use crate::topology::Point;

pub fn free_carrier(object_id: &str) -> SourceObjectAssociation {
    SourceObjectAssociation {
        geometry_role: None,
        format: crate::codec_id!("step"),
        object_id: cadmpeg_core::text::NonBlankString::new(object_id)
            .expect("nonempty source identity"),
        instance_path: Vec::new(),
    }
}

pub fn point(id: &str) -> Point {
    Point::new(
        PointId::mint(id.to_owned()).expect("valid identity"),
        crate::units::FinitePoint3::new(Point3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        })
        .expect("a finite position is a point"),
        Some(free_carrier(id)),
    )
}
