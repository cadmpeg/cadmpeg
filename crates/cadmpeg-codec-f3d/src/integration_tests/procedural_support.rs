// SPDX-License-Identifier: Apache-2.0

use super::decode;
use crate::test_support::procedural_support::{
    helix_intersection, helix_intersection_over, revolution_intersection, CircularHelix,
    HelixProfile,
};
use crate::test_support::zip_fixture::f3d_with_smbh;
use crate::F3dCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::helix::{
    HelixCircleProfile, HelixSurfaceConstruction, HelixSurfaceProfile,
};
use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::math::Point3;
use std::io::Cursor;

/// The distance a point of the analytic helix support may lie off the curve.
const EPS_ON_SUPPORT: f64 = 1.0e-9;

fn intersection_context(ir: &CadIr) -> &IntcurveSupportContext {
    ir.geometry
        .procedural_curves
        .iter()
        .find_map(|curve| match curve.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => Some(context),
            _ => None,
        })
        .expect("intersection construction")
}

fn helix_support(ir: &CadIr, side: usize) -> &HelixSurfaceConstruction {
    let id = intersection_context(ir).sides()[side]
        .surface
        .as_ref()
        .expect("helix support");
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == *id)
        .expect("support surface");
    let construction = surface
        .geometry
        .procedural_construction()
        .expect("support construction");
    let procedural = ir
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| procedural.id == *construction)
        .expect("support procedural surface");
    let ProceduralSurfaceDefinition::Helix { construction } = procedural.definition() else {
        panic!("helix support surface")
    };
    construction
}

/// The point `(u, t)` of a helix surface with a zero apex factor: `C(t) + u (x
/// rho(t) + y tau(t) + z n)` for a line profile, and `C(t) + r (-cos(u) rho(t) /
/// |rho(t)| + sin(u) n)` for a circle profile with a zero stored angle.
fn helix_point(construction: &HelixSurfaceConstruction, u: f64, t: f64) -> Point3 {
    let path = construction.path();
    let (major, minor, pitch) = (path.major().get(), path.minor().get(), path.pitch().get());
    let (center, axis) = (path.center(), path.axis().get());
    let (radial_scale, tangential_scale, axial_scale) = match construction.profile() {
        HelixSurfaceProfile::Line(line) => {
            let direction = line.direction().get();
            (u * direction.x, u * direction.y, u * direction.z)
        }
        HelixSurfaceProfile::Circle(circle) => {
            let radius = circle.radius().get();
            (-radius * u.cos() / major.norm(), 0.0, radius * u.sin())
        }
    };
    let (sine, cosine) = t.sin_cos();
    let turns = t / std::f64::consts::TAU;
    let coordinate = |origin: f64, major: f64, minor: f64, pitch: f64, axis: f64| {
        let radial = major * cosine + minor * sine;
        let tangential = minor * cosine - major * sine;
        origin
            + radial
            + pitch * turns
            + radial_scale * radial
            + tangential_scale * tangential
            + axial_scale * axis
    };
    Point3::new(
        coordinate(center.x, major.x, minor.x, pitch.x, axis.x),
        coordinate(center.y, major.y, minor.y, pitch.y, axis.y),
        coordinate(center.z, major.z, minor.z, pitch.z, axis.z),
    )
}

/// The start, middle, and end of the [`helix_intersection`] curve of `profile`.
fn curve_points(profile: HelixProfile) -> [Point3; 3] {
    let (sine, cosine) = std::f64::consts::FRAC_PI_6.sin_cos();
    let at = |sine: f64, distance: f64, height: f64| {
        Point3::new(distance * cosine, distance * sine, height)
    };
    match profile {
        HelixProfile::Line => [70.0, 90.0, 110.0].map(|height| at(sine, 130.0, height)),
        HelixProfile::Circle(circle) => {
            let sine = if circle.left_handed { -sine } else { sine };
            let half = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
            [
                at(sine, 125.0, 10.0),
                at(sine, 130.0 - half, 10.0 + half),
                at(sine, 130.0, 15.0),
            ]
        }
    }
}

/// The pcurve of `side`, on the helix support, lies on the curve of
/// [`helix_intersection`].
fn assert_pcurve_on_curve(ir: &CadIr, side: usize, profile: HelixProfile) {
    let construction = helix_support(ir, side);
    let pcurve = intersection_context(ir).sides()[side]
        .pcurve
        .as_ref()
        .expect("support pcurve");
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        panic!("spline pcurve")
    };
    let poles = nurbs.control_points();
    let (start, end) = (poles[0].get(), poles[1].get());
    for (s, on_curve) in [0.0, 0.5, 1.0].into_iter().zip(curve_points(profile)) {
        let point = helix_point(
            construction,
            start.u + s * (end.u - start.u),
            start.v + s * (end.v - start.v),
        );
        assert!(
            Point3::distance(point, on_curve) <= EPS_ON_SUPPORT,
            "{profile:?}: {point:?} off {on_curve:?}"
        );
    }
}

