// SPDX-License-Identifier: Apache-2.0
//! Design sketches transfer unit tests.

use crate::design::sketch_curve::SketchCurve;
use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const EPS_ANGLE: f64 = 1.0e-12;

const EPS_PARAMETER_VALUE: f64 = 1.0e-12;

#[test]
fn circular_arc_admits_finite_fields_and_keeps_invalid_native_fallback() {
    let mut attributes = std::collections::BTreeMap::from([
        ("CenterX".to_owned(), "1".to_owned()),
        ("CenterY".to_owned(), "2".to_owned()),
        ("Radius".to_owned(), "4".to_owned()),
        ("AngleXU".to_owned(), "0.6".to_owned()),
        ("StartAngle".to_owned(), "0.2".to_owned()),
        ("EndAngle".to_owned(), "1.2".to_owned()),
    ]);
    let arc = super::super::sketch_geometry("ArcOfCircle", &attributes, &mut Vec::new())
        .expect("finite arc");
    assert!(matches!(arc, SketchCurve::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } if center.get() == cadmpeg_ir::math::Point2::new(1.0, 2.0)
        && radius.get() == 4.0
        && (start_angle.get() - 0.8).abs() < EPS_PARAMETER_VALUE
        && (end_angle.get() - 1.8).abs() < EPS_PARAMETER_VALUE));

    attributes.insert("CenterX".to_owned(), "NaN".to_owned());
    let native = super::super::sketch_geometry("ArcOfCircle", &attributes, &mut Vec::new())
        .expect("native arc");
    assert!(matches!(native, SketchCurve::Native { .. }));
}

#[test]
fn circular_arc_normal_selects_counterclockwise_frame_and_bounds() {
    use std::f64::consts::PI;

    for kind in ["ArcOfCircle", "Part::GeomArcOfCircle"] {
        for (start_key, end_key) in [
            ("StartAngle", "EndAngle"),
            ("FirstParameter", "LastParameter"),
        ] {
            for frame in [-PI, 2.44, 0.94, -2.04, 0.0] {
                for normal in [None, Some("1"), Some("-1")] {
                    let mut attributes = std::collections::BTreeMap::from([
                        ("CenterX".to_owned(), "0".to_owned()),
                        ("CenterY".to_owned(), "0".to_owned()),
                        ("Radius".to_owned(), "1".to_owned()),
                        ("AngleXU".to_owned(), frame.to_string()),
                        (start_key.to_owned(), "0.2".to_owned()),
                        (end_key.to_owned(), "1.2".to_owned()),
                    ]);
                    if let Some(normal) = normal {
                        attributes.insert("NormalZ".to_owned(), normal.to_owned());
                    }
                    let SketchCurve::Arc {
                        start_angle,
                        end_angle,
                        ..
                    } = super::super::sketch_geometry(kind, &attributes, &mut Vec::new())
                        .expect("finite arc")
                    else {
                        panic!("circular arc")
                    };
                    assert!(
                        (end_angle.get() - start_angle.get() - 1.0).abs() < EPS_PARAMETER_VALUE
                    );
                    let parameters = if normal == Some("-1") {
                        [1.2, 0.2]
                    } else {
                        [0.2, 1.2]
                    };
                    for (angle, parameter) in [start_angle, end_angle].into_iter().zip(parameters) {
                        let x = (frame + parameter).cos();
                        let y = (frame + parameter).sin();
                        let x = if normal == Some("-1") { -x } else { x };
                        assert!((angle.get().cos() - x).abs() < EPS_PARAMETER_VALUE);
                        assert!((angle.get().sin() - y).abs() < EPS_PARAMETER_VALUE);
                    }
                }
            }
        }
    }
}

/// The X and Y axes of a `FreeCAD` sketch conic with normal `(0, 0, normal_z)`
/// and `AngleXU` `angle_xu`, in sketch coordinates. `gp_Ax2` takes
/// `(normal_z, 0, 0)` as the reference X axis of that normal; the conic's X
/// axis is the reference turned by `angle_xu` about the normal, and its Y
/// axis is the normal crossed with its X axis.
fn conic_frame(normal_z: f64, angle_xu: f64) -> [[f64; 2]; 2] {
    let normal_cross = |vector: [f64; 2]| [-normal_z * vector[1], normal_z * vector[0]];
    let reference = [normal_z, 0.0];
    let turned = normal_cross(reference);
    let (sin, cos) = angle_xu.sin_cos();
    let x = [
        reference[0] * cos + turned[0] * sin,
        reference[1] * cos + turned[1] * sin,
    ];
    [x, normal_cross(x)]
}

