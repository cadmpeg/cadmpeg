// SPDX-License-Identifier: Apache-2.0
//! The facet that supplies an edge curve, and the exactness of its lift.

use super::e5_lift_chart_point;
use super::{
    affine_support, e5_boundary_curve, e5_loop_members, e5_pcurve_on_surface, finite_lane,
    finite_pair, fixture_carrier, plan_e5_boundary, positive, CurveGeometry, E5CurveSupportKind,
    E5Edge, E5EdgeSupport, E5Face, E5Loop, E5OrientedMember, E5Pcurve, E5Surface, E5Topology,
    NurbsSurface, Point3, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry, SurfaceId,
    Vector3, EPS_E5_DECODE_EXACT_GEOMETRY,
};
use crate::families::e5::decode::{e5_facet_accuracies, E5BoundaryPlan, E5RefusedFaces};
use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::scalar::NonNegativeLength;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::FRAC_PI_2;

/// A surface of degree two on `[0, 4]` in u and degree one on `[0, 2]` in v.
pub(super) fn curved_spline_surface() -> SurfaceGeometry {
    let row = |v: f64| {
        vec![
            Point3::new(0.0, v, 0.0),
            Point3::new(1.0, v, 1.0 + v),
            Point3::new(3.0, v, 0.0),
        ]
    };
    let [near, far] = [0.0, 2.0].map(row);
    let poles = near.into_iter().zip(far).map(|(a, b)| vec![a, b]).collect();
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 4.0, 4.0, 4.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 2.0, 2.0], false),
            NurbsSurfaceLanes::new(poles, None),
            false,
        )
        .expect("valid curved NURBS surface"),
    ))
}

#[test]
fn a_chart_line_along_a_spline_axis_lifts_to_the_exact_isoparametric_curve() {
    let surface = curved_spline_surface();
    let carrier = fixture_carrier(&surface, finite_pair([1.0, 1.0]));
    for (origin, direction) in [
        ([0.0, 0.5], [1.0, 0.0]),
        ([4.0, 0.5], [-1.0, 0.0]),
        ([1.5, 0.0], [0.0, 1.0]),
        ([1.5, 2.0], [0.0, -1.0]),
    ] {
        let native = E5Pcurve::Line {
            surface: 0,
            origin: finite_pair(origin),
            direction: finite_pair(direction),
            range: finite_pair([0.25, 1.75]),
        };
        crate::test_support::with_service_context(|ctx| {
            let mut refusal = crate::nurbs::LaneRefusals::new();
            let (pcurve, range, ends) =
                e5_pcurve_on_surface(ctx, &native, &carrier, None, &[], &mut refusal)?
                    .expect("chart line");
            let (curve, curve_range) =
                e5_boundary_curve(ctx, &carrier, &native, &pcurve, (range, ends), &mut refusal)?
                    .expect("isoparametric curve");
            let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) = curve else {
                panic!("NURBS isoparametric curve");
            };
            assert!(curve_range[0] < curve_range[1]);
            for fraction in [0.0, 0.3, 1.0] {
                let along = |[start, end]: [f64; 2]| start + fraction * (end - start);
                let on_surface = e5_lift_chart_point(ctx, &surface, &pcurve, along(range))?
                    .expect("surface point");
                let on_curve =
                    cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &curve, along(curve_range))
                        .expect("curve point");
                assert!(on_curve.distance(on_surface) <= EPS_E5_DECODE_EXACT_GEOMETRY);
            }
            Ok::<_, cadmpeg_core::CodecError>(())
        })
        .expect("lift the chart line");
    }
}