/// The helix profiles whose chart is settled.
fn settled_profiles() -> [HelixProfile; 3] {
    [
        HelixProfile::Line,
        HelixProfile::Circle(CircularHelix::SETTLED),
        HelixProfile::Circle(CircularHelix {
            left_handed: true,
            ..CircularHelix::SETTLED
        }),
    ]
}

/// The IR of a decoded [`helix_intersection`] without its source.
fn source_less(profile: HelixProfile, side: usize) -> CadIr {
    let result = decode(f3d_with_smbh(&helix_intersection(profile, false, side)));
    let (mut ir, _, _) = result.into_parts();
    ir.source = None;
    ir.set_native_unknowns(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        "f3d",
        &[],
    )
    .unwrap();
    ir
}

fn has_support_chart_loss(losses: &[cadmpeg_ir::report::loss::LossNote]) -> bool {
    losses
        .iter()
        .any(|loss| loss.code.local_code() == "geometry.procedural-support-chart-unresolved")
}

#[test]
fn intersection_on_helix_support_states_the_surface_of_its_pcurve() {
    for profile in settled_profiles() {
        for referenced in [false, true] {
            for side in 0..2 {
                let result = decode(f3d_with_smbh(&helix_intersection(
                    profile, referenced, side,
                )));
                assert_pcurve_on_curve(result.ir(), side, profile);
                assert!(!has_support_chart_loss(&result.report().losses));
                let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
                assert!(
                    !validation.findings.iter().any(|finding| finding
                        .entity
                        .as_deref()
                        .is_some_and(|entity| entity.contains(":support"))
                        || finding.message.contains("endpoint distance contract")),
                    "{:#?}",
                    validation.findings
                );
            }
        }
    }
}

#[test]
fn helix_support_writes_source_less() {
    for profile in settled_profiles() {
        for side in 0..2 {
            let source_less = source_less(profile, side);
            let mut encoded = Vec::new();
            F3dCodec
                .plan(EncodeInput::new(&source_less, None))
                .and_then(|plan| plan.write_to(&mut encoded))
                .expect("source-less helix support encode");
            let round_trip = F3dCodec
                .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
                .expect("source-less helix support round trip");
            assert_pcurve_on_curve(round_trip.ir(), side, profile);
        }
    }
}

#[test]
fn a_refused_intersection_leaves_no_helix_support_behind() {
    let states_helix = |ir: &CadIr| {
        ir.geometry.procedural_surfaces.iter().any(|procedural| {
            matches!(
                procedural.definition(),
                ProceduralSurfaceDefinition::Helix { .. }
            )
        })
    };
    for referenced in [false, true] {
        let over = |interval| {
            decode(f3d_with_smbh(&helix_intersection_over(
                HelixProfile::Line,
                referenced,
                0,
                Some(interval),
            )))
        };
        let kept = over([0.0, 1.0]);
        assert_pcurve_on_curve(kept.ir(), 0, HelixProfile::Line);
        assert!(states_helix(kept.ir()));
        // A decreasing interval refuses the construction and keeps the curve.
        let refused = over([1.0, 0.0]);
        assert!(!states_helix(refused.ir()));
        assert!(!refused
            .ir()
            .geometry
            .procedural_curves
            .iter()
            .any(|curve| matches!(
                curve.definition(),
                ProceduralCurveDefinition::Intersection { .. }
            )));
        assert_eq!(
            refused.ir().geometry.curves.len(),
            kept.ir().geometry.curves.len()
        );
    }
}

#[test]
fn source_less_circular_helix_support_without_a_settled_chart_is_reduced() {
    let mut source_less = source_less(HelixProfile::Circle(CircularHelix::SETTLED), 0);
    let construction = *helix_support(&source_less, 0);
    let HelixSurfaceProfile::Circle(circle) = construction.profile() else {
        panic!("circle profile")
    };
    let turned = HelixSurfaceConstruction::try_new(
        construction.angle_range().get(),
        construction.dimension_range().get(),
        *construction.path(),
        HelixSurfaceProfile::Circle(
            HelixCircleProfile::try_new(std::f64::consts::PI, circle.radius().get()).unwrap(),
        ),
    )
    .unwrap();
    for surface in &mut source_less.geometry.procedural_surfaces {
        surface.edit_definition(|definition| {
            if let ProceduralSurfaceDefinition::Helix { construction } = definition {
                **construction = turned;
            }
        });
    }
    crate::test_support::assert_written_with_loss(
        &source_less,
        None,
        &crate::loss::F3dLossCode::WriterProceduralReduced
            .kind()
            .to_string(),
        "no solved geometry",
    );
}