fn conic_attributes(fields: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    fields
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

fn assert_point(actual: [f64; 2], expected: [f64; 2]) {
    assert!(
        (actual[0] - expected[0]).abs() < EPS_PARAMETER_VALUE
            && (actual[1] - expected[1]).abs() < EPS_PARAMETER_VALUE,
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn negative_z_rotated_circular_arc_matches_freecad_frame() {
    let center = [1.0, -1.0];
    let (radius, angle_xu, first, last) = (2.0, 0.6, 0.3, 1.4);
    for normal_z in [1.0_f64, -1.0] {
        let attributes = conic_attributes(&[
            ("CenterX", "1"),
            ("CenterY", "-1"),
            ("NormalZ", if normal_z < 0.0 { "-1" } else { "1" }),
            ("Radius", "2"),
            ("AngleXU", "0.6"),
            ("StartAngle", "0.3"),
            ("EndAngle", "1.4"),
        ]);
        let SketchCurve::Arc {
            start_angle,
            end_angle,
            ..
        } = super::super::sketch_geometry("Part::GeomArcOfCircle", &attributes, &mut Vec::new())
            .expect("finite arc")
        else {
            panic!("circular arc")
        };
        let [x, y] = conic_frame(normal_z, angle_xu);
        let freecad = |theta: f64| {
            let (sin, cos) = theta.sin_cos();
            [
                center[0] + radius * (cos * x[0] + sin * y[0]),
                center[1] + radius * (cos * x[1] + sin * y[1]),
            ]
        };
        let sketch = |angle: f64| {
            let (sin, cos) = angle.sin_cos();
            [center[0] + radius * cos, center[1] + radius * sin]
        };
        let [first_point, last_point] = if normal_z < 0.0 {
            [freecad(last), freecad(first)]
        } else {
            [freecad(first), freecad(last)]
        };
        assert_point(sketch(start_angle.get()), first_point);
        assert_point(sketch(end_angle.get()), last_point);
        assert_point(
            sketch(f64::midpoint(start_angle.get(), end_angle.get())),
            freecad(f64::midpoint(first, last)),
        );
    }
}

#[test]
fn negative_z_conics_match_freecad_frame() {
    use std::f64::consts::FRAC_PI_2;

    let sketch_frame = |angle: f64| {
        let (sin, cos) = angle.sin_cos();
        [[cos, sin], [-sin, cos]]
    };
    let at = |origin: [f64; 2], [x, y]: [[f64; 2]; 2], [along_x, along_y]: [f64; 2]| {
        [
            origin[0] + along_x * x[0] + along_y * y[0],
            origin[1] + along_x * x[1] + along_y * y[1],
        ]
    };

    let quarter = FRAC_PI_2.to_string();
    let attributes = conic_attributes(&[
        ("CenterX", "0"),
        ("CenterY", "0"),
        ("NormalX", "0"),
        ("NormalY", "0"),
        ("NormalZ", "-1"),
        ("AngleXU", "0"),
        ("MajorRadius", "2"),
        ("MinorRadius", "1"),
        ("StartAngle", "0"),
        ("EndAngle", quarter.as_str()),
    ]);
    let SketchCurve::Ellipse {
        center,
        major_angle,
        major_radius,
        minor_radius,
        bounds: Some([start, end]),
        turned: false,
    } = super::super::sketch_geometry("Part::GeomArcOfEllipse", &attributes, &mut Vec::new())
        .expect("finite elliptical arc")
    else {
        panic!("bounded ellipse")
    };
    let ellipse = |t: f64| {
        at(
            [center.u, center.v],
            sketch_frame(major_angle.get()),
            [major_radius.get() * t.cos(), minor_radius.get() * t.sin()],
        )
    };
    let frame = conic_frame(-1.0, 0.0);
    let freecad = |theta: f64| at([0.0, 0.0], frame, [2.0 * theta.cos(), theta.sin()]);
    assert_point(ellipse(start.get()), freecad(FRAC_PI_2));
    assert_point(ellipse(end.get()), freecad(0.0));
    assert_point(ellipse(start.get()), [0.0, 1.0]);
    assert_point(ellipse(end.get()), [-2.0, 0.0]);
    let middle = ellipse(f64::midpoint(start.get(), end.get()));
    assert_point(middle, freecad(FRAC_PI_2 / 2.0));
    assert!(middle[0] < 0.0 && middle[1] > 0.0);

    let attributes = conic_attributes(&[
        ("CenterX", "3"),
        ("CenterY", "4"),
        ("NormalZ", "-1"),
        ("AngleXU", "0.3"),
        ("MajorRadius", "5"),
        ("MinorRadius", "2"),
    ]);
    let SketchCurve::Ellipse {
        major_angle,
        bounds: None,
        ..
    } = super::super::sketch_geometry("Part::GeomEllipse", &attributes, &mut Vec::new())
        .expect("finite ellipse")
    else {
        panic!("full ellipse")
    };
    let [major, _] = conic_frame(-1.0, 0.3);
    assert_point([major_angle.get().cos(), major_angle.get().sin()], major);

    let attributes = conic_attributes(&[
        ("CenterX", "1"),
        ("CenterY", "2"),
        ("NormalZ", "-1"),
        ("AngleXU", "0.4"),
        ("MajorRadius", "3"),
        ("MinorRadius", "2"),
        ("StartAngle", "-0.5"),
        ("EndAngle", "0.9"),
    ]);
    let SketchCurve::Hyperbola {
        center,
        major_angle,
        major_radius,
        minor_radius,
        bounds: Some([start, end]),
    } = super::super::sketch_geometry("Part::GeomArcOfHyperbola", &attributes, &mut Vec::new())
        .expect("finite hyperbolic arc")
    else {
        panic!("bounded hyperbola")
    };
    let hyperbola = |t: f64| {
        at(
            [center.u, center.v],
            sketch_frame(major_angle.get()),
            [major_radius.get() * t.cosh(), minor_radius.get() * t.sinh()],
        )
    };
    let frame = conic_frame(-1.0, 0.4);
    let freecad = |u: f64| at([1.0, 2.0], frame, [3.0 * u.cosh(), 2.0 * u.sinh()]);
    assert!(start < end);
    assert_point(hyperbola(start), freecad(0.9));
    assert_point(hyperbola(end), freecad(-0.5));

    let attributes = conic_attributes(&[
        ("CenterX", "-1"),
        ("CenterY", "3"),
        ("NormalZ", "-1"),
        ("AngleXU", "-0.7"),
        ("Focal", "1.5"),
        ("StartAngle", "-1"),
        ("EndAngle", "2"),
    ]);
    let SketchCurve::Parabola {
        vertex,
        axis_angle,
        focal_length,
        bounds: Some([start, end]),
    } = super::super::sketch_geometry("Part::GeomArcOfParabola", &attributes, &mut Vec::new())
        .expect("finite parabolic arc")
    else {
        panic!("bounded parabola")
    };
    let parabola = |t: f64| {
        at(
            [vertex.u, vertex.v],
            sketch_frame(axis_angle.get()),
            [t * t / (4.0 * focal_length.get()), t],
        )
    };
    let frame = conic_frame(-1.0, -0.7);
    let freecad = |u: f64| at([-1.0, 3.0], frame, [u * u / 6.0, u]);
    assert!(start < end);
    assert_point(parabola(start), freecad(2.0));
    assert_point(parabola(end), freecad(-1.0));
}

#[test]
fn malformed_or_off_axis_conic_normal_keeps_geometry_with_loss() {
    for kind in [
        "Part::GeomCircle",
        "Part::GeomArcOfCircle",
        "Part::GeomEllipse",
        "Part::GeomArcOfEllipse",
        "Part::GeomArcOfHyperbola",
        "Part::GeomArcOfParabola",
    ] {
        let base = conic_attributes(&[
            ("CenterX", "0"),
            ("CenterY", "0"),
            ("Radius", "1"),
            ("MajorRadius", "2"),
            ("MinorRadius", "1"),
            ("Focal", "1"),
            ("AngleXU", "0.2"),
            ("StartAngle", "0.1"),
            ("EndAngle", "0.9"),
        ]);
        let mut axial = base.clone();
        axial.insert("NormalZ".to_owned(), "-1".to_owned());
        assert!(
            !matches!(
                super::super::sketch_geometry(kind, &axial, &mut Vec::new()),
                Ok(SketchCurve::Native { .. }) | Err(_)
            ),
            "{kind} with normal -Z"
        );
        let normals: [&[(&str, &str)]; 7] = [
            &[("NormalZ", "nan")],
            &[("NormalZ", "")],
            &[("NormalZ", "-1x")],
            &[("NormalZ", "inf")],
            &[("NormalX", "1"), ("NormalZ", "0")],
            &[("NormalY", "0.6"), ("NormalZ", "-0.8")],
            &[("NormalZ", "-0.5")],
        ];
        for normal in normals {
            let mut attributes = base.clone();
            attributes.extend(conic_attributes(normal));
            let mut losses = Vec::new();
            assert!(
                !matches!(
                    super::super::sketch_geometry(kind, &attributes, &mut losses),
                    Ok(SketchCurve::Native { .. }) | Err(_)
                ),
                "{kind} {normal:?}"
            );
            assert_eq!(losses.len(), 1);
            assert_eq!(losses[0].code.local_code(), "sketch.conic-normal-assumed");
        }
    }
}

#[test]
fn negative_z_conic_angle_keys_other_than_angle_xu_charge_the_unreflected_reading() {
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
    let cases: [Case; 4] = [
        ("Part::GeomEllipse", &[("MajorAngle", "0.25")], "MajorAngle"),
        (
            "Part::GeomEllipse",
            &[("MajorAxisX", "1"), ("MajorAxisY", "1")],
            "MajorAxisX, MajorAxisY",
        ),
        (
            "Part::GeomArcOfHyperbola",
            &[("MajorAngle", "0.25")],
            "MajorAngle",
        ),
        (
            "Part::GeomArcOfParabola",
            &[("AxisAngle", "0.25")],
            "AxisAngle",
        ),
    ];
    for (kind, keys, named) in cases {
        let mut attributes = conic_attributes(&[
            ("CenterX", "0"),
            ("CenterY", "0"),
            ("MajorRadius", "2"),
            ("MinorRadius", "1"),
            ("Focal", "1"),
            ("StartAngle", "0.1"),
            ("EndAngle", "0.9"),
        ]);
        attributes.extend(conic_attributes(keys));
        let mut losses = Vec::new();
        assert!(!matches!(
            super::super::sketch_geometry(kind, &attributes, &mut losses),
            Ok(SketchCurve::Native { .. }) | Err(_)
        ));
        assert!(losses.is_empty(), "{kind} {named} under +Z");
        attributes.insert("NormalZ".to_owned(), "-1".to_owned());
        assert!(!matches!(
            super::super::sketch_geometry(kind, &attributes, &mut losses),
            Ok(SketchCurve::Native { .. }) | Err(_)
        ));
        assert_eq!(losses.len(), 1, "{kind} {named}");
        assert_eq!(losses[0].code.local_code(), "sketch.conic-normal-assumed");
        assert!(
            losses[0].message.starts_with(named),
            "{}",
            losses[0].message
        );
    }
    let mut attributes = conic_attributes(&[
        ("CenterX", "0"),
        ("CenterY", "0"),
        ("MajorRadius", "2"),
        ("MinorRadius", "1"),
        ("AngleXU", "0.25"),
        ("NormalZ", "-1"),
    ]);
    let mut losses = Vec::new();
    super::super::sketch_geometry("Part::GeomEllipse", &attributes, &mut losses).expect("ellipse");
    assert!(losses.is_empty());
    attributes.insert("MajorAngle".to_owned(), "0.25".to_owned());
    super::super::sketch_geometry("Part::GeomEllipse", &attributes, &mut losses).expect("ellipse");
    assert_eq!(losses.len(), 1);
}

#[test]
fn negative_z_full_circle_keeps_center_and_radius() {
    let attributes = conic_attributes(&[
        ("CenterX", "1"),
        ("CenterY", "-2"),
        ("NormalZ", "-1"),
        ("AngleXU", "0.6"),
        ("Radius", "3"),
    ]);
    let SketchCurve::Circle { center, radius } =
        super::super::sketch_geometry("Part::GeomCircle", &attributes, &mut Vec::new())
            .expect("finite circle")
    else {
        panic!("full circle")
    };
    assert_point([center.u, center.v], [1.0, -2.0]);
    assert!((radius.get() - 3.0).abs() < EPS_PARAMETER_VALUE);
}

#[test]
fn negative_z_conic_maps_only_angle_xu_to_sketch_angle() {
    use std::f64::consts::PI;

    let assert_angle = |actual: f64, expected: f64| {
        assert_point(
            [actual.cos(), actual.sin()],
            [expected.cos(), expected.sin()],
        );
    };
    let ellipse = |fields: &[(&str, &str)]| {
        let mut attributes = conic_attributes(&[
            ("CenterX", "0"),
            ("CenterY", "0"),
            ("NormalZ", "-1"),
            ("MajorRadius", "2"),
            ("MinorRadius", "1"),
        ]);
        attributes.extend(conic_attributes(fields));
        let SketchCurve::Ellipse { major_angle, .. } =
            super::super::sketch_geometry("Part::GeomEllipse", &attributes, &mut Vec::new())
                .expect("finite ellipse")
        else {
            panic!("full ellipse")
        };
        major_angle.get()
    };
    assert_angle(ellipse(&[("MajorAngle", "0.25"), ("AngleXU", "0.1")]), 0.25);
    assert_angle(ellipse(&[("MajorAngle", "0.25")]), 0.25);
    assert_angle(ellipse(&[("AngleXU", "0.1")]), PI - 0.1);

    let hyperbola = |fields: &[(&str, &str)]| {
        let mut attributes = conic_attributes(&[
            ("CenterX", "0"),
            ("CenterY", "0"),
            ("NormalZ", "-1"),
            ("MajorRadius", "2"),
            ("MinorRadius", "1"),
        ]);
        attributes.extend(conic_attributes(fields));
        let SketchCurve::Hyperbola { major_angle, .. } =
            super::super::sketch_geometry("Part::GeomHyperbola", &attributes, &mut Vec::new())
                .expect("finite hyperbola")
        else {
            panic!("full hyperbola")
        };
        major_angle.get()
    };
    assert_angle(
        hyperbola(&[("AngleXU", "0.1"), ("MajorAngle", "0.25")]),
        PI - 0.1,
    );
    assert_angle(hyperbola(&[("MajorAngle", "0.25")]), 0.25);

    let parabola = |fields: &[(&str, &str)]| {
        let mut attributes = conic_attributes(&[
            ("CenterX", "0"),
            ("CenterY", "0"),
            ("NormalZ", "-1"),
            ("Focal", "1"),
        ]);
        attributes.extend(conic_attributes(fields));
        let SketchCurve::Parabola { axis_angle, .. } =
            super::super::sketch_geometry("Part::GeomParabola", &attributes, &mut Vec::new())
                .expect("finite parabola")
        else {
            panic!("full parabola")
        };
        axis_angle.get()
    };
    assert_angle(
        parabola(&[("AngleXU", "0.1"), ("AxisAngle", "0.25")]),
        PI - 0.1,
    );
    assert_angle(parabola(&[("AxisAngle", "0.25")]), 0.25);
}

#[test]
fn transfers_application_saved_rotated_conics_and_profile_chain() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
    let bytes = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/freecad_fcstd/fixtures/sketch_conics.FCStd"
    ));
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("application-saved conic fixture");
    let design = &result.ir().design;
    assert_eq!(design.sketch_entities.len(), 7);
    let [sketch] = design.sketches.as_slice() else {
        panic!("one authored conic sketch")
    };
    let feature = design
        .features
        .iter()
        .find(|feature| feature.id == sketch.owner)
        .unwrap();
    assert_eq!(feature.name.as_deref(), Some("ConicWitness"));
    assert!(design
        .sketch_entities
        .iter()
        .all(|entity| entity.sketch == sketch.id));
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("placed sketch")
    };
    let frame = plane.resolved.as_ref().expect("identity sketch placement");
    assert_eq!(
        frame.origin.get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)
    );
    assert_eq!(
        *frame.z_axis.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
    assert_eq!(
        *frame.x_axis.as_raw(),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
    );
    let curve = |index: usize| {
        let EntityDefinition::Free(curve) = &design.sketch_entities[index].definition else {
            panic!("curve {index}")
        };
        curve
    };
    assert!(
        matches!(curve(0), PlanarCurve::Arc { center, radius, start, end }
        if center.get().u.abs() < EPS_PARAMETER_VALUE && center.get().v.abs() < EPS_PARAMETER_VALUE
        && (radius.get() - 8.0).abs() < EPS_PARAMETER_VALUE
        && (start.get() - 0.65).abs() < EPS_PARAMETER_VALUE && (end.get() - 1.83).abs() < EPS_PARAMETER_VALUE)
    );
    for (index, expected_start, expected_end) in [
        (
            1,
            [8.0 * 0.65_f64.cos(), 8.0 * 0.65_f64.sin()],
            [12.0, 10.0],
        ),
        (
            2,
            [12.0, 10.0],
            [8.0 * 1.83_f64.cos(), 8.0 * 1.83_f64.sin()],
        ),
    ] {
        let PlanarCurve::Line { start, end } = curve(index) else {
            panic!("line {index}")
        };
        for (actual, expected) in [start.get().u, start.get().v, end.get().u, end.get().v]
            .into_iter()
            .zip(expected_start.into_iter().chain(expected_end))
        {
            assert!((actual - expected).abs() < EPS_PARAMETER_VALUE);
        }
    }
    for (index, center_expected, radii_expected, angle_expected, range_expected) in [
        (
            3,
            [30.0, 0.0],
            [11.0, 4.0],
            0.53,
            Some([std::f64::consts::TAU - 0.42, std::f64::consts::TAU + 1.37]),
        ),
        (4, [0.0, 30.0], [9.0, 3.0], 0.71, None),
    ] {
        let PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range,
        } = curve(index)
        else {
            panic!("ellipse {index}")
        };
        for (actual, expected) in [
            center.get().u,
            center.get().v,
            radii[0].get(),
            radii[1].get(),
        ]
        .into_iter()
        .zip(center_expected.into_iter().chain(radii_expected))
        {
            assert!((actual - expected).abs() < EPS_PARAMETER_VALUE);
        }
        assert!(
            (major.get()[1].atan2(major.get()[0]) - angle_expected).abs() < EPS_PARAMETER_VALUE
        );
        match (range, range_expected) {
            (Some([start, end]), Some([a, b])) => {
                assert!((start.get() - a).abs() < EPS_PARAMETER_VALUE);
                assert!((end.get() - b).abs() < EPS_PARAMETER_VALUE);
            }
            (None, None) => (),
            _ => panic!("ellipse range {index}"),
        }
    }
    let PlanarCurve::Hyperbola {
        center,
        major,
        radii,
        range: Some([start, end]),
    } = curve(5)
    else {
        panic!("hyperbola")
    };
    for (actual, expected) in [
        center.get().u,
        center.get().v,
        radii[0].get(),
        radii[1].get(),
        major.get()[1].atan2(major.get()[0]),
        start.get(),
        end.get(),
    ]
    .into_iter()
    .zip([30.0, 30.0, 7.0, 3.0, 0.47, -0.63, 0.88])
    {
        assert!((actual - expected).abs() < EPS_PARAMETER_VALUE);
    }
    let PlanarCurve::Parabola {
        vertex,
        axis,
        focal,
        range: Some([start, end]),
    } = curve(6)
    else {
        panic!("parabola")
    };
    for (actual, expected) in [
        vertex.get().u,
        vertex.get().v,
        focal.get(),
        axis.get()[1].atan2(axis.get()[0]),
        start.get(),
        end.get(),
    ]
    .into_iter()
    .zip([60.0, 20.0, 4.0, 0.67, -2.1, 2.4])
    {
        assert!((actual - expected).abs() < EPS_PARAMETER_VALUE);
    }
    assert!(result
        .ir()
        .geometry
        .shells
        .iter()
        .any(|shell| shell.wire_edges().count() == 3));
    assert_valid_document(result.ir());
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
}

