// SPDX-License-Identifier: Apache-2.0

use super::{Collider, ColliderShape, MassProperties, PhysicsTarget, PrincipalInertia};
use crate::ids::{BodyId, ColliderId, MassPropertiesId, OccurrenceId};
use crate::scalar::{NonNegativeReal, PositiveReal};
use cadmpeg_core::serde_erase::json;

#[test]
fn mass_properties_round_trip_through_json() {
    let mass = MassProperties {
        id: MassPropertiesId::mint("test:model:mass#0").unwrap(),
        target: PhysicsTarget::Occurrence {
            occurrence: OccurrenceId::mint("test:model:occurrence#0").unwrap(),
        }
        .into(),
        mass: PositiveReal::new(2.5),
        density: None,
        center_of_mass: None,
        inertia: Some(PrincipalInertia {
            moments: [1.0, 2.0, 3.0].map(|value| NonNegativeReal::new(value).unwrap()),
            axes: None,
        }),
        material: None,
    };
    let json = json::to_value(&mass).unwrap();
    assert_eq!(json["target"]["entity"]["kind"], "occurrence");
    assert!(json.get("density").is_none());
    assert_eq!(json::from_value::<MassProperties>(json).unwrap(), mass);
}

#[test]
fn a_native_collider_shape_keeps_its_name() {
    let collider = Collider {
        id: ColliderId::mint("test:model:collider#0").unwrap(),
        target: PhysicsTarget::Body {
            body: BodyId::mint("test:model:body#0").unwrap(),
        }
        .into(),
        shape: ColliderShape::Native {
            name: "sdf".to_owned(),
        },
        enabled: true,
        material: None,
    };
    let json = json::to_value(&collider).unwrap();
    assert_eq!(
        json["shape"],
        cadmpeg_core::json!({"kind": "native", "name": "sdf"})
    );
    assert_eq!(json::from_value::<Collider>(json).unwrap(), collider);
}

#[test]
fn an_explicit_null_mass_is_refused() {
    let json = cadmpeg_core::json!({
        "id": "test:model:mass#0",
        "target": {"kind": "occurrence", "occurrence": "test:model:occurrence#0"},
        "mass": null,
    });
    let error = json::from_value::<MassProperties>(json).unwrap_err();
    assert!(error.to_string().contains("mass"), "{error}");
}

#[test]
fn a_rigid_body_keeps_its_initial_velocities_and_rest_state() {
    use super::RigidBody;
    use crate::ids::RigidBodyId;
    use crate::math::Vector3;
    use crate::units::FiniteVector3;
    let body = RigidBody {
        id: RigidBodyId::mint("test:model:rigid-body#0").unwrap(),
        target: PhysicsTarget::Occurrence {
            occurrence: OccurrenceId::mint("test:model:occurrence#0").unwrap(),
        }
        .into(),
        kinematic: false,
        enabled: true,
        linear_velocity: FiniteVector3::new(Vector3::new(100.0, 0.0, 0.0)),
        angular_velocity: None,
        starts_asleep: true,
    };
    let json = json::to_value(&body).unwrap();
    assert!(json.get("angular_velocity").is_none());
    assert_eq!(json["starts_asleep"], true);
    assert_eq!(json::from_value::<RigidBody>(json).unwrap(), body);
}

#[test]
fn a_primitive_collider_keeps_its_shape_in_millimetres() {
    use crate::math::Point3;
    use crate::transform::Transform;
    use crate::units::FinitePoint3;
    let point = |x: f64, y: f64, z: f64| FinitePoint3::new(Point3::new(x, y, z)).unwrap();
    let radius = PositiveReal::new(4.0).unwrap();
    for shape in [
        ColliderShape::Capsule {
            start: point(0.0, 0.0, 0.0),
            end: point(0.0, 0.0, 30.0),
            radius,
        },
        ColliderShape::Sphere {
            center: point(1.0, 2.0, 3.0),
            radius,
        },
        ColliderShape::Cuboid {
            placement: Transform::identity(),
            size: [10.0, 20.0, 30.0].map(|value| PositiveReal::new(value).unwrap()),
        },
    ] {
        assert!(shape.is_primitive());
        let collider = Collider {
            id: ColliderId::mint("test:model:collider#0").unwrap(),
            target: PhysicsTarget::Occurrence {
                occurrence: OccurrenceId::mint("test:model:occurrence#0").unwrap(),
            }
            .into(),
            shape,
            enabled: true,
            material: None,
        };
        let json = json::to_value(&collider).unwrap();
        assert_eq!(json::from_value::<Collider>(json).unwrap(), collider);
    }
    assert!(!ColliderShape::BoundingSphere.is_primitive());
}

#[test]
fn a_primitive_collider_with_a_zero_radius_is_refused() {
    use crate::math::Point3;
    use crate::units::FinitePoint3;
    let sphere = ColliderShape::Sphere {
        center: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        radius: PositiveReal::new(1.0).unwrap(),
    };
    let mut json = json::to_value(&sphere).unwrap();
    assert!(json::from_value::<ColliderShape>(json.clone()).is_ok());
    json["radius"] = cadmpeg_core::json!(0.0);
    assert!(json::from_value::<ColliderShape>(json).is_err());
}
