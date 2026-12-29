// SPDX-License-Identifier: Apache-2.0
//! Intrinsic primitives become B-rep bodies with their exact volumes and
//! areas (spec §11.5).

use std::f64::consts::PI;

use cadmpeg_measure::test_support::round_trip::measured;
use cadmpeg_measure::value::Quantity;

use crate::test_support::decode;

const RELATIVE_FLOOR: f64 = 1e-9;

fn fixture() -> String {
    std::fs::read_to_string(format!(
        "{}/tests/golden/fixtures/intrinsics.usda",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture")
}

fn value(quantity: Option<&Quantity<cadmpeg_measure::value::Scalar>>) -> (f64, f64) {
    let measured = quantity
        .and_then(Quantity::measured)
        .expect("a measured value");
    (measured.value().value.get(), measured.numeric_error().get())
}

fn expected() -> Vec<(&'static str, Option<f64>, f64)> {
    let cone_slant = (20.0_f64 * 20.0 + 30.0 * 30.0).sqrt();
    let frustum_slant = (10.0_f64 * 10.0 + 30.0 * 30.0).sqrt();
    vec![
        ("Box", Some(27_000.0), 5_400.0),
        ("Ball", Some(4.0 / 3.0 * PI * 8_000.0), 4.0 * PI * 400.0),
        (
            "Can",
            Some(PI * 100.0 * 40.0),
            2.0 * PI * 10.0 * 40.0 + 2.0 * PI * 100.0,
        ),
        (
            "Funnel",
            Some(PI * 400.0 * 30.0 / 3.0),
            PI * 400.0 + PI * 20.0 * cone_slant,
        ),
        (
            "Pill",
            Some(PI * 100.0 * 20.0 + 4.0 / 3.0 * PI * 1_000.0),
            2.0 * PI * 10.0 * 20.0 + 4.0 * PI * 100.0,
        ),
        (
            "Frustum",
            Some(PI * 30.0 / 3.0 * (400.0 + 200.0 + 100.0)),
            PI * 30.0 * frustum_slant + PI * 400.0 + PI * 100.0,
        ),
        ("Sheet", None, 2_000.0),
    ]
}

fn assert_measures(ir: &cadmpeg_ir::CadIr) {
    let report = measured("intrinsics", ir).expect("measured");
    for (name, volume, area) in expected() {
        let body = report
            .bodies()
            .iter()
            .find(|body| body.name().as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no body {name}"));
        let close = |(found, numeric): (f64, f64), expected: f64| {
            (found - expected).abs() <= numeric + RELATIVE_FLOOR * expected
        };
        assert!(close(value(body.area().as_ref()), area), "{name} area");
        if let Some(volume) = volume {
            assert!(
                close(value(body.volume().as_ref()), volume),
                "{name} volume"
            );
        }
    }
}

#[test]
fn intrinsic_primitives_are_exact_bodies() {
    let result = decode(&fixture());
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("intrinsic primitives")));
    assert_measures(result.ir());
}

#[test]
fn a_capsule_with_unequal_radii_is_reported() {
    let result = decode("#usda 1.0\ndef Capsule_1 \"C\"\n{\n    double radiusTop = 1\n    double radiusBottom = 2\n}\n");
    assert!(result.ir().geometry.bodies.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("unequal radii")));
}

/// The NURBS form of a cylinder whose `v` parameter runs at half the rate
/// lies on the exact cylinder, but its trim curves are not in its parameters.
#[test]
fn trim_curves_that_an_exact_surface_cannot_carry_are_reported() {
    use crate::loss::UsdLossCode;

    let source = decode(
        "#usda 1.0\n(\n    metersPerUnit = 1\n    upAxis = \"Z\"\n)\n\
         def Cylinder \"Can\"\n{\n    double height = 0.04\n    double radius = 0.01\n}\n",
    );
    let (written, _) = crate::test_support::encode(source.ir());
    let trims = |text: &str| {
        let result = decode(text);
        let codes = result.report().losses.iter();
        let losses: Vec<String> = codes
            .filter(|loss| loss.code == UsdLossCode::NurbsTrimNotTransferred.kind())
            .map(|loss| loss.message.clone())
            .collect();
        let cylinders = result.ir().geometry.surfaces.iter();
        let cylinders = cylinders.filter(|surface| {
            matches!(
                surface.geometry,
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(_)
                )
            )
        });
        (losses, cylinders.count())
    };
    assert_eq!(trims(&written), (Vec::new(), 1));

    let start = written.find("surface:nurb:vKnots").expect("knots");
    let (head, tail) = written.split_at(start);
    let mut text = head.replace(
        "(0, -0.02000100000011565), (6.283185307179586, 0.02000100000011565)",
        "(0, -0.010000500000057825), (6.283185307179586, 0.010000500000057825)",
    );
    text += &tail
        .replace("0.02000100000011565", "0.010000500000057825")
        .replace("(0, -0.02)", "(0, -0.01)")
        .replace("(0, 0.02)", "(0, 0.01)")
        .replace("(6.283185307179586, -0.02)", "(6.283185307179586, -0.01)")
        .replace("(6.283185307179586, 0.02)", "(6.283185307179586, 0.01)");
    assert_ne!(text, written);
    let (losses, cylinders) = trims(&text);
    assert_eq!(cylinders, 1);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("left out"), "{losses:?}");
}