#[test]
fn rejects_malformed_sketch_record_counts() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="2">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let error = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect_err("count mismatch");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn omits_external_cache_without_its_reserved_axis_prefix() {
    for external_geo in [
        r#"<GeometryList count="1"><Geometry type="Part::GeomCircle" ref="Source.Edge1"><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry></GeometryList>"#,
        r#"<GeometryList count="2"><Geometry type="Part::GeomLineSegment" id="-1"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry><Geometry type="Part::GeomLineSegment" id="0"><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry></GeometryList>"#,
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList">{external_geo}</Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#
        );
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("live references do not depend on cache prefix");
        assert!(decoded.report().losses.iter().any(|loss| loss.code
            == crate::loss::FreecadLossCode::SketchExternalCacheUnresolved
                .note("")
                .code));
        let [entity] = decoded.ir().design.sketch_entities.as_slice() else {
            panic!("one linked geometry")
        };
        assert_eq!(external_selector(entity).as_deref(), Some("Edge1"));
        assert!(matches!(
            &entity.definition,
            cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined { solved: None, .. }
        ));
        assert!(cadmpeg_ir::validate_neutral(decoded.ir()).unwrap().is_ok());
    }
}

#[test]
fn associates_external_carriers_by_ref_and_retains_link_groups() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Source" sub="Edge1"/><Link obj="Source" sub="Edge2"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="5">
<Geometry type="Part::GeomLineSegment" id="-1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomCircle" id="1" ref="Source.Edge2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge2" Flags="0"/></GeoExtensions><Circle CenterX="2" CenterY="3" Radius="1"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="2" ref="Source.Edge2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge2" Flags="0"/></GeoExtensions><LineSegment StartX="2" StartY="3" EndX="4" EndY="3"/></Geometry>
<Geometry type="Part::GeomPoint" id="3" ref="Source.Edge1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge1" Flags="0"/></GeoExtensions><GeomPoint X="5" Y="6" Z="0"/></Geometry>
</GeometryList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("external carrier groups");
    let entities = &result.ir().design.sketch_entities;
    assert_eq!(entities.len(), 3);
    let entity = |suffix: &str| {
        entities
            .iter()
            .find(|entity| entity.id.as_str().ends_with(suffix))
            .unwrap()
    };
    let first = entity(":external:0");
    let second = entity(":external:1");
    let third = entity(":external:2");
    assert_eq!(external_selector(first).as_deref(), Some("Edge2"));
    assert_eq!(external_selector(second).as_deref(), Some("Edge2"));
    assert_eq!(external_selector(third).as_deref(), Some("Edge1"));
    let property = cadmpeg_core::serde_erase::json::to_value(&first.source_settings).unwrap();
    assert_eq!(
        property["fcstd:external_link_property"]["value"]["value"],
        "fcstd:native:property#Sketch:ExternalGeometry"
    );
    assert_eq!(first.source_settings, second.source_settings);
    assert_eq!(first.source_settings, third.source_settings);
    assert!(matches!(
        &first.definition,
        EntityDefinition::Defined {
            solved: Some(PlanarCurve::Circle { .. }),
            ..
        }
    ));
    assert!(matches!(
        &second.definition,
        EntityDefinition::Defined {
            solved: Some(PlanarCurve::Line { .. }),
            ..
        }
    ));
    assert!(matches!(
        &third.definition,
        EntityDefinition::Defined {
            solved: Some(PlanarCurve::Point(_)),
            ..
        }
    ));
}

