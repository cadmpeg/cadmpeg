// SPDX-License-Identifier: Apache-2.0

use super::*;

const SHORT_CHORD_LENGTH: f64 = 1e-6;
use crate::design::sketches::SketchConstraintDefinition;
use crate::design::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;

fn entity(name: &str, definition: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("f3d:test:entity#{name}")).unwrap(),
        SketchId::mint("f3d:test:sketch#1").unwrap(),
        definition,
    )
}
#[test]
fn numerical_0922_extension_requires_incidence() {
    {
        let line = entity(
            "line",
            SketchGeometry::line(Point2::new(0., 0.), Point2::new(SHORT_CHORD_LENGTH, 0.)).unwrap(),
        );
        let endpoint = entity(
            "endpoint",
            SketchGeometry::point(Point2::new(SHORT_CHORD_LENGTH, 0.)).unwrap(),
        );
        let detached = entity(
            "detached",
            SketchGeometry::point(Point2::new(2e-6, 1e-4)).unwrap(),
        );
        let candidate = SketchConstraintDefinition::HorizontalDistance {
            first: SketchLocus::Entity(endpoint.id().clone()),
            second: SketchLocus::Entity(detached.id().clone()),
            parameter: ParameterId::mint("f3d:test:parameter#1").unwrap(),
        };
        let result = recipe_extension_point_dimension(
            &[candidate],
            &[line, endpoint, detached],
            &SketchId::mint("f3d:test:sketch#1").unwrap(),
        );
        println!(
            "Fusion short-line detached point 100 chord lengths off carrier selected={}",
            result.is_some()
        );
        assert!(result.is_none());
    };
}
#[test]
fn numerical_0922_long_lines_keep_perpendicular_relation() {
    {
        for length in [1., 1e200] {
            let a = entity(
                "first",
                SketchGeometry::line(Point2::new(0., 0.), Point2::new(length, 0.)).unwrap(),
            );
            let b = entity(
                "second",
                SketchGeometry::line(Point2::new(0., 0.), Point2::new(0., length)).unwrap(),
            );
            let r = exact_counted_dimension_relation(&[&a, &b]);
            println!("Fusion perpendicular lines length{length:e}: {r:?}");
            assert!(matches!(
                r,
                Some(SketchConstraintDefinition::Perpendicular { .. })
            ));
        }
    };
}

#[test]
fn numerical_audit_midpoint_preserves_finite_large_origin() {
    {
        use crate::design::sketches::{SketchEntity, SketchGeometry};
        use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
        use cadmpeg_ir::math::Point2;
        for x in [0., 1e308] {
            let id = SketchId::mint("test:audit:sketch#1").unwrap();
            let line = SketchEntity::new(
                SketchEntityId::mint("test:audit:sketch-entity#1").unwrap(),
                id.clone(),
                SketchGeometry::line(Point2::new(x, 0.), Point2::new(x, 1.)).unwrap(),
            );
            let point = SketchEntity::new(
                SketchEntityId::mint("test:audit:sketch-entity#2").unwrap(),
                id,
                SketchGeometry::point(Point2::new(x, 0.5)).unwrap(),
            );
            assert!(
                super::midpoint_constraint(&[&line, &point], super::MidpointCarrier::Line)
                    .is_some()
            );
        }
    };
}
