// SPDX-License-Identifier: Apache-2.0

use super::{ColliderShape, MassProperties};
use crate::scalar::PositiveReal;
use cadmpeg_core::serde_erase::json;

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
fn a_primitive_collider_with_a_zero_radius_is_refused() {
    use crate::math::Point3;
    use crate::scalar::FinitePoint3;
    let sphere = ColliderShape::Sphere {
        center: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        radius: PositiveReal::new(1.0).unwrap(),
    };
    let mut json = json::to_value(&sphere).unwrap();
    assert!(json::from_value::<ColliderShape>(json.clone()).is_ok());
    json["radius"] = cadmpeg_core::json!(0.0);
    assert!(json::from_value::<ColliderShape>(json).is_err());
}

#[test]
fn effective_density_prefers_mass_override_over_material() {
    use super::{effective_density, PhysicalMaterial, PhysicsTarget};
    use crate::ids::{BodyId, MassPropertiesId, PhysicalMaterialId};
    use crate::references::InstanceTarget;

    let body = BodyId::mint("test:model:body#0").unwrap();
    let mass_id = MassPropertiesId::mint("test:model:mass#0").unwrap();
    let mat_id = PhysicalMaterialId::mint("test:model:material#0").unwrap();
    let d_mass = PositiveReal::new(2.0).unwrap();
    let d_mat = PositiveReal::new(7.8).unwrap();
    let mat = PhysicalMaterial::new(mat_id, None, Some(d_mat), None, None, None, None);
    let mut mass = MassProperties::new(mass_id, InstanceTarget::new(PhysicsTarget::Body { body }));
    assert_eq!(effective_density(&mass, None), None);
    assert_eq!(effective_density(&mass, Some(&mat)), Some(d_mat));
    mass.density = Some(d_mass);
    assert_eq!(effective_density(&mass, Some(&mat)), Some(d_mass));
}