#[test]
fn retains_missing_external_carrier_without_a_link() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomPoint" id="1" ref="Missing.Edge1" flags="8"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Missing.Edge1" Flags="8"/></GeoExtensions><GeomPoint X="2" Y="3" Z="0"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("missing external carrier");
    let entity = &result.ir().design.sketch_entities[0];
    assert_eq!(external_selector(entity), None);
    assert!(entity.source_settings.is_empty());
    assert!(matches!(
        &entity.definition,
        cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined {
            solved: Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(_)),
            ..
        }
    ));
}

#[test]
fn unmatched_external_cache_retains_geometry_without_inventing_a_live_dependency() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomCircle" id="1" ref="Source.Edge2"><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry>
</GeometryList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("unmatched optional cache");
    let cached = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| {
            matches!(
                &entity.definition,
                cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined {
                    solved: Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Circle { .. }),
                    ..
                }
            )
        })
        .expect("cached circle");
    assert_eq!(external_selector(cached), None);
    assert!(decoded.report().losses.iter().any(|loss| loss.code
        == crate::loss::FreecadLossCode::SketchExternalReferenceUnresolved
            .note("")
            .code));
    assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
}

#[test]
fn rejects_nested_and_duplicate_sketch_value_roots() {
    for (property_name, type_name, root) in [
        ("Geometry", "Part::PropertyGeometryList", "GeometryList"),
        (
            "Constraints",
            "Sketcher::PropertyConstraintList",
            "ConstraintList",
        ),
    ] {
        for value in [
            format!("<Wrapper><{root} count=\"0\"/></Wrapper>"),
            format!("<{root} count=\"0\"/><{root} count=\"0\"/>"),
        ] {
            let document = format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="{property_name}" type="{type_name}">{value}</Property>
</Properties></Object></ObjectData></Document>"#
            );
            let error = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(&document)),
                    &DecodeOptions::default(),
                )
                .expect_err("misframed sketch value root");
            assert!(matches!(
                error,
                cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(_))
            ));
        }
    }
}

#[test]
fn rejects_declared_geometry_with_the_wrong_carrier_tag() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
<Geometry type="Part::GeomLineSegment"><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let error = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect_err("carrier mismatch");
    assert!(error.to_string().contains("declares Part::GeomLineSegment"));
    assert!(error.to_string().contains("expected <LineSegment>"));
}

#[test]
fn dense_unconstrained_geometry_does_not_exhaust_profile_matching() {
    use std::fmt::Write;

    let dense_count = 4096;
    let mut dense = String::new();
    for _ in 0..dense_count {
        dense.push_str(
            r#"<Geometry type="Part::GeomLineSegment"><LineSegment StartX="1" StartY="1" EndX="2" EndY="1"/></Geometry>"#,
        );
    }
    let mut document = String::from(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Dense" id="1"/><Object type="Sketcher::SketchObject" name="Triangle" id="2"/></Objects>
<ObjectData Count="2">"#,
    );
    write!(
        document,
        r#"<Object name="Dense"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="{dense_count}">{dense}</GeometryList></Property>
</Properties></Object>
<Object name="Triangle"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="1" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="1" EndX="0" EndY="0"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#
    )
    .unwrap();
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .expect("two sketches");
    let count = |name: &str| {
        result
            .ir()
            .design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch.as_str().ends_with(&format!("#{name}")))
            .count()
    };
    assert_eq!(count("Dense"), dense_count);
    assert_eq!(count("Triangle"), 3);
}

