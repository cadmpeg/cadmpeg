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