/// A quarter rim between a cylinder, whose facet comes first and states the
/// rim as a chart spline, and a plane, whose facet states it as a circle.
fn quarter_rim(map_accuracy: f64) -> (E5Topology, [E5Surface; 2]) {
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let face = |record_id, surface, pcurve| E5Face {
        record_id,
        surface,
        trailer_sign: crate::families::e5::graph::Sign::Positive,
        loops: vec![E5Loop {
            record_id: record_id + 1,
            surface,
            members: e5_loop_members(&[pcurve], &[200], &[false]),
            oriented_members: Some(vec![E5OrientedMember {
                serialized_index: 0,
                reversed: false,
            }]),
            outer: true,
            absolute_orientation: crate::families::e5::graph::Sign::Positive,
        }],
    };
    let mut support = affine_support([20, 21], finite_pair([0.0, FRAC_PI_2]));
    let E5CurveSupportKind::Intersection { correspondence, .. } = &mut support.kind else {
        panic!("intersection fixture");
    };
    let accuracy = NonNegativeLength::new(map_accuracy).expect("finite accuracy");
    correspondence.map_accuracy = accuracy;
    correspondence.fit_tolerance = accuracy;
    let topology = E5Topology {
        bodies: Vec::new(),
        faces: vec![face(1, 100, 20), face(3, 101, 21)],
        edges: BTreeMap::from([(
            200,
            E5Edge {
                support: 300,
                start_vertex: 400,
                end_vertex: 401,
                parameter_start: 500,
                parameter_end: 501,
            },
        )]),
        pcurves: BTreeMap::from([
            (
                20,
                E5Pcurve::Nurbs {
                    surface: 100,
                    degree: 1,
                    knots: finite_lane(&[0.0, 0.0, FRAC_PI_2, FRAC_PI_2]),
                    control_points: vec![finite_pair([0.0, 0.0]), finite_pair([FRAC_PI_2, 0.0])],
                    weights: None,
                    range: finite_pair([0.0, FRAC_PI_2]),
                },
            ),
            (
                21,
                E5Pcurve::Circle {
                    surface: 101,
                    center: finite_pair([0.0, 0.0]),
                    arcs: [1, 1],
                    radius: positive(1.0),
                    range: finite_pair([0.0, FRAC_PI_2]),
                    tail: finite_pair([0.0, 0.0]),
                },
            ),
        ]),
        bounds: BTreeMap::new(),
        curve_supports: BTreeMap::from([(300, E5EdgeSupport::Read(support))]),
        vertex_refs: vec![400, 401],
    };
    let carriers = [(100, cylinder), (101, plane)].map(|(record_id, geometry)| E5Surface {
        record_id,
        ..fixture_carrier(&geometry, finite_pair([1.0, 1.0]))
    });
    (topology, carriers)
}