#[test]
fn transfers_geom_point_carrier() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
<Geometry type="Part::GeomPoint"><GeomPoint X="1.25" Y="-2.5" Z="3.75"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("point carrier");
    assert!(matches!(&result.ir().design.sketch_entities[0].definition,
        cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(position))
        if position.get() == cadmpeg_ir::math::Point2::new(1.25, -2.5)));
}

#[test]
fn rejects_point_alias_for_geom_point() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
<Geometry type="Part::GeomPoint"><Point X="1.25" Y="-2.5"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let error = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect_err("unregistered point carrier");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn an_unreadable_sketch_placement_leaves_the_frame_unresolved_and_keeps_the_curves() {
    for placement in [
        r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0"/></Property>"#,
        r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="NaN"/></Property>"#,
        r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="0"/></Property>"#,
        r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1"/><PropertyPlacement Px="2"/></Property>"#,
        r#"<Property name="Placement" type="App::PropertyString"><String value="0"/></Property>"#,
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
<Geometry type="Part::GeomPoint"><GeomPoint X="1.25" Y="-2.5" Z="3.75"/></Geometry>
</GeometryList></Property>
{placement}
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("a sketch with an unreadable placement");
        let ir = result.ir();
        let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) =
            &ir.design.sketches[0].plane
        else {
            panic!("placed sketch")
        };
        assert!(plane.resolved.is_none(), "{placement}");
        assert_eq!(ir.design.sketch_entities.len(), 1, "{placement}");
        let given_up = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.message
                    .starts_with("record fcstd:native:property#Sketch:Placement given up")
            })
            .count();
        assert_eq!(given_up, 1, "{placement}: {:?}", result.report().losses);
        assert_valid_document(ir);
    }
}

#[test]
fn follows_freecad_null_axis_fallback_for_sketch_placements() {
    for (angle, axis, expected_normal, expected_x_axis) in [
        (
            0.0,
            "Ox=\"0\" Oy=\"0\" Oz=\"0\"",
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        ),
        (
            std::f64::consts::FRAC_PI_2,
            "Ox=\"0\" Oy=\"0\" Oz=\"0\"",
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
        ),
        (
            std::f64::consts::FRAC_PI_2,
            "Ox=\"1e-20\" Oy=\"0\" Oz=\"0\"",
            cadmpeg_ir::math::Vector3::new(0.0, -1.0, 0.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        ),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="2" Pz="3" Q0="0" Q1="1" Q2="0" Q3="0" A="{angle}" {axis}/></Property>
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("null-axis sketch placement");
        let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) =
            &result.ir().design.sketches[0].plane
        else {
            panic!("placed sketch")
        };
        let frame = plane.resolved.as_ref().expect("resolved sketch placement");
        let (origin, normal, x_axis) = (
            frame.origin.get(),
            *frame.z_axis.as_raw(),
            *frame.x_axis.as_raw(),
        );
        assert_eq!(origin, cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0));
        assert!((normal.x - expected_normal.x).abs() < f64::EPSILON * 16.0);
        assert!((normal.y - expected_normal.y).abs() < f64::EPSILON * 16.0);
        assert!((normal.z - expected_normal.z).abs() < f64::EPSILON * 16.0);
        assert!((x_axis.x - expected_x_axis.x).abs() < f64::EPSILON * 16.0);
        assert!((x_axis.y - expected_x_axis.y).abs() < f64::EPSILON * 16.0);
        assert!((x_axis.z - expected_x_axis.z).abs() < f64::EPSILON * 16.0);
        assert!(crate::test_support::validate_native(result.ir()).is_empty());
        assert_valid_document(result.ir());
    }
}

#[test]
fn accepts_nonzero_sketch_quaternion_below_machine_epsilon() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="2" Pz="3" Q0="0" Q1="1e-20" Q2="0" Q3="1e-20"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("nonzero sketch quaternion");
    let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) =
        &result.ir().design.sketches[0].plane
    else {
        panic!("placed sketch")
    };
    let frame = plane.resolved.as_ref().expect("resolved sketch placement");
    let (origin, normal, x_axis) = (
        frame.origin.get(),
        *frame.z_axis.as_raw(),
        *frame.x_axis.as_raw(),
    );
    assert_eq!(origin, cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0));
    assert!(normal.x > 1.0 - f64::EPSILON * 16.0);
    assert!(normal.y.abs() < f64::EPSILON * 16.0);
    assert!(normal.z.abs() < f64::EPSILON * 16.0);
    assert!(x_axis.x.abs() < f64::EPSILON * 16.0);
    assert!(x_axis.y.abs() < f64::EPSILON * 16.0);
    assert!(x_axis.z < -1.0 + f64::EPSILON * 16.0);
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn rejects_malformed_constraint_operand_lists() {
    for document in [
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain Type="20" ElementIds="0 bad" ElementPositions="0 0"/></ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain Type="20" First="0" FirstPos="invalid"/></ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#,
    ] {
        let error = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect_err("malformed constraint operand list");
        assert!(matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(_))
        ));
    }
}

#[test]
fn distinguishes_missing_malformed_and_explicit_constraint_types() {
    for (type_attribute, expected_kind) in [
        (None, "missing_type"),
        (Some("bad"), "malformed_type"),
        (Some("99"), "unknown_future_constraint"),
    ] {
        let type_attribute =
            type_attribute.map_or_else(String::new, |value| format!(" Type=\"{value}\""));
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain{type_attribute} First="0" FirstPos="0"/></ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("constraint type admission");
        let cadmpeg_ir::design::ops::sketch::SketchRelation::Native { kind, .. } =
            &result.ir().design.sketch_constraints[0].relation
        else {
            panic!("invalid or future family selected a neutral constraint")
        };
        assert_eq!(kind.as_str(), format!("fcstd:{expected_kind}"));
        assert_valid_document(result.ir());
    }

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain Type="0" First="0" FirstPos="0"/></ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("explicit disabled constraint");
    assert!(matches!(&result.ir().design.sketch_constraints[0].relation,
        cadmpeg_ir::design::ops::sketch::SketchRelation::Native { kind, .. }
            if kind.as_str() == "fcstd:none"));
    assert_valid_document(result.ir());
}

#[test]
fn retains_unknown_and_ambiguous_sketch_carriers_as_native() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="2">
<Geometry type="Vendor::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="1" StartY="0" EndX="2" EndY="0"/><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("unknown and ambiguous carriers");
    let entities = &result.ir().design.sketch_entities;
    assert_eq!(entities.len(), 2);
    for (entity, kind) in entities.iter().zip([
        "fcstd:Vendor::GeomLineSegment",
        "fcstd:Part::GeomLineSegment",
    ]) {
        let EntityDefinition::Defined { form, solved: None } = &entity.definition else {
            panic!("native entity")
        };
        assert!(matches!(form.as_ref(), EntityForm::Native(actual) if actual.as_str() == kind));
    }
    assert_valid_document(result.ir());
}

