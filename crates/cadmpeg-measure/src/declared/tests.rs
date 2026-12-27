// SPDX-License-Identifier: Apache-2.0
//! Comparisons add measured and source representation error bounds.

use super::{point_disagreement, scalar_disagreement, Reading};
use cadmpeg_ir::math::Point3;

#[test]
fn scalar_comparison_uses_numeric_and_model_errors_on_both_sides() {
    let reading = Reading {
        value: 100.0,
        numeric_error: 0.125,
        model_uncertainty: 0.125,
    };
    for declared in [99.75, 100.0, 100.25] {
        assert!(scalar_disagreement("volume", declared, reading, "mm3", 0.0)
            .expect("finite allowance")
            .is_none());
    }
    for declared in [99.5, 100.5] {
        assert!(scalar_disagreement("volume", declared, reading, "mm3", 0.0)
            .expect("finite allowance")
            .is_some());
    }
}

#[test]
fn source_error_extends_scalar_and_centroid_allowances() {
    let scalar = Reading {
        value: 100.0,
        numeric_error: 0.125,
        model_uncertainty: 0.125,
    };
    assert!(scalar_disagreement("volume", 100.75, scalar, "mm3", 0.5)
        .expect("finite allowance")
        .is_none());
    assert!(scalar_disagreement("volume", 100.751, scalar, "mm3", 0.5)
        .expect("finite allowance")
        .is_some());

    let point = Reading {
        value: Point3::new(0.0, 0.0, 0.0),
        numeric_error: 0.125,
        model_uncertainty: 0.125,
    };
    assert!(
        point_disagreement("centroid", Point3::new(0.75, 0.0, 0.0), point, 0.5)
            .expect("finite allowance")
            .is_none()
    );
    assert!(
        point_disagreement("centroid", Point3::new(0.751, 0.0, 0.0), point, 0.5)
            .expect("finite allowance")
            .is_some()
    );
}

#[test]
fn centroid_comparison_uses_euclidean_distance() {
    let reading = Reading {
        value: Point3::new(0.0, 0.0, 0.0),
        numeric_error: 0.125,
        model_uncertainty: 0.125,
    };
    assert!(
        point_disagreement("centroid", Point3::new(0.25, 0.0, 0.0), reading, 0.0)
            .expect("finite allowance")
            .is_none()
    );
    assert!(
        point_disagreement("centroid", Point3::new(0.25, 0.25, 0.0), reading, 0.0)
            .expect("finite allowance")
            .is_some()
    );
}

#[test]
fn overflowed_error_allowance_warns_as_unavailable() {
    let scalar = Reading {
        value: 100.0,
        numeric_error: f64::MAX,
        model_uncertainty: f64::MAX,
    };
    let scalar_gap = scalar_disagreement("volume", 100.0, scalar, "mm3", f64::MAX)
        .expect_err("overflowed scalar allowance");
    assert_eq!(scalar_gap.code, "declared.aggregate-unavailable");

    let point = Reading {
        value: Point3::new(0.0, 0.0, 0.0),
        numeric_error: f64::MAX,
        model_uncertainty: f64::MAX,
    };
    let point_gap = point_disagreement("centroid", Point3::new(0.0, 0.0, 0.0), point, f64::MAX)
        .expect_err("overflowed centroid allowance");
    assert_eq!(point_gap.code, "declared.aggregate-unavailable");
}

#[test]
fn a_definition_with_a_missing_body_reports_target_unresolved() {
    use cadmpeg_ir::declared_measures::{DeclaredMeasure, DeclaredQuantity, DeclaredTarget};
    use cadmpeg_ir::ids::{BodyId, DeclaredMeasureId, ProductDefinitionId};
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    use cadmpeg_ir::scalar::FiniteReal;

    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let existing = &ir.geometry.bodies[0];
    let missing = BodyId::mint("test:geometry:body#missing").unwrap();
    let def_id = ProductDefinitionId::mint("test:model:product#part").unwrap();
    let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
    def.bodies.push(existing.id.clone());
    def.bodies.push(missing);

    let bodies_by_id = [(existing.id.as_str(), existing)].into_iter().collect();
    let definitions_by_id = [(def_id.as_str(), &def)].into_iter().collect();
    let measure = DeclaredMeasure::new(
        DeclaredMeasureId::mint("test:model:declared_measure#m1").unwrap(),
        DeclaredTarget::Definition {
            definition: def_id.clone(),
        },
        DeclaredQuantity::Volume {
            value: FiniteReal::new(1.0).unwrap(),
        },
    );
    let err = super::member_bodies(&bodies_by_id, &definitions_by_id, &measure)
        .expect_err("missing body must be unresolved");
    assert_eq!(err.code, "declared.target-unresolved");
}
