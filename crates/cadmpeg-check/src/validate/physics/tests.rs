// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{ColliderId, PhysicalMaterialId};
use cadmpeg_ir::physics::{Collider, ColliderShape, PhysicsTarget};
use cadmpeg_ir::report::check::Check;

fn referential_findings(ir: &cadmpeg_ir::CadIr) -> Vec<crate::validate::Finding> {
    validate_neutral(ir)
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::ReferentialIntegrity)
        .collect()
}

#[test]
fn a_collider_names_an_existing_body_and_material() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.colliders.push(Collider::new(
        ColliderId::mint("test:model:collider#0").unwrap(),
        PhysicsTarget::Body { body }.into(),
        ColliderShape::ConvexHull,
        true,
    ));
    assert!(referential_findings(&ir).is_empty());
    ir.model.colliders[0].material =
        Some(PhysicalMaterialId::mint("test:model:material#0").unwrap());
    ir.model.colliders[0].target = PhysicsTarget::Body {
        body: cadmpeg_ir::ids::BodyId::mint("test:model:body#missing").unwrap(),
    }
    .into();
    let findings = referential_findings(&ir);
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(findings.iter().any(|finding| {
        finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
            && finding.message.contains("physical material")
    }));
    assert!(findings.iter().any(|finding| {
        finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
            && finding.message.contains("body")
    }));
}

#[test]
fn a_solver_setting_names_a_joint_feature() {
    use cadmpeg_ir::design::feature::OperationFamily;
    use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget};
    use cadmpeg_ir::test_support::design::{feature, unresolved};

    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.design.features = vec![
        unresolved("hinge", OperationFamily::Joint),
        unresolved("sketch", OperationFamily::Sketch),
    ];
    let settings = |key: &str| {
        SolverSettings::new(
            cadmpeg_ir::ids::SolverSettingsId::mint(format!("test:model:solver#{key}")).unwrap(),
            "physx".to_owned(),
            "PhysxJointAPI".to_owned(),
            SolverTarget::Joint {
                joint: feature(key),
            }
            .into(),
        )
    };
    ir.model.solver_settings = vec![settings("hinge"), settings("missing"), settings("sketch")];
    let findings: Vec<(String, String)> = referential_findings(&ir)
        .into_iter()
        .map(|finding| (finding.rule.as_str().to_owned(), finding.message))
        .collect();
    assert_eq!(
        findings,
        [
            (
                "physics.references-missing".to_owned(),
                "references missing joint feature `test:design:feature#sketch`".to_owned(),
            ),
            (
                "referential_integrity.unresolved-typed-reference".to_owned(),
                "references missing feature `test:design:feature#missing`".to_owned(),
            ),
        ],
    );
}

#[test]
fn a_primitive_collider_has_a_capsule_axis_and_a_rigid_box_placement() {
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::scalar::PositiveReal;
    use cadmpeg_ir::transform::Transform;
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let body = ir.geometry.bodies[0].id.clone();
    let point = FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap();
    let radius = PositiveReal::new(1.0).unwrap();
    let scaled = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let size = [PositiveReal::new(1.0).unwrap(); 3];
    for (key, shape) in [
        (
            "capsule",
            ColliderShape::Capsule {
                start: point,
                end: point,
                radius,
            },
        ),
        (
            "cuboid",
            ColliderShape::Cuboid {
                placement: scaled,
                size,
            },
        ),
        (
            "valid",
            ColliderShape::Cuboid {
                placement: Transform::identity(),
                size,
            },
        ),
    ] {
        ir.model.colliders.push(Collider::new(
            ColliderId::mint(format!("test:model:collider#{key}")).unwrap(),
            PhysicsTarget::Body { body: body.clone() }.into(),
            shape,
            true,
        ));
    }
    let findings: Vec<_> = validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| finding.rule.as_str() == "physics.collider-primitive-invalid")
        .map(|finding| (finding.entity.unwrap_or_default(), finding.message))
        .collect();
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(findings[0].0.ends_with("#capsule"), "{findings:?}");
    assert!(findings[1].0.ends_with("#cuboid"), "{findings:?}");
}