#[test]
pub(crate) fn transfers_point_and_elliptical_sketch_geometry_without_fabricated_defaults() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, PlanarCurve};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="6">
 <Geometry type="Part::GeomPoint"><GeomPoint X="1" Y="2" Z="0"/></Geometry>
 <Geometry type="Part::GeomEllipse"><Ellipse CenterX="3" CenterY="4" MajorRadius="6" MinorRadius="2" MajorAxisX="0" MajorAxisY="1"/></Geometry>
 <Geometry type="Part::GeomArcOfEllipse"><ArcOfEllipse CenterX="0" CenterY="0" MajorRadius="5" MinorRadius="3" MajorAngle="0.25" FirstParameter="0.5" LastParameter="1.5"/></Geometry>
 <Geometry type="Part::GeomCircle"><Circle CenterX="9" CenterY="9"/></Geometry>
 <Geometry type="Part::GeomCircle"><UID value="41"/><Circle CenterX="7" CenterY="8" Radius="0"/></Geometry>
 <Geometry type="Part::GeomLineSegment"><UID value="42"/><LineSegment StartX="1" StartY="3" EndX="2" EndY="4"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("sketch geometry");
    let entities = &result.ir().design.sketch_entities;
    assert!(
        matches!(&entities[0].definition, EntityDefinition::Free(PlanarCurve::Point(position))
        if position.get() == cadmpeg_ir::math::Point2::new(1.0, 2.0))
    );
    assert!(
        matches!(&entities[1].definition, EntityDefinition::Free(PlanarCurve::Ellipse { major, range: None, .. })
        if (major.get()[1].atan2(major.get()[0]) - std::f64::consts::FRAC_PI_2).abs() < EPS_ANGLE)
    );
    assert!(
        matches!(&entities[2].definition, EntityDefinition::Free(PlanarCurve::Ellipse { range: Some([start, end]), .. })
        if start.get() == 0.5 && end.get() == 1.5)
    );
    assert!(
        matches!(&entities[3].definition, EntityDefinition::Defined { form, solved: None } if matches!(form.as_ref(), EntityForm::Native(_)))
    );
    assert!(
        matches!(&entities[4].definition, EntityDefinition::Free(PlanarCurve::Point(position))
        if position.get() == cadmpeg_ir::math::Point2::new(7.0, 8.0))
    );
    assert!(
        matches!(&entities[5].definition, EntityDefinition::Free(PlanarCurve::Line { start, end })
        if start.get() == cadmpeg_ir::math::Point2::new(1.0, 3.0) && end.get() == cadmpeg_ir::math::Point2::new(2.0, 4.0))
    );
}

#[test]
pub(crate) fn transfers_full_and_bounded_sketch_conics() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Conics" id="1"/></Objects>
<ObjectData Count="1"><Object name="Conics"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="6">
 <Geometry type="Part::GeomHyperbola"><Hyperbola CenterX="1" CenterY="2" AngleXU="0.25" MajorRadius="5" MinorRadius="3"/></Geometry>
 <Geometry type="Part::GeomArcOfHyperbola"><ArcOfHyperbola CenterX="2" CenterY="3" AngleXU="0.5" MajorRadius="7" MinorRadius="4" StartAngle="-1" EndAngle="1.5"/></Geometry>
 <Geometry type="Part::GeomParabola"><Parabola CenterX="3" CenterY="4" AngleXU="0.75" Focal="2"/></Geometry>
 <Geometry type="Part::GeomArcOfParabola"><ArcOfParabola CenterX="4" CenterY="5" AngleXU="1" Focal="2.5" StartAngle="-2" EndAngle="3"/></Geometry>
 <Geometry type="Part::GeomArcOfCircle"><ArcOfCircle CenterX="0" CenterY="0" Radius="4" AngleXU="0.6" StartAngle="0.2" EndAngle="1.2"/></Geometry>
 <Geometry type="Part::GeomArcOfEllipse"><ArcOfEllipse CenterX="0" CenterY="1" AngleXU="0.3" MajorRadius="6" MinorRadius="2" StartAngle="0.4" EndAngle="1.4"/></Geometry>
</GeometryList></Property></Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("sketch conics");
    let entities = &result.ir().design.sketch_entities;
    assert_eq!(entities.len(), 6);
    assert!(matches!(
        &entities[0].definition,
        EntityDefinition::Free(PlanarCurve::Hyperbola { range: None, .. })
    ));
    assert!(
        matches!(&entities[1].definition, EntityDefinition::Free(PlanarCurve::Hyperbola { range: Some([start, end]), .. })
        if start.get() == -1.0 && end.get() == 1.5)
    );
    assert!(
        matches!(&entities[2].definition, EntityDefinition::Free(PlanarCurve::Parabola { focal, range: None, .. }) if focal.get() == 2.0)
    );
    assert!(
        matches!(&entities[3].definition, EntityDefinition::Free(PlanarCurve::Parabola { focal, range: Some([start, end]), .. })
        if focal.get() == 2.5 && start.get() == -2.0 && end.get() == 3.0)
    );
    assert!(
        matches!(&entities[4].definition, EntityDefinition::Free(PlanarCurve::Arc { start, end, .. })
        if (start.get() - 0.8).abs() < EPS_PARAMETER_VALUE && (end.get() - 1.8).abs() < EPS_PARAMETER_VALUE)
    );
    assert!(matches!(
        &entities[5].definition,
        EntityDefinition::Free(PlanarCurve::Ellipse { range: Some(_), .. })
    ));
    assert!(result.report().losses.is_empty());
    assert_valid_document(result.ir());
}

#[test]
pub(crate) fn transfers_bounded_rational_sketch_nurbs() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
 <Geometry type="Part::GeomBSplineCurve"><BSplineCurve PolesCount="3" KnotsCount="2" Degree="2" IsPeriodic="0">
  <Pole X="0" Y="0" Z="0" Weight="1"/>
  <Pole X="1" Y="2" Z="0" Weight="0.5"/>
  <Pole X="3" Y="0" Z="0" Weight="1"/>
  <Knot Value="0" Mult="3"/>
  <Knot Value="1" Mult="3"/>
 </BSplineCurve></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("sketch NURBS");
    assert!(matches!(&result.ir().design.sketch_entities[0].definition,
        cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(cadmpeg_ir::design::ops::sketch::PlanarCurve::Nurbs(curve))
            if curve.degree() == 2 && !curve.periodic()
            && curve.knots().as_slice() == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
            && curve.control_points().len() == 3
            && curve.pole_rows().weights() == Some(vec![1.0, 0.5, 1.0])
    ));
}

#[test]
fn symmetry_uses_the_third_operand_kind_and_position() {
    use cadmpeg_ir::design::ops::sketch::{Operand, SketchRelation};
    use cadmpeg_ir::design::selection::PrincipalEntity;

    for (name, operands, expected) in [
        (
            "root point",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="-1" ThirdPos="1""#,
            "root",
        ),
        (
            "circle center",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="5" ThirdPos="3""#,
            "center",
        ),
        (
            "line midpoint",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="1" ThirdPos="3""#,
            "native",
        ),
        (
            "point entity",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="4" ThirdPos="0""#,
            "point",
        ),
        (
            "whole line",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="1" ThirdPos="0""#,
            "line",
        ),
        (
            "vertical axis",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="-2" ThirdPos="0""#,
            "vertical",
        ),
        (
            "whole circle",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="5" ThirdPos="0""#,
            "native",
        ),
        (
            "root point element lists",
            r#"ElementIds="0 2 -1" ElementPositions="1 1 1""#,
            "root",
        ),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="6">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="-2" StartY="-1" EndX="2" EndY="-1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="2" StartY="-1" EndX="2" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="2" StartY="1" EndX="-2" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="-2" StartY="1" EndX="-2" EndY="-1"/></Geometry>
<Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry>
<Geometry type="Part::GeomCircle"><Circle CenterX="0" CenterY="0" Radius="5"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Type="14" {operands}/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#
        );
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect(name);
        let [constraint] = decoded.ir().design.sketch_constraints.as_slice() else {
            panic!("{name}: one constraint")
        };
        match expected {
            "native" => assert!(
                matches!(&constraint.relation, SketchRelation::Native { .. }),
                "{name}"
            ),
            _ => {
                let SketchRelation::Symmetric { a, b, about } = &constraint.relation else {
                    panic!("{name}: symmetric relation")
                };
                assert!(
                    matches!(a, Operand::Entity(id) if id.as_str().ends_with(":1:start")),
                    "{name}"
                );
                assert!(
                    matches!(b, Operand::Entity(id) if id.as_str().ends_with(":3:start")),
                    "{name}"
                );
                let matches_about = match (expected, about) {
                    ("root", Operand::Frame(PrincipalEntity::Origin)) => true,
                    ("vertical", Operand::Frame(PrincipalEntity::YAxis)) => true,
                    ("center", Operand::Entity(id)) => id.as_str().ends_with(":6:center"),
                    ("point", Operand::Entity(id)) => id.as_str().ends_with(":5"),
                    ("line", Operand::Entity(id)) => id.as_str().ends_with(":2"),
                    _ => false,
                };
                assert!(matches_about, "{name}: {about:?}");
            }
        }
        let native_losses = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code
                    == crate::loss::FreecadLossCode::SketchNativeConstraint
                        .note("")
                        .code
            })
            .collect::<Vec<_>>();
        if expected == "native" {
            assert_eq!(native_losses.len(), 1);
            assert_eq!(
                native_losses[0].severity,
                cadmpeg_ir::report::Severity::Blocking
            );
        } else {
            assert!(native_losses.is_empty(), "{name}");
            assert_valid_document(decoded.ir());
        }
    }
}

