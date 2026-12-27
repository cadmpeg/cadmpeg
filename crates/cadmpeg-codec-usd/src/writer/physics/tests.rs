// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::transform::Transform;

use super::quaternion;

/// Agreement of a quaternion component with its closed form.
const COMPONENT_TOLERANCE: f64 = 1e-12;

#[test]
fn a_quarter_turn_about_x_is_its_half_angle_quaternion() {
    let rotation = Transform::affine([
        [1.0, 0.0, 0.0, 5.0],
        [0.0, 0.0, -1.0, 6.0],
        [0.0, 1.0, 0.0, 7.0],
    ])
    .unwrap();
    let half = std::f64::consts::FRAC_PI_4;
    let expected = [half.cos(), half.sin(), 0.0, 0.0];
    for (found, expected) in quaternion(&rotation).unwrap().iter().zip(expected) {
        assert!(
            (found - expected).abs() <= COMPONENT_TOLERANCE,
            "{found} != {expected}"
        );
    }
}

#[test]
fn a_half_turn_keeps_a_unit_quaternion() {
    let rotation = Transform::affine([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let [w, x, y, z] = quaternion(&rotation).unwrap();
    assert!(w.abs() <= COMPONENT_TOLERANCE);
    assert!(x.abs() <= COMPONENT_TOLERANCE && y.abs() <= COMPONENT_TOLERANCE);
    assert!((z.abs() - 1.0).abs() <= COMPONENT_TOLERANCE);
}

#[test]
fn a_frame_that_is_no_rotation_has_no_quaternion() {
    let frame = |shear: f64| {
        Transform::affine([
            [1.0, shear, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap()
    };
    assert!(quaternion(&frame(0.5)).is_none());
    assert!(quaternion(&frame(1e-7)).is_some());
}

#[test]
fn overflowed_break_torque_is_not_written_as_inf() {
    use cadmpeg_ir::codec::write::SceneOptions;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::scalar::PositiveReal;

    let source = crate::test_support::decode(
        "#usda 1.0\n\
         def Xform \"A\"\n{\n    def Cube \"A\" {}\n}\n\
         def Xform \"B\"\n{\n    def Cube \"B\" {}\n}\n\
         def Scope \"Physics\"\n{\n\
             def PhysicsRevoluteJoint \"Hinge\"\n{\n\
                 rel physics:body0 = </A>\n\
                 rel physics:body1 = </B>\n\
                 uniform token physics:axis = \"Z\"\n\
             }\n\
         }\n",
    );
    let mut ir = source.ir().clone();
    let joint = ir
        .design
        .features
        .iter_mut()
        .find_map(|f| match &mut f.definition.operation {
            FeatureOperation::Joint(joint) => Some(joint),
            _ => None,
        })
        .expect("a joint");
    joint.native_options.insert(
        cadmpeg_ir::codec_name!("usd:physics:breakTorque"),
        NativeOption::Real(Dimension::Literal(
            cadmpeg_ir::scalar::FiniteReal::new(1e305).expect("finite"),
        )),
    );
    let scene = SceneOptions {
        meters_per_unit: Some(PositiveReal::new(1e-9).expect("positive")),
        ..SceneOptions::DEFAULT
    };
    let (text, report) = crate::test_support::encode_with(&ir, scene);
    assert!(
        !text.contains("breakTorque = inf"),
        "wrote literal inf:\n{text}"
    );
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::UsdLossCode::ExportJointNotWritten.kind()),
        "expected unwritten loss, got {:?}",
        report.losses
    );
}