#[test]
fn material_data_cites_its_own_sources_over_a_rising_thickness_range() {
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;

    let found = |sources: serde_json::Value, thickness: [f64; 2]| {
        let mut ir = unit_cube().expect("valid unit cube fixture");
        let material = json!({
            "id": "test:model:material#0", "name": "Steel",
            "data": {
                "designation": "S235", "family": "metal",
                "other_designations": [], "similar_to": [], "sources": sources,
                "properties": [{
                    "value": {"kind": "yield_strength", "pressure": 235.0e6},
                    "conditions": {"thickness": thickness},
                    "basis": "minimum", "source": "standard",
                }],
            },
        });
        ir.model.physical_materials = vec![json::from_value(material).unwrap()];
        referential_findings(&ir)
            .iter()
            .any(|finding| finding.rule.as_str() == "physics.material-data-invalid")
    };
    let source = json!({"key": "standard"});
    assert!(!found(json!([source]), [3.0, 16.0]));
    assert!(found(json!([source]), [16.0, 3.0]));
    assert!(found(json!([]), [3.0, 16.0]));
    assert!(found(json!([source, source]), [3.0, 16.0]));
}

#[test]
fn material_data_rejects_a_reversed_temperature_range() {
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;

    let found = |temperature_range: [f64; 2]| {
        let mut ir = unit_cube().expect("valid unit cube fixture");
        let material = json!({
            "id": "test:model:material#0", "name": "Steel",
            "data": {
                "designation": "A", "family": "metal",
                "other_designations": [], "similar_to": [],
                "sources": [{"key": "lab"}],
                "properties": [{
                    "value": {
                        "kind": "thermal_expansion",
                        "axes": "principal",
                        "expansion": [10.0e-6, 20.0e-6, 30.0e-6],
                    },
                    "conditions": {
                        "temperature_range": temperature_range,
                        "thickness": [null, null],
                    },
                    "source": "lab",
                }],
            },
        });
        ir.model.physical_materials = vec![json::from_value(material).unwrap()];
        referential_findings(&ir)
            .iter()
            .any(|finding| finding.rule.as_str() == "physics.material-data-invalid")
    };
    assert!(!found([293.15, 353.15]));
    assert!(found([353.15, 293.15]));
}

#[test]
fn an_articulation_names_an_existing_joint() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model
        .articulations
        .push(cadmpeg_ir::physics::Articulation {
            id: cadmpeg_ir::ids::ArticulationId::mint("test:model:articulation#0").unwrap(),
            root: PhysicsTarget::Body { body }.into(),
            joint: Some(
                cadmpeg_ir::design::ids::FeatureId::mint("test:design:feature#missing").unwrap(),
            ),
        });
    let findings = referential_findings(&ir);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(
        findings[0].rule.as_str(),
        "referential_integrity.unresolved-typed-reference"
    );
    assert_eq!(
        findings[0].message,
        "references missing feature `test:design:feature#missing`"
    );
}

#[test]
fn mass_properties_and_rigid_body_missing_targets_are_reported_once() {
    use cadmpeg_ir::ids::{MassPropertiesId, RigidBodyId};
    use cadmpeg_ir::physics::{MassProperties, RigidBody};

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let mut mass = MassProperties::new(
        MassPropertiesId::mint("test:model:mass#0").unwrap(),
        PhysicsTarget::Body {
            body: cadmpeg_ir::ids::BodyId::mint("test:model:body#missing-mass").unwrap(),
        }
        .into(),
    );
    mass.material = Some(PhysicalMaterialId::mint("test:model:material#missing-mass").unwrap());
    ir.model.mass_properties.push(mass);
    ir.model.rigid_bodies.push(RigidBody::new(
        RigidBodyId::mint("test:model:rigid#0").unwrap(),
        PhysicsTarget::Body {
            body: cadmpeg_ir::ids::BodyId::mint("test:model:body#missing-rigid").unwrap(),
        }
        .into(),
        false,
        true,
        false,
    ));
    let findings = referential_findings(&ir);
    let missing: Vec<_> = findings
        .iter()
        .filter(|finding| {
            finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
        })
        .filter_map(|finding| finding.missing.as_deref())
        .collect();
    assert_eq!(
        missing,
        [
            "test:model:body#missing-mass",
            "test:model:material#missing-mass",
            "test:model:body#missing-rigid",
        ],
        "{findings:#?}"
    );
}