#[test]
pub(crate) fn neutralizes_symmetric_locus_distance_and_point_on_object_constraints() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/><Object type="Part::Feature" name="Source" id="2"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="4">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="4">
 <Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
 <Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="1" EndX="1" EndY="1"/></Geometry>
 <Geometry type="Part::GeomLineSegment"><LineSegment StartX="0.5" StartY="-1" EndX="0.5" EndY="2"/></Geometry>
<Geometry type="Part::GeomPoint"><GeomPoint X="2" Y="6" Z="0"/></Geometry>
</GeometryList></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Source" sub="Edge1"/><Link obj="Source" sub="Edge2"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
 <Geometry type="Part::GeomLineSegment" id="-1"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
 <Geometry type="Part::GeomLineSegment" id="-2"><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
 <Geometry type="Part::GeomCircle" ref="Source.Edge1"><Circle CenterX="4" CenterY="5" Radius="2"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="17">
 <Constrain Type="14" First="0" FirstPos="1" Second="1" SecondPos="1" Third="2" ThirdPos="0"/>
 <Constrain Type="6" First="0" FirstPos="1" Second="1" SecondPos="2" Value="4" IsDriving="1"/>
 <Constrain Name="OnAxis" MetaData="reviewed" Type="13" Orientation="4" Value="0" LabelDistance="2.5" LabelPosition="0.25" IsDriving="0" IsInVirtualSpace="1" IsVisible="0" IsActive="1" First="0" FirstPos="1" Second="2" SecondPos="0"/>
 <Constrain Type="16" First="0" FirstPos="2" Second="1" SecondPos="1" Third="2" ThirdPos="0" Value="1.33" IsDriving="1"/>
 <Constrain Type="19" First="0" FirstPos="0" Value="0.75" IsDriving="1"/>
 <Constrain Type="15" InternalAlignmentType="9" InternalAlignmentIndex="2" First="0" FirstPos="0" Second="1" SecondPos="0"/>
 <Constrain Type="20" ElementIds="2 0 1" ElementPositions="0 0 0"/>
 <Constrain Type="21" MetaData="{&quot;text&quot;:&quot;R42&quot;,&quot;font&quot;:&quot;Mono&quot;,&quot;isTextHeight&quot;:false}" ElementIds="2 0" ElementPositions="0 0"/>
 <Constrain Type="0" IsActive="0"/>
 <Constrain Type="13" First="0" FirstPos="1" Second="-1" SecondPos="0"/>
 <Constrain Type="6" First="-1" FirstPos="1" Second="0" SecondPos="1" Value="2" IsDriving="1"/>
 <Constrain Type="13" First="0" FirstPos="2" Second="-3" SecondPos="0"/>
 <Constrain Type="7" First="-4" FirstPos="1" Second="0" SecondPos="1" Value="3" IsDriving="1"/>
 <Constrain Name="Repeated" Type="9" First="0" FirstPos="0" Value="0.5" IsDriving="1"/>
 <Constrain Name="Repeated" Type="8" First="3" FirstPos="1" Value="6" IsDriving="1"/>
 <Constrain Type="9" First="0" FirstPos="0" Second="-2" SecondPos="2" Value="1.5" IsDriving="1"/>
 <Constrain Type="7" First="-2" FirstPos="1" Second="3" SecondPos="1" Value="3.175" IsDriving="1"/>
</ConstraintList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("sketch constraints");
    let ir = result.ir();
    let constraint = |index: usize| {
        ir.design
            .sketch_constraints
            .iter()
            .find(|constraint| constraint.id.as_str().ends_with(&format!(":{index}")))
            .expect("constraint index")
    };
    let wire = |index| cadmpeg_core::serde_erase::json::to_value(constraint(index)).unwrap();
    assert_eq!(wire(1)["relation"]["kind"], "symmetric");
    assert_eq!(wire(2)["relation"]["kind"], "distance");
    let point_on_object = wire(3);
    assert_eq!(point_on_object["name"], "OnAxis");
    assert_eq!(point_on_object["relation"]["kind"], "coincident");
    assert_eq!(
        point_on_object["native_options"]["fcstd:metadata"]["value"]["value"],
        "reviewed"
    );
    assert_eq!(
        point_on_object["native_options"]["fcstd:orientation"]["value"]["value"],
        4
    );
    assert_eq!(
        point_on_object["source_settings"]["fcstd:label_distance"]["value"]["value"],
        2.5
    );
    assert_eq!(
        point_on_object["source_settings"]["fcstd:label_position"]["value"]["value"],
        0.25
    );
    assert_eq!(
        point_on_object["source_settings"]["fcstd:virtual_space"]["value"]["value"],
        true
    );
    assert_eq!(
        point_on_object["source_settings"]["fcstd:visible"]["value"]["value"],
        false
    );
    assert_eq!(point_on_object["active"]["value"], true);
    for (index, value) in [(4, 1.33), (5, 0.75)] {
        let id = format!(":constraint:{index}");
        let parameter = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str().ends_with(&id))
            .unwrap();
        let Some(cadmpeg_ir::design::parameter::ParameterValue::Number(actual)) = &parameter.value
        else {
            panic!("parameter {index}")
        };
        assert!((actual.get() - value).abs() < EPS_PARAMETER_VALUE);
        assert!(wire(index)["relation"]
            .to_string()
            .contains(parameter.id.as_str()));
    }
    for (index, kind) in [
        (4, "native"),
        (7, "native"),
        (8, "native"),
        (9, "native"),
        (10, "coincident"),
        (11, "distance"),
        (12, "coincident"),
        (13, "native"),
        (14, "angle"),
        (15, "distance"),
        (16, "angle"),
        (17, "distance"),
    ] {
        assert_eq!(wire(index)["relation"]["kind"], kind, "constraint {index}");
    }
    assert!(result.report().losses.iter().any(|loss| {
        loss.code
            == crate::loss::FreecadLossCode::DesignSketchLocusUnplaced
                .note("")
                .code
            && loss.message.contains(":13")
    }));
    assert_eq!(
        wire(8)["native_options"]["fcstd:metadata"]["value"]["value"],
        r#"{"text":"R42","font":"Mono","isTextHeight":false}"#
    );
    let properties = ir
        .native
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let constraints = properties
        .iter()
        .find(|property| property.owner.ends_with("#Sketch") && property.name == "Constraints")
        .unwrap();
    assert_eq!(
        constraint(3)
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(constraints.id.as_str())
    );
    assert!(constraints.xml.text().contains("IsDriving=\"0\""));
    let external = properties
        .iter()
        .find(|property| property.owner.ends_with("#Sketch") && property.name == "ExternalGeometry")
        .unwrap();
    let links = external
        .links()
        .iter()
        .flatten()
        .map(|link| (link.object(), link.subelements()))
        .collect::<Vec<_>>();
    assert_eq!(
        links,
        vec![
            (
                Some("fcstd:native:object#Source"),
                &["Edge1".to_owned()][..]
            ),
            (
                Some("fcstd:native:object#Source"),
                &["Edge2".to_owned()][..]
            )
        ]
    );
    for index in [0, 1] {
        let id = format!(":external:{index}");
        assert!(ir
            .design
            .sketch_entities
            .iter()
            .any(|entity| entity.id.as_str().ends_with(&id)));
    }
}