fn planned<T>(map_accuracy: f64, read: impl FnOnce(E5BoundaryPlan<'_>) -> T) -> T {
    let (topology, carriers) = quarter_rim(map_accuracy);
    planned_rim(&topology, &carriers, read)
}

fn planned_rim<T>(
    topology: &E5Topology,
    carriers: &[E5Surface],
    read: impl FnOnce(E5BoundaryPlan<'_>) -> T,
) -> T {
    rim_plan(topology, carriers, |plan| {
        read(plan.expect("boundary plan"))
    })
}

fn rim_plan<T>(
    topology: &E5Topology,
    carriers: &[E5Surface],
    read: impl FnOnce(Result<E5BoundaryPlan<'_>, E5RefusedFaces>) -> T,
) -> T {
    let surfaces = carriers
        .iter()
        .map(|carrier| {
            let id = SurfaceId::mint(format!("catia:test:surface#{}", carrier.record_id))
                .expect("identity grammar");
            (carrier.record_id, (id, carrier))
        })
        .collect::<HashMap<_, _>>();
    let points = HashMap::from([
        (400, Point3::new(1.0, 0.0, 0.0)),
        (401, Point3::new(0.0, 1.0, 0.0)),
    ]);
    let plan = crate::test_support::with_service_context(|ctx| {
        plan_e5_boundary(
            ctx,
            topology,
            &surfaces,
            &points,
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("service resource budget");
    read(plan)
}

#[test]
fn a_co_facet_supplies_the_exact_curve_that_the_first_facet_lacks() {
    planned(1.0e-3, |plan| {
        let (curve, range) = &plan.edge_curves[&200];
        assert!(matches!(
            curve,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        ));
        assert!((range[1] - range[0] - FRAC_PI_2).abs() <= EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!(plan.surface_curves.is_empty());
    });
}

#[test]
fn a_first_facet_outside_the_result_supplies_its_exact_curve() {
    let (mut topology, carriers) = quarter_rim(1.0);
    topology.faces.retain(|face| face.surface == 101);
    topology.pcurves.insert(
        20,
        E5Pcurve::Line {
            surface: 100,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([1.0, 0.0]),
            range: finite_pair([0.0, FRAC_PI_2]),
        },
    );
    planned_rim(&topology, &carriers, |plan| {
        assert!(matches!(
            plan.edge_curves[&200].0,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        ));
        assert!(!plan.pcurves.contains_key(&20));
    });
}

#[test]
fn one_of_two_co_facets_supplies_the_curve_of_a_first_facet_outside_the_result() {
    // The first facet has no carrier. The cylinder states the rim as a chart
    // spline, and the plane states it as a circle.
    for (map_accuracy, exact) in [(1.0e-3, true), (1.0e-2, false)] {
        let (mut topology, carriers) = quarter_rim(map_accuracy);
        let E5EdgeSupport::Read(support) = topology.curve_supports.get_mut(&300).expect("support")
        else {
            panic!("read support");
        };
        let E5CurveSupportKind::Intersection { curves, .. } = &mut support.kind else {
            panic!("intersection fixture");
        };
        curves[0] = 22;
        topology.pcurves.insert(
            22,
            E5Pcurve::Line {
                surface: 102,
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([1.0, 0.0]),
                range: finite_pair([0.0, FRAC_PI_2]),
            },
        );
        planned_rim(&topology, &carriers, |plan| {
            assert_eq!(plan.cofacet_curves, 1);
            assert_eq!(plan.surface_curves.is_empty(), exact);
            assert_eq!(
                matches!(
                    plan.edge_curves[&200].0,
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
                ),
                exact
            );
        });
    }
}

#[test]
fn a_line_of_constant_angle_on_a_revolution_lifts_to_the_turned_profile() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve};
    use cadmpeg_ir::geometry::nurbs::{KnotVector, NurbsCurve, NurbsPoles3};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;

    let center = Point3::new(5.0, 0.0, 1.0);
    let (normal, reference) = (Vector3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let chord = NurbsCurve::new(
        1,
        KnotVector::new(vec![0.0, 0.0, 2.0, 2.0]).expect("knots"),
        NurbsPoles3::Polynomial {
            points: [Point3::new(4.0, 0.0, 0.0), Point3::new(6.0, 1.0, 3.0)]
                .map(|point| cadmpeg_ir::units::FinitePoint3::new(point).expect("finite"))
                .to_vec(),
        },
        false,
    )
    .expect("chord");
    for profile in [
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(center, normal, reference, 2.0).expect("circle"),
        ),
        SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(center, normal, reference, 3.0, 2.0).expect("ellipse"),
        ),
        SolvedCurveGeometry::Nurbs(chord),
    ] {
        let directrix = cadmpeg_ir::ids::CurveId::mint("catia:test:profile#0").expect("curve");
        let surface = E5Surface {
            geometry: SurfaceGeometry::Procedural {
                construction: cadmpeg_ir::ids::ProceduralSurfaceId::mint("catia:test:sweep#0")
                    .expect("construction"),
                cache: None,
            },
            procedure: Some(crate::families::e5::records::E5Procedure {
                definition: ProceduralSurfaceDefinition::AxisRevolution(
                    AxisRevolutionSurfaceConstruction::try_new(
                        directrix.clone(),
                        Point3::new(1.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .expect("revolution"),
                ),
                directrix: Some((directrix, CurveGeometry::Solved(profile))),
                offset_base: None,
            }),
            uv_scale: finite_pair([1.0, 1.0]),
            ..E5Surface::unread(0)
        };
        for direction in [1.0, -1.0] {
            let native = E5Pcurve::Line {
                surface: 0,
                origin: finite_pair([0.7, 1.0]),
                direction: finite_pair([0.0, direction]),
                range: finite_pair([0.0, 0.5]),
            };
            crate::test_support::with_service_context(|ctx| {
                let mut refusal = crate::nurbs::LaneRefusals::new();
                let (pcurve, range, ends) =
                    e5_pcurve_on_surface(ctx, &native, &surface, None, &[], &mut refusal)?
                        .expect("chart line");
                let (curve, curve_range) = e5_boundary_curve(
                    ctx,
                    &surface,
                    &native,
                    &pcurve,
                    (range, ends),
                    &mut refusal,
                )?
                .expect("turned profile");
                assert!(curve_range[0] < curve_range[1]);
                for (parameter, end) in curve_range.into_iter().zip(ends) {
                    let point = cadmpeg_ir::eval::decode::curve_point(ctx, &curve, parameter)
                        .expect("curve point");
                    assert!(point.get().distance(end) <= 1.0e-12);
                }
                Ok::<_, cadmpeg_core::CodecError>(())
            })
            .expect("lift the meridian");
        }
    }
}

#[test]
fn a_distant_co_facet_does_not_replace_the_first_facet() {
    planned(1.0e-2, |plan| {
        let (surface, _, _) = &plan.surface_curves[&200];
        assert_eq!(surface.as_str(), "catia:test:surface#100");
        assert!(matches!(
            plan.edge_curves[&200].0,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ));
    });
}

#[test]
fn a_facet_takes_the_widest_accuracy_of_its_supports() {
    let (mut topology, _) = quarter_rim(1.0e-3);
    let (other, _) = quarter_rim(4.0e-3);
    let mut wider = other.curve_supports[&300].clone();
    let E5EdgeSupport::Read(support) = &mut wider else {
        panic!("read support");
    };
    let E5CurveSupportKind::Intersection { curves, .. } = &mut support.kind else {
        panic!("intersection fixture");
    };
    *curves = [21, 300];
    topology.curve_supports.insert(301, wider);
    let accuracies = e5_facet_accuracies(&topology);
    assert_eq!(accuracies[&20].get(), 4.0e-3);
    assert_eq!(accuracies[&21].get(), 4.0e-3);
    topology.curve_supports.remove(&301);
    let accuracies = e5_facet_accuracies(&topology);
    assert_eq!(accuracies[&20].get(), 1.0e-3);
}

/// The cylinder of the quarter rim, wider than the rim circle by `gap`.
fn wide_cylinder(gap: f64) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0 + gap,
        )
        .expect("valid CylinderSurface fixture"),
    ))
}

fn refused_faces(topology: &E5Topology, carriers: &[E5Surface]) -> HashSet<u32> {
    rim_plan(topology, carriers, |plan| {
        plan.err().map(|refused| refused.faces).unwrap_or_default()
    })
}

#[test]
fn one_pass_refuses_every_face_that_misses_its_vertices() {
    let (topology, mut carriers) = quarter_rim(1.0e-3);
    assert_eq!(refused_faces(&topology, &carriers), HashSet::new());
    carriers[0].geometry = wide_cylinder(5.0e-3);
    assert_eq!(refused_faces(&topology, &carriers), HashSet::from([1]));
    carriers[1].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    assert_eq!(refused_faces(&topology, &carriers), HashSet::from([1, 3]));
}

#[test]
fn a_refused_plan_states_each_refused_lane_once() {
    let (mut topology, carriers) = quarter_rim(1.0e-3);
    let Some(E5Pcurve::Nurbs { knots, .. }) = topology.pcurves.get_mut(&20) else {
        panic!("spline facet");
    };
    knots.reverse();
    rim_plan(&topology, &carriers, |plan| {
        let refused = plan.err().expect("the facet has no reading");
        assert_eq!(refused.faces, HashSet::from([1]));
        assert_eq!(refused.refusal.note_count(), 1);
    });
    // The carrier of the face goes, and the rim of the plane places the edge.
    let bounds = |parameter, code| crate::families::e5::graph::E5Bounds {
        entries: vec![crate::families::e5::graph::E5BoundEntry {
            representation: 21,
            parameter,
            code,
        }],
    };
    let [first, last] = finite_pair([0.0, FRAC_PI_2]);
    topology.bounds = BTreeMap::from([(500, bounds(first, 1)), (501, bounds(last, 1))]);
    let carriers = crate::families::e5::decode::E5Carriers::new(&[], carriers.to_vec());
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let (points, removed) = crate::test_support::with_service_context(|ctx| {
        crate::families::e5::decode::place_e5_vertices(ctx, &mut topology, &carriers, &mut refusal)
    })
    .expect("place the vertices");
    assert_eq!(points.len(), 2);
    assert!(removed.is_empty());
    assert_eq!(refusal.note_count(), 1);
}

#[test]
fn an_accuracy_that_its_program_does_not_repeat_widens_no_vertex() {
    let (mut topology, mut carriers) = quarter_rim(4.0e-3);
    carriers[0].geometry = wide_cylinder(5.0e-3);
    assert_eq!(refused_faces(&topology, &carriers), HashSet::new());
    for (repeated, refused) in [(true, HashSet::new()), (false, HashSet::from([1]))] {
        let unread = E5EdgeSupport::Facets {
            curves: vec![20, 21],
            map_accuracy: Some(NonNegativeLength::new(4.0e-3).expect("finite accuracy")),
            repeated,
        };
        topology.curve_supports.insert(300, unread);
        assert_eq!(refused_faces(&topology, &carriers), refused);
    }
}

#[test]
fn an_edge_end_meets_its_facets_within_the_accuracy_of_the_support() {
    let wide = wide_cylinder(5.0e-3);
    let widened = HashMap::from([(400, 8.0e-3), (401, 8.0e-3)]);
    let refused = HashSet::from([1]);
    for (map_accuracy, tolerances) in [(1.0e-3, Err(refused)), (4.0e-3, Ok(widened))] {
        let (topology, mut carriers) = quarter_rim(map_accuracy);
        carriers[0].geometry = wide.clone();
        assert_eq!(
            rim_plan(&topology, &carriers, |plan| plan
                .map(|plan| plan.vertex_tolerances)
                .map_err(|refused| refused.faces)),
            tolerances
        );
    }
}
