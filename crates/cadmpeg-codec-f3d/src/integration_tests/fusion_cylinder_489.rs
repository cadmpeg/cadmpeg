// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save whose Cylinder primitive uses the prefixed 489-byte form.

use super::decode;
use crate::loss::F3dLossCode;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::math::{Point3, Vector3};

#[test]
fn a_prefixed_489_byte_cylinder_takes_its_scope_local_frame() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/cylinder_primitive_prefixed_489.f3d").to_vec(),
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::CylinderPlacementUnbound.kind()),
        "{:#?}",
        result.report().losses
    );
    let cylinder = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("CylinderPrimitive1"))
        .expect("the cylinder feature");
    let FeatureOperation::Primitive(primitive) = &cylinder.definition.operation else {
        panic!("a primitive");
    };
    assert_eq!(primitive.output.boolean, Some(Boolean::NewBody));
    let placement = primitive.placement.as_ref().unwrap();
    let Some(InputReference::Picks(support)) = &placement.inputs[0].reference else {
        panic!("a picked support");
    };
    let Picks::Named(picks) = &support.picks else {
        panic!("a named support");
    };
    assert!(matches!(
        picks.as_slice(),
        [pick] if matches!(
            pick.target,
            PickTarget::Principal {
                entity: PrincipalEntity::XyPlane,
                ..
            }
        )
    ));
    let frame = placement.resolved.as_ref().unwrap();
    assert_eq!(Point3::from(frame.origin), Point3::new(-40.0, -10.0, 0.0));
    assert_eq!(Vector3::from(frame.x_axis), Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(Vector3::from(frame.y_axis), Vector3::new(0.0, 1.0, 0.0));
    assert_eq!(Vector3::from(frame.z_axis), Vector3::new(0.0, 0.0, 1.0));
}
