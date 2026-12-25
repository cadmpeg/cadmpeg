// SPDX-License-Identifier: Apache-2.0

use super::decode;
use crate::test_support::procedural_support::{
    helix_intersection, helix_intersection_over, revolution_intersection,
};
use crate::test_support::zip_fixture::f3d_with_smbh;
use crate::F3dCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::helix::{HelixSurfaceConstruction, HelixSurfaceProfile};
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

/// `S(u, t) = C(t) + u (x rho(t) + y tau(t) + z n)` of a linear helix
/// surface with a zero apex factor.
fn linear_helix_point(construction: &HelixSurfaceConstruction, u: f64, t: f64) -> Point3 {
    let HelixSurfaceProfile::Line(line) = construction.profile() else {
        panic!("linear profile")
    };
    let path = construction.path();
    let (major, minor, pitch) = (path.major().get(), path.minor().get(), path.pitch().get());
    let (center, axis, direction) = (path.center(), path.axis().get(), line.direction().get());
    let (sine, cosine) = t.sin_cos();
    let turns = t / std::f64::consts::TAU;
    let coordinate = |origin: f64, major: f64, minor: f64, pitch: f64, axis: f64| {
        let radial = major * cosine + minor * sine;
        let tangential = minor * cosine - major * sine;
        origin
            + radial
            + pitch * turns
            + u * (direction.x * radial + direction.y * tangential + direction.z * axis)
    };
    Point3::new(
        coordinate(center.x, major.x, minor.x, pitch.x, axis.x),
        coordinate(center.y, major.y, minor.y, pitch.y, axis.y),
        coordinate(center.z, major.z, minor.z, pitch.z, axis.z),
    )
}

/// The pcurve of `side`, on the helix support, lies on the curve of
/// [`helix_intersection`].
fn assert_pcurve_on_curve(ir: &CadIr, side: usize) {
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
    let (sine, cosine) = std::f64::consts::FRAC_PI_6.sin_cos();
    for s in [0.0, 0.25, 0.5, 1.0] {
        let point = linear_helix_point(
            construction,
            start.u + s * (end.u - start.u),
            start.v + s * (end.v - start.v),
        );
        let on_curve = Point3::new(130.0 * cosine, 130.0 * sine, 70.0 + 40.0 * s);
        assert!(
            Point3::distance(point, on_curve) <= EPS_ON_SUPPORT,
            "{point:?} off {on_curve:?}"
        );
    }
}

fn has_support_chart_loss(losses: &[cadmpeg_ir::report::loss::LossNote]) -> bool {
    losses
        .iter()
        .any(|loss| loss.code.local_code() == "geometry.procedural-support-chart-unresolved")
}

#[test]
fn intersection_on_linear_helix_support_states_the_surface_of_its_pcurve() {
    for referenced in [false, true] {
        for side in 0..2 {
            let result = decode(f3d_with_smbh(&helix_intersection(false, referenced, side)));
            assert_pcurve_on_curve(result.ir(), side);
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
                false,
                referenced,
                0,
                Some(interval),
            )))
        };
        let kept = over([0.0, 1.0]);
        assert_pcurve_on_curve(kept.ir(), 0);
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
fn linear_helix_support_writes_source_less() {
    for side in 0..2 {
        let result = decode(f3d_with_smbh(&helix_intersection(false, false, side)));
        let (mut source_less, _, _) = result.into_parts();
        source_less.source = None;
        source_less
            .set_native_unknowns(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                "f3d",
                &[],
            )
            .unwrap();
        let mut encoded = Vec::new();
        F3dCodec
            .plan(EncodeInput::new(&source_less, None))
            .and_then(|plan| plan.write_to(&mut encoded))
            .expect("source-less helix support encode");
        let round_trip = F3dCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .expect("source-less helix support round trip");
        assert_pcurve_on_curve(round_trip.ir(), side);
    }
}

#[test]
fn circular_helix_support_keeps_native_fields_without_a_chart() {
    for referenced in [false, true] {
        for side in 0..2 {
            let result = decode(f3d_with_smbh(&helix_intersection(true, referenced, side)));
            let support = &intersection_context(result.ir()).sides()[side];
            assert!(support.surface.is_none());
            assert!(support.pcurve.is_some());
            assert!(has_support_chart_loss(&result.report().losses));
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
