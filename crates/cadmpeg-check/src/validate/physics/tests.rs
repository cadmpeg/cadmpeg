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
    ir.model.colliders.push(Collider {
        id: ColliderId::mint("test:model:collider#0").unwrap(),
        target: PhysicsTarget::Body { body }.into(),
        shape: ColliderShape::ConvexHull,
        enabled: true,
        material: None,
    });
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
        finding.rule.as_str() == "physics.references-missing"
            && finding.message.contains("physical material")
    }));
    assert!(findings.iter().any(|finding| {
        finding.rule.as_str() == "physics.references-missing" && finding.message.contains("body")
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
    let settings = |key: &str| SolverSettings {
        id: cadmpeg_ir::ids::SolverSettingsId::mint(format!("test:model:solver#{key}")).unwrap(),
        solver: "physx".to_owned(),
        schema: "PhysxJointAPI".to_owned(),
        target: SolverTarget::Joint {
            joint: feature(key),
        }
        .into(),
        values: std::collections::BTreeMap::new(),
    };
    ir.model.solver_settings = vec![settings("hinge"), settings("missing"), settings("sketch")];
    let findings: Vec<String> = referential_findings(&ir)
        .into_iter()
        .filter(|finding| {
            finding.rule.as_str() == "physics.references-missing"
                && finding.message.contains("joint feature")
        })
        .map(|finding| finding.message)
        .collect();
    assert_eq!(
        findings,
        [
            "references missing joint feature `test:design:feature#missing`",
            "references missing joint feature `test:design:feature#sketch`",
        ],
    );
}

#[test]
fn a_primitive_collider_has_a_capsule_axis_and_a_rigid_box_placement() {
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::PositiveReal;
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::units::FinitePoint3;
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
        ir.model.colliders.push(Collider {
            id: ColliderId::mint(format!("test:model:collider#{key}")).unwrap(),
            target: PhysicsTarget::Body { body: body.clone() }.into(),
            shape,
            enabled: true,
            material: None,
        });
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