#[test]
fn neutralizes_line_midpoint_coincidence() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="2">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="2" EndY="0"/></Geometry>
<Geometry type="Part::GeomPoint"><GeomPoint X="1" Y="0" Z="0"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="2">
<Constrain Type="1" First="0" FirstPos="3" Second="1" SecondPos="1"/>
<Constrain Type="1" First="0" FirstPos="2" Second="1" SecondPos="3"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("midpoint constraint");

    let constraint = &result.ir().design.sketch_constraints[0];
    assert!(matches!(
        constraint.relation,
        cadmpeg_ir::design::ops::sketch::SketchRelation::Native { .. }
    ));
    assert!(result.report().losses.iter().any(|loss| {
        loss.code
            == crate::loss::FreecadLossCode::DesignSketchLocusUnplaced
                .note("")
                .code
            && loss.message.contains(constraint.id.as_str())
    }));
    assert_valid_document(result.ir());
}

#[test]
fn native_constraint_unresolved_operands_keep_an_object_index_only_for_objects() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Type="99" First="-3" FirstPos="1" Second="7" SecondPos="2"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("native relation with unresolved operands");
    let constraints = &result.ir().design.sketch_constraints;
    let [constraint] = constraints.as_slice() else {
        panic!("one native relation")
    };
    let relation = cadmpeg_core::serde_erase::json::to_value(&constraint.relation).unwrap();
    assert_eq!(relation["kind"], "native");
    let operands = relation["value"]["operands"].as_array().unwrap();
    assert_eq!(operands.len(), 2);
    assert!(operands[0].to_string().contains("GeoId -3, PointPos 1"));
    assert!(operands[1].to_string().contains("GeoId 7, PointPos 2"));
}

#[test]
fn native_constraint_negative_operands_resolve_to_distinct_builtin_axes() {
    use cadmpeg_ir::design::ops::sketch::{Operand, SketchRelation};
    use cadmpeg_ir::design::selection::PrincipalEntity;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Type="99" First="-1" FirstPos="0" Second="-2" SecondPos="0"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("native relation with builtin axes");
    let [constraint] = result.ir().design.sketch_constraints.as_slice() else {
        panic!("one native relation")
    };
    let SketchRelation::Native { operands, .. } = &constraint.relation else {
        panic!("unknown relation remains native")
    };
    assert!(matches!(
        operands.as_slice(),
        [
            Operand::Frame(PrincipalEntity::XAxis),
            Operand::Frame(PrincipalEntity::YAxis)
        ]
    ));
}

#[test]
fn unreadable_external_cache_does_not_abort_live_sketch_geometry() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="2" EndY="0"/></Geometry></GeometryList></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomCircle" ref="Source.Edge1" flags="invalid"><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry>
</GeometryList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("optional cache isolated");
    assert_eq!(decoded.ir().design.sketch_entities.len(), 2);
    assert!(decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .any(|entity| matches!(
            &entity.definition,
            cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
                cadmpeg_ir::design::ops::sketch::PlanarCurve::Line { .. }
            )
        )));
    assert!(decoded.report().losses.iter().any(|loss| loss.code
        == crate::loss::FreecadLossCode::SketchExternalCacheUnresolved
            .note("")
            .code));
    assert_valid_document(decoded.ir());
    assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
}

fn external_selector(
    entity: &cadmpeg_ir::design::ops::sketch::SketchEntity<cadmpeg_ir::design::ops::sketch::Planar>,
) -> Option<String> {
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm};
    use cadmpeg_ir::design::selection::Picks;
    let EntityDefinition::Defined { form, .. } = &entity.definition else {
        panic!("external entity")
    };
    let EntityForm::Derived(derived) = form.as_ref() else {
        panic!("derived external entity")
    };
    let Picks::Named(picks) = &derived.source.picks else {
        return None;
    };
    let [pick] = picks.as_slice() else {
        panic!("one source pick")
    };
    let Some(NativeNameValue::Text(path)) = pick.native.as_ref().map(|name| &name.value) else {
        panic!("native source name")
    };
    Some(
        path.as_str()
            .strip_prefix("Source.")
            .unwrap_or(path.as_str())
            .to_owned(),
    )
}

#[test]
fn external_cache_keys_use_mapped_shadow_without_changing_selector_identity() {
    for (shadow, selector) in [("shadow", "Edge2"), ("shadowed", ";mapped.Edge2")] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects><ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge2" {shadow}=";mapped.Edge2"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1" ref=""><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2" ref=""><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomPoint" id="1" ref="Source.;mapped"><GeomPoint X="2" Y="3" Z="0"/></Geometry>
</GeometryList></Property></Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let entities = &result.ir().design.sketch_entities;
        assert_eq!(entities.len(), 1);
        assert_eq!(external_selector(&entities[0]).as_deref(), Some(selector));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "sketch.external-reference-unresolved"));
    }
}

#[test]
fn current_external_keys_survive_ambiguous_legacy_aliases_and_export_indices() {
    for (reference, index_carriers, expected_selector, unresolved) in [
        ("Source.;A", "", Some(";A.Edge1"), false),
        ("Source.;B", "", Some(";B.Edge1"), false),
        ("Source.Edge1", "", None, true),
        ("Former.Edge9", r#"refIndex="1""#, Some(";B.Edge1"), false),
        ("Source.;A", r#"refIndex="9""#, None, true),
        ("Source.;A", r#"refIndex="-1""#, Some(";A.Edge1"), false),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects><ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Source" sub="Edge1" shadowed=";A.Edge1"/><Link obj="Source" sub="Edge1" shadowed=";B.Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1" ref=""><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2" ref=""><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomPoint" id="1" ref="{reference}" {index_carriers}><GeomPoint X="2" Y="3" Z="0"/></Geometry>
</GeometryList></Property></Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let point = result
            .ir()
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.id.as_str().ends_with(":external:0"))
            .expect("cached point retained");
        let cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined {
            solved: Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(_)),
            ..
        } = &point.definition
        else {
            panic!("cached point")
        };
        assert_eq!(
            external_selector(point).as_deref(),
            expected_selector,
            "{reference} {index_carriers}"
        );
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "sketch.external-reference-unresolved"),
            unresolved
        );
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "sketch.external-cache-unresolved"));
    }
}

#[test]
fn external_geometry_extension_refindex_is_authoritative_and_mirrors_must_agree() {
    for (geometry_index, extension_index, valid) in [("1", "1", true), ("0", "1", false)] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects><ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Source" sub="Edge1"/><Link obj="Source" sub="Edge2"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1" ref=""><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2" ref=""><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomPoint" id="1" ref="Previous.Edge1" refIndex="{geometry_index}"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Previous.Edge1" RefIndex="{extension_index}" Flags="0"/></GeoExtensions><GeomPoint X="2" Y="3" Z="0"/></Geometry>
</GeometryList></Property></Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let point = result.ir().design.sketch_entities.iter().find(|entity| {
            matches!(
                &entity.definition,
                cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined {
                    solved: Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(_)),
                    ..
                }
            )
        });
        assert_eq!(point.is_some(), valid);
        if let Some(point) = point {
            assert_eq!(external_selector(point).as_deref(), Some("Edge2"));
        }
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "sketch.external-cache-unresolved"),
            !valid
        );
    }
}

#[test]
fn sketches_attached_to_each_other_are_sketches() {
    // The picks of the attachments close a cycle, which the validator warns of
    // (§5.3). Only the dependencies of a cycle stay native.
    let sketch_on = |support: &str| {
        format!(
            r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="{support}" sub=""/></LinkSubList></Property><Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>"#
        )
    };
    let document = format!(
        "<Document SchemaVersion=\"4\" FileVersion=\"1\">\n<Objects Count=\"2\">\n <Object type=\"Sketcher::SketchObject\" name=\"First\" id=\"1\"/>\n <Object type=\"Sketcher::SketchObject\" name=\"Second\" id=\"2\"/>\n</Objects>\n<ObjectData Count=\"2\">\n <Object name=\"First\"><Properties Count=\"3\">{}</Properties></Object>\n <Object name=\"Second\"><Properties Count=\"3\">{}</Properties></Object>\n</ObjectData></Document>",
        sketch_on("Second"),
        sketch_on("First"),
    );
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    let ir = decoded.ir();
    assert_eq!(ir.design.sketches.len(), 2);
}