#[test]
fn circular_helix_support_without_a_settled_chart_keeps_native_fields() {
    let settled = CircularHelix::SETTLED;
    for circle in [
        CircularHelix {
            angle: std::f64::consts::PI,
            ..settled
        },
        CircularHelix {
            angle: -std::f64::consts::PI,
            ..settled
        },
        CircularHelix {
            radius: -0.5,
            ..settled
        },
        CircularHelix {
            apex_factor: 0.25,
            ..settled
        },
        CircularHelix {
            path_start: 0.25,
            ..settled
        },
    ] {
        for referenced in [false, true] {
            for side in 0..2 {
                let result = decode(f3d_with_smbh(&helix_intersection(
                    HelixProfile::Circle(circle),
                    referenced,
                    side,
                )));
                let support = &intersection_context(result.ir()).sides()[side];
                assert!(support.surface.is_none(), "{circle:?}");
                assert!(support.pcurve.is_some(), "{circle:?}");
                assert!(has_support_chart_loss(&result.report().losses));
            }
        }
    }
}

#[test]
fn revolution_support_keeps_native_chart_without_false_endpoint_errors() {
    for name in ["rot_spl_sur", "rotsur"] {
        for referenced in [false, true] {
            for side in 0..2 {
                let result = decode(f3d_with_smbh(&revolution_intersection(
                    name, referenced, side, true,
                )));
                let construction = result
                    .ir()
                    .geometry
                    .procedural_curves
                    .iter()
                    .find(|curve| {
                        matches!(
                            curve.definition(),
                            ProceduralCurveDefinition::Intersection { .. }
                        )
                    })
                    .expect("intersection construction");
                let ProceduralCurveDefinition::Intersection { context, .. } =
                    construction.definition()
                else {
                    panic!("intersection construction");
                };
                assert!(context.sides()[side].surface.is_none());
                assert!(context.sides()[side].pcurve.is_some());
                assert!(result.report().losses.iter().any(|loss| {
                    loss.code.local_code() == "geometry.procedural-support-chart-unresolved"
                }));
                let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
                assert!(
                    !validation
                        .findings
                        .iter()
                        .any(|finding| { finding.message.contains("endpoint distance contract") }),
                    "{:#?}",
                    validation.findings
                );
            }
        }
    }
}

#[test]
fn revolution_support_keeps_native_chart_without_pcurve() {
    let result = decode(f3d_with_smbh(&revolution_intersection(
        "rot_spl_sur",
        false,
        0,
        false,
    )));
    let construction = result
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .find(|curve| {
            matches!(
                curve.definition(),
                ProceduralCurveDefinition::Intersection { .. }
            )
        })
        .unwrap();
    let ProceduralCurveDefinition::Intersection { context, .. } = construction.definition() else {
        panic!("intersection construction");
    };
    assert!(context.sides()[0].surface.is_some());
    assert!(context.sides()[0].pcurve.is_none());
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code.local_code() == "geometry.procedural-support-chart-unresolved" }));
}

#[test]
fn intersection_on_spline_support_retains_surface_and_pcurve() {
    for referenced in [false, true] {
        for side in 0..2 {
            let result = decode(f3d_with_smbh(&revolution_intersection(
                "exact_spl_sur",
                referenced,
                side,
                true,
            )));
            let context = result
                .ir()
                .geometry
                .procedural_curves
                .iter()
                .find_map(|curve| match curve.definition() {
                    ProceduralCurveDefinition::Intersection { context, .. } => Some(context),
                    _ => None,
                })
                .expect("intersection construction");
            let support = &context.sides()[side];
            let surface = support.surface.as_ref().expect("spline support");
            assert!(result.ir().geometry.surfaces.iter().any(|candidate| {
                candidate.id == *surface
                    && matches!(
                        candidate.geometry.solved(),
                        Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(_))
                    )
            }));
            assert!(support.pcurve.is_some());
            assert!(!result.report().losses.iter().any(|loss| {
                loss.code.local_code() == "geometry.procedural-support-chart-unresolved"
            }));
        }
    }
}
