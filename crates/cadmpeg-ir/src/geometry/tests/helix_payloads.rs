use super::super::helix::{
    HelixCircleProfile, HelixCurveConstruction, HelixFrame, HelixLineProfile,
    HelixPathConstruction, HelixSurfaceConstruction, HelixSurfaceProfile,
};
use super::super::procedural_curves::ProceduralCurveDefinition;
use crate::math::{Point3, Vector3};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

fn curve(radius: f64) -> HelixCurveConstruction {
    HelixCurveConstruction::try_new(
        [0.0, 1.0],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(radius, 0.0, 0.0),
            minor: Vector3::new(0.0, radius, 0.0),
            pitch: Vector3::new(0.0, 0.0, 1.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
        None,
    )
    .unwrap()
}

#[test]
fn numerical_audit_helix_curve_rejects_overflowing_unequal_radii() {
    let maximum = f64::MAX;
    assert!(HelixCurveConstruction::try_new(
        [0.0, 1.0],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(maximum, maximum, 0.0),
            minor: Vector3::new(maximum, maximum, maximum),
            pitch: Vector3::new(0.0, 0.0, 1.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
        None,
    )
    .is_err());
}

#[test]
fn numerical_audit_helix_line_admits_finite_nonzero_small_directions() {
    for magnitude in [1e-200, f64::from_bits(1)] {
        assert!(HelixLineProfile::try_new(Vector3::new(magnitude, 0.0, 0.0)).is_ok());
    }
}

#[test]
fn helix_curve_admission_rejects_the_validator_numeric_states() {
    let valid = curve(1.0);
    let range = *valid.angle_range();
    let center = *valid.center().as_raw();
    let major = *valid.major();
    let minor = *valid.minor();
    let pitch = *valid.pitch();
    let apex = valid.apex_factor();
    let axis = *valid.axis();
    for range in [[1.0, 0.0], [f64::NAN, 1.0], [0.0, f64::INFINITY]] {
        assert!(HelixCurveConstruction::try_new(
            range,
            HelixFrame {
                center,
                major: major.get(),
                minor: minor.get(),
                pitch: pitch.get(),
                axis: axis.get()
            },
            apex.get(),
            None
        )
        .is_err());
    }
    assert!(HelixCurveConstruction::try_new(
        [0.0, 0.0],
        HelixFrame {
            center,
            major: major.get(),
            minor: minor.get(),
            pitch: pitch.get(),
            axis: axis.get()
        },
        apex.get(),
        None
    )
    .is_ok());
    for vector in [
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(f64::EPSILON, 0.0, 0.0),
    ] {
        assert!(HelixCurveConstruction::try_new(
            range.get(),
            HelixFrame {
                center,
                major: vector,
                minor: minor.get(),
                pitch: pitch.get(),
                axis: axis.get()
            },
            apex.get(),
            None
        )
        .is_err());
        assert!(HelixCurveConstruction::try_new(
            range.get(),
            HelixFrame {
                center,
                major: major.get(),
                minor: minor.get(),
                pitch: pitch.get(),
                axis: vector
            },
            apex.get(),
            None
        )
        .is_err());
    }
    assert!(HelixCurveConstruction::try_new(
        range.get(),
        HelixFrame {
            center,
            major: major.get(),
            minor: Vector3::new(0.0, 2.0, 0.0),
            pitch: pitch.get(),
            axis: axis.get()
        },
        apex.get(),
        None
    )
    .is_err());
    let wire = json::to_value(ProceduralCurveDefinition::Helix(valid)).unwrap();
    assert_eq!(wire["kind"], "helix");
    assert_eq!(
        json::from_value::<ProceduralCurveDefinition>(wire.clone()).unwrap(),
        ProceduralCurveDefinition::Helix(valid)
    );
    for (field, invalid) in [
        ("angle_range", json!([1.0, 0.0])),
        ("axis", json!({"x": 0.0, "y": 0.0, "z": 0.0})),
    ] {
        let mut bad = wire.clone();
        bad[field] = invalid;
        assert!(json::from_value::<ProceduralCurveDefinition>(bad).is_err());
    }
}

#[test]
fn helix_curve_scaling_is_atomic_and_reversal_preserves_admission() {
    let mut value = curve(1.0);
    let old = value;
    for scale in [0.0, f64::INFINITY, f64::NAN] {
        assert!(value.try_scale_lengths(scale).is_err());
        assert_eq!(value, old);
    }
    value.try_reverse_parameterization().unwrap();
    assert_eq!(value.angle_range().get(), [-1.0, 0.0]);
    value.try_reverse_parameterization().unwrap();
    assert_eq!(value, old);
    value.try_scale_lengths(2.0).unwrap();
    assert_eq!(*value.major(), Vector3::new(2.0, 0.0, 0.0));
    let mut huge = curve(1.0e200);
    let old = huge;
    assert!(huge.try_scale_lengths(1.0e200).is_err());
    assert_eq!(huge, old);
}

#[test]
fn helix_reversal_negates_the_interval_minor_pitch_and_apex_factor() {
    let mut value = HelixCurveConstruction::try_new(
        [0.5, std::f64::consts::TAU],
        HelixFrame {
            center: Point3::new(1.0, 2.0, 3.0),
            major: Vector3::new(1.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 1.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, 1.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        -1.0,
        None,
    )
    .unwrap();
    value.try_reverse_parameterization().unwrap();
    assert_eq!(value.angle_range().get(), [-std::f64::consts::TAU, -0.5]);
    assert_eq!(*value.center().as_raw(), Point3::new(1.0, 2.0, 3.0));
    assert_eq!(value.major().get(), Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(value.minor().get(), Vector3::new(0.0, -1.0, 0.0));
    assert_eq!(value.pitch().get(), Vector3::new(0.0, 0.0, -1.0));
    assert_eq!(value.apex_factor().get(), 1.0);
}

#[test]
fn helix_reversal_accepts_an_overflowing_finite_angle_span() {
    let mut value = HelixCurveConstruction::try_new(
        [-f64::MAX, f64::MAX],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(1.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 1.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, 0.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
        None,
    )
    .unwrap();
    value.try_reverse_parameterization().unwrap();
    assert_eq!(value.angle_range().get(), [-f64::MAX, f64::MAX]);
}

fn admitted([major, minor]: [f64; 2]) -> [Result<(), &'static str>; 2] {
    let frame = HelixFrame {
        center: Point3::new(0.0, 0.0, 0.0),
        major: Vector3::new(major, 0.0, 0.0),
        minor: Vector3::new(0.0, minor, 0.0),
        pitch: Vector3::new(0.0, 0.0, 1.0),
        axis: Vector3::new(0.0, 0.0, 1.0),
    };
    [
        HelixPathConstruction::try_new([0.0, 1.0], frame, 0.0).map(drop),
        HelixCurveConstruction::try_new([0.0, 1.0], frame, 0.0, None).map(drop),
    ]
}

#[test]
fn a_helix_path_and_a_helix_curve_have_one_relative_radius_rule() {
    for (radii, circular) in [
        ([1.0e-9, 2.0e-9], false),
        ([1000.0, 1001.0], false),
        ([1.0, 1.0 + 2.0e-9], false),
        ([1000.0, 1000.0 + 5.0e-7], true),
        ([1.0e4, 1.0e4 + 2.0e-9], true),
    ] {
        assert_eq!(
            admitted(radii).map(|result| result.is_ok()),
            [circular; 2],
            "{radii:?}"
        );
    }
}

#[test]
fn a_helix_curve_stays_admitted_in_another_length_unit() {
    let mut value = HelixCurveConstruction::try_new(
        [0.0, 1.0],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(1.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 1.0 + 5.0e-10, 0.0),
            pitch: Vector3::new(0.0, 0.0, 1.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
        None,
    )
    .unwrap();
    assert_eq!(value.try_scale_lengths(1000.0), Ok(()));
    assert_eq!(*value.major(), Vector3::new(1000.0, 0.0, 0.0));
}

#[test]
fn helix_surface_preserves_finite_directed_ranges_and_signed_profiles() {
    let path = HelixPathConstruction::try_new(
        [1.0, -1.0],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(2.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 2.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, 1.0),
            axis: Vector3::new(0.0, 0.0, 0.0),
        },
        0.0,
    )
    .unwrap();
    let profile = HelixSurfaceProfile::Circle(HelixCircleProfile::try_new(-1.0, -2.0).unwrap());
    let surface =
        HelixSurfaceConstruction::try_new([1.0, -1.0], [2.0, -2.0], path, profile).unwrap();
    let wire = json::to_value(surface).unwrap();
    assert_eq!(
        wire["profile"],
        json!({"kind": "circle", "angle": -1.0, "radius": -2.0})
    );
    assert_eq!(
        json::from_value::<HelixSurfaceConstruction>(wire.clone()).unwrap(),
        surface
    );
    let mut bad = wire;
    bad["profile"]["radius"] = json!(0.0);
    assert!(json::from_value::<HelixSurfaceConstruction>(bad).is_err());
    assert!(HelixCircleProfile::try_new(1.0, 0.0).is_err());
    assert!(HelixCircleProfile::try_new(f64::INFINITY, 1.0).is_err());
    assert!(HelixLineProfile::try_new(Vector3::new(0.0, 0.0, 0.0)).is_err());
    assert!(HelixLineProfile::try_new(Vector3::new(2.0, 0.0, 0.0)).is_ok());
}

#[test]
fn numerical_followup_helix_path_requires_two_equal_nonzero_radii() {
    for radius in [1e-200, 1e-10, 1.0, 1e200] {
        for ratio in [0.0, 0.5, 1.0] {
            let result = HelixPathConstruction::try_new(
                [0., 1.],
                HelixFrame {
                    center: Point3::new(0., 0., 0.),
                    major: Vector3::new(radius, 0., 0.),
                    minor: Vector3::new(0., ratio * radius, 0.),
                    pitch: Vector3::new(0., 0., 1.),
                    axis: Vector3::new(0., 0., 1.),
                },
                0.,
            );
            assert_eq!(result.is_ok(), ratio == 1.);
        }
    }
}

fn helix_surface(
    profile: HelixSurfaceProfile,
    [surface_range, path_range]: [[f64; 2]; 2],
    apex_factor: f64,
) -> HelixSurfaceConstruction {
    let path = HelixPathConstruction::try_new(
        path_range,
        HelixFrame {
            center: Point3::new(1.0, 2.0, 3.0),
            major: Vector3::new(4.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 4.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, 5.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        apex_factor,
    )
    .expect("admitted helix path");
    HelixSurfaceConstruction::try_new([-1.0, 1.0], surface_range, path, profile)
        .expect("admitted helix surface")
}

#[test]
fn circular_helix_chart_is_settled_only_at_the_zero_values() {
    let circle = |angle, radius| {
        HelixSurfaceProfile::Circle(
            HelixCircleProfile::try_new(angle, radius).expect("admitted circle profile"),
        )
    };
    let settled = |profile, ranges, apex_factor| {
        helix_surface(profile, ranges, apex_factor).chart_is_settled()
    };
    let up = [0.0, 7.0];
    assert!(settled(circle(0.0, 0.5), [up, up], 0.0));
    assert!(!settled(circle(std::f64::consts::PI, 0.5), [up, up], 0.0));
    assert!(!settled(circle(0.0, -0.5), [up, up], 0.0));
    assert!(!settled(circle(0.0, 0.5), [up, up], 0.25));
    // Each interval alone: one that starts elsewhere, and one that runs
    // downward from zero or to it.
    let turn = std::f64::consts::TAU;
    for other in [[1.0, 7.0], [0.0, -turn], [turn, 0.0]] {
        assert!(!settled(circle(0.0, 0.5), [other, up], 0.0), "{other:?}");
        assert!(!settled(circle(0.0, 0.5), [up, other], 0.0), "{other:?}");
    }
}

#[test]
fn linear_helix_chart_is_settled_at_any_path_start() {
    let line = HelixSurfaceProfile::Line(
        HelixLineProfile::try_new(Vector3::new(0.0, 0.0, 1.0)).expect("admitted line profile"),
    );
    assert!(helix_surface(line, [[1.0, 7.0], [1.0, 7.0]], 0.25).chart_is_settled());
}
