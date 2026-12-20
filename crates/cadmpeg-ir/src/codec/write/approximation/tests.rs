// SPDX-License-Identifier: Apache-2.0

use super::{chart_ending_on_edge_vertices, sample, Approximator, Axis, FitBudget, SEED_PATCHES};
use crate::eval::admission::EvaluationAdmission;
use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::pcurve::{LinePcurve, PcurveGeometry, PlacedPcurve};
use crate::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use crate::geometry::surface_curves::SurfaceCurveFamily;
use crate::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, MAX_GEOMETRY_NESTING,
};
use crate::ids::{CurveId, ProceduralCurveId};
use crate::math::{Point2, Point3};
use crate::transform::Transform2;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

#[test]
fn surface_fits_share_faces_in_document_order_including_duplicate_ids() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let faces = &mut ir.geometry.faces;
    let surface = faces[0].surface.clone();
    let unused = faces[2].surface.clone();
    faces[2].surface = surface.clone();
    faces.push(faces[0].clone());

    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut fits = Approximator::new(&ir, &context);
    assert!(fits.surface(surface.as_str()).is_none());
    assert!(fits.faces.by_surface.get().is_none());

    let faces = &ir.geometry.faces;
    let group = fits.faces.get(&surface);
    assert_eq!(group.len(), 3);
    for (face, expected) in group
        .iter()
        .zip([&faces[0], &faces[2], faces.last().unwrap()])
    {
        assert!(std::ptr::eq(*face, expected));
    }
    assert!(fits.faces.get(&unused).is_empty());
    assert!(std::ptr::eq(group, fits.faces.get(&surface)));
}

#[test]
fn chart_snapping_moves_only_an_end_pole_within_the_fit_tolerance() {
    let ir = crate::examples::unit_cube().unwrap();
    let index = crate::index::ModelIndex::new_model_only(&ir);
    let edge = &ir.geometry.edges[0];
    let curve = edge.curve().unwrap();
    let position = |id: &crate::ids::VertexId| {
        let vertex = ir.geometry.vertices.iter().find(|v| &v.id == id).unwrap();
        let point = ir
            .geometry
            .points
            .iter()
            .find(|p| p.id == vertex.point)
            .unwrap();
        point.position().get()
    };
    let start = position(edge.start().unwrap());
    let end = position(edge.end().unwrap());
    let middle = Point3::new(
        f64::midpoint(start.x, end.x),
        f64::midpoint(start.y, end.y),
        f64::midpoint(start.z, end.z),
    );
    let near = |point: Point3| Point3::new(point.x + 1e-5, point.y, point.z);
    let chart = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 2.0],
        vec![near(start), near(end), middle],
        None,
        false,
    )
    .unwrap();
    let cache = crate::geometry::legacy_cache::LegacyCache::try_new(1e-3).unwrap();

    let edges: Vec<_> = ir
        .geometry
        .edges
        .iter()
        .filter(|edge| edge.curve() == Some(curve))
        .collect();
    let snapped = chart_ending_on_edge_vertices(&index, &edges, &chart, Some(&cache)).unwrap();

    let poles = snapped.pole_rows().raw_points();
    assert_eq!(poles[0].distance(start), 0.0);
    assert_eq!(poles[1].distance(near(end)), 0.0);
    assert_eq!(poles[2].distance(middle), 0.0);
}

#[test]
fn a_cornered_curve_on_a_spline_surface_is_fitted_with_a_pole_on_the_corner() {
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use crate::ids::SurfaceId;
    use crate::units::FinitePoint2;

    let mut ir = crate::examples::unit_cube().unwrap();
    let rows = [(0.0, 0.0), (1.0, 2.0), (2.0, -1.0), (3.0, 0.0)];
    let spline = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 0.25, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            rows.iter()
                .map(|&(x, z)| vec![Point3::new(x, 0.0, z), Point3::new(x, 1.0, z)])
                .collect(),
            None,
        ),
        false,
    )
    .unwrap();
    let surface = SurfaceId::mint("test:approximation:surface#cornered").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(spline)),
        source_object: None,
    });
    let corner = (0.4, 0.5);
    let uv = [
        (0.1, 0.1),
        (0.2, 0.2),
        (0.3, 0.3),
        corner,
        (0.5, 0.2),
        (0.6, 0.15),
        (0.7, 0.1),
    ];
    let corner_parameter = 3.0 / 7.0;
    let nurbs = PcurveNurbs::new(
        2,
        vec![
            0.0,
            0.0,
            0.0,
            1.0 / 7.0,
            corner_parameter,
            corner_parameter,
            5.0 / 7.0,
            1.0,
            1.0,
            1.0,
        ],
        PcurveNurbsPoles::Polynomial {
            points: uv
                .iter()
                .map(|&(u, v)| FinitePoint2::new(Point2::new(u, v)).unwrap())
                .collect(),
        },
        false,
    )
    .unwrap();
    let curve = CurveId::mint("test:approximation:curve#cornered").unwrap();
    let construction = ProceduralCurveId::mint("test:approximation:construction#cornered").unwrap();
    let context = IntcurveSupportContext::try_new(
        [
            IntcurveSupportSide {
                surface: Some(surface.clone()),
                pcurve: Some(SupportPcurve::new(PcurveGeometry::Nurbs { nurbs }, None)),
            },
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
        ],
        [0.0, 1.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },

            fit_tolerance: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Procedural {
            construction,
            cache: None,
        },
        parameter_range: None,
        source_object: None,
    });

    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut approximator = Approximator::new(&ir, &context);
    let Some(SolvedCurveGeometry::Nurbs(fitted)) = approximator.curve(curve.as_str()) else {
        panic!("a cornered curve is fitted one smooth stretch at a time");
    };

    let index = crate::index::ModelIndex::new_model_only(&ir);
    let on_surface = crate::eval::model_surface_point_by_id(
        crate::eval::admission::EvaluationAdmission::Standard,
        &index,
        &surface,
        corner.0,
        corner.1,
    )
    .unwrap()
    .get();
    assert!(fitted
        .pole_rows()
        .raw_points()
        .iter()
        .any(|pole| pole.distance(on_surface) < 1e-9));
    assert!(fitted.knots().as_slice().contains(&corner_parameter));
}

#[test]
fn a_constant_parameter_curve_across_a_spline_surface_becomes_the_exact_isocurve() {
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use crate::ids::SurfaceId;
    use crate::units::FinitePoint2;

    let mut ir = crate::examples::unit_cube().unwrap();
    let u_knots = vec![0.0, 0.0, 0.0, 0.25, 1.0, 1.0, 1.0];
    let far_row = [
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(1.0, 1.0, 2.0),
        Point3::new(2.0, 1.0, -1.0),
        Point3::new(3.0, 1.0, 0.0),
    ];
    let spline = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, u_knots.clone(), false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            far_row
                .iter()
                .map(|far| vec![Point3::new(far.x, 0.0, far.z), *far])
                .collect(),
            None,
        ),
        false,
    )
    .unwrap();
    let surface = SurfaceId::mint("test:approximation:surface#spline").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(spline)),
        source_object: None,
    });
    let nurbs = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                FinitePoint2::new(Point2::new(1.0, 1.0)).unwrap(),
                FinitePoint2::new(Point2::new(0.0, 1.0)).unwrap(),
            ],
        },
        false,
    )
    .unwrap();
    let curve = CurveId::mint("test:approximation:curve#isocurve").unwrap();
    let construction = ProceduralCurveId::mint("test:approximation:construction#isocurve").unwrap();
    let context = IntcurveSupportContext::try_new(
        [
            IntcurveSupportSide {
                surface: Some(surface),
                pcurve: Some(SupportPcurve::new(PcurveGeometry::Nurbs { nurbs }, None)),
            },
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
        ],
        [0.0, 1.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },

            fit_tolerance: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Procedural {
            construction,
            cache: None,
        },
        parameter_range: None,
        source_object: None,
    });

    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut approximator = Approximator::new(&ir, &context);
    let Some(SolvedCurveGeometry::Nurbs(exact)) = approximator.curve(curve.as_str()) else {
        panic!("a constant-parameter curve on a spline surface has an exact spline form");
    };

    assert_eq!(exact.degree(), 2);
    // The line runs from u = 1 to u = 0, so the isocurve is reversed over the same interval.
    assert_eq!(
        exact.knots().as_slice(),
        [0.0, 0.0, 0.0, 0.75, 1.0, 1.0, 1.0]
    );
    assert_eq!(
        exact.pole_rows().raw_points(),
        far_row.iter().rev().copied().collect::<Vec<_>>()
    );
}

#[test]
fn a_constant_parameter_curve_across_a_linear_sweep_becomes_the_moved_directrix() {
    use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::surface_payloads::LinearSweepSurfaceConstruction;
    use crate::geometry::{ProceduralSurface, Surface, SurfaceGeometry};
    use crate::ids::{ProceduralSurfaceId, SurfaceId};
    use crate::math::Vector3;
    use crate::units::FinitePoint2;

    let mut ir = crate::examples::unit_cube().unwrap();
    let knots = vec![0.0, 0.0, 0.0, 0.25, 1.0, 1.0, 1.0];
    let poles = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 2.0, 0.0),
        Point3::new(2.0, -1.0, 0.0),
        Point3::new(3.0, 0.0, 0.0),
    ];
    let directrix = CurveId::mint("test:approximation:curve#directrix").unwrap();
    ir.geometry.curves.push(Curve {
        id: directrix.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(2, knots.clone(), poles.to_vec(), None, false).unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    let surface = SurfaceId::mint("test:approximation:surface#sweep").unwrap();
    let sweep = ProceduralSurfaceId::mint("test:approximation:construction#sweep").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: sweep.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        sweep,
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(0.0, 0.0, 2.0))
                .unwrap(),
        ),
        None,
    ));
    let nurbs = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                FinitePoint2::new(Point2::new(1.0, 0.5)).unwrap(),
                FinitePoint2::new(Point2::new(0.0, 0.5)).unwrap(),
            ],
        },
        false,
    )
    .unwrap();
    let curve = CurveId::mint("test:approximation:curve#across-sweep").unwrap();
    let construction =
        ProceduralCurveId::mint("test:approximation:construction#across-sweep").unwrap();
    let context = IntcurveSupportContext::try_new(
        [
            IntcurveSupportSide {
                surface: Some(surface),
                pcurve: Some(SupportPcurve::new(PcurveGeometry::Nurbs { nurbs }, None)),
            },
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
        ],
        [0.0, 1.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },

            fit_tolerance: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Procedural {
            construction,
            cache: None,
        },
        parameter_range: None,
        source_object: None,
    });

    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut approximator = Approximator::new(&ir, &context);
    let Some(SolvedCurveGeometry::Nurbs(exact)) = approximator.curve(curve.as_str()) else {
        panic!("a constant-parameter curve on a linear sweep has an exact spline form");
    };

    assert_eq!(exact.degree(), 2);
    // The line runs from u = 1 to u = 0, so the directrix is reversed over the same interval.
    let mut moved = poles.map(|pole| Point3::new(pole.x, pole.y, 1.0));
    moved.reverse();
    assert_eq!(
        exact.knots().as_slice(),
        [0.0, 0.0, 0.0, 0.75, 1.0, 1.0, 1.0]
    );
    assert_eq!(exact.pole_rows().raw_points(), moved);
}

#[test]
fn a_kinked_curve_on_a_plane_becomes_the_exact_spline_through_the_plane() {
    use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
    use crate::units::FinitePoint2;

    let mut ir = crate::examples::unit_cube().unwrap();
    let plane = ir.geometry.faces[0].surface.clone();
    let uv = [
        (0.0, 0.0),
        (0.1, 0.05),
        (0.2, 0.1),
        (0.3, 0.3),
        (0.4, 0.5),
        (0.5, 0.45),
        (0.6, 0.4),
    ];
    let points = uv
        .iter()
        .map(|&(u, v)| FinitePoint2::new(Point2::new(u, v)).unwrap())
        .collect::<Vec<_>>();
    let nurbs = PcurveNurbs::new(
        2,
        vec![
            0.0,
            0.0,
            0.0,
            2.0 / 7.0,
            2.0 / 7.0,
            4.0 / 7.0,
            4.0 / 7.0,
            1.0,
            1.0,
            1.0,
        ],
        PcurveNurbsPoles::Polynomial { points },
        false,
    )
    .unwrap();
    let curve = CurveId::mint("test:approximation:curve#kinked").unwrap();
    let construction = ProceduralCurveId::mint("test:approximation:construction#kinked").unwrap();
    let context = IntcurveSupportContext::try_new(
        [
            IntcurveSupportSide {
                surface: Some(plane.clone()),
                pcurve: Some(SupportPcurve::new(PcurveGeometry::Nurbs { nurbs }, None)),
            },
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
        ],
        [0.0, 1.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },

            fit_tolerance: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Procedural {
            construction,
            cache: None,
        },
        parameter_range: None,
        source_object: None,
    });

    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut approximator = Approximator::new(&ir, &context);
    let Some(SolvedCurveGeometry::Nurbs(exact)) = approximator.curve(curve.as_str()) else {
        panic!("a spline on a plane has an exact spline form");
    };

    assert_eq!(exact.degree(), 2);
    assert_eq!(exact.knots().as_slice()[3], 2.0 / 7.0);
    let index = crate::index::ModelIndex::new_model_only(&ir);
    for (pole, &(u, v)) in exact.pole_rows().raw_points().iter().zip(&uv) {
        let on_plane = crate::eval::model_surface_point_by_id(
            crate::eval::admission::EvaluationAdmission::Standard,
            &index,
            &plane,
            u,
            v,
        )
        .unwrap()
        .get();
        assert!(pole.distance(on_plane) < 1e-12);
    }
}

#[test]
fn fitting_retains_an_evaluation_resource_refusal() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let mut pcurve = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    for _ in 0..MAX_GEOMETRY_NESTING {
        pcurve = PcurveGeometry::Transformed(
            PlacedPcurve::try_new(Box::new(pcurve), Transform2::identity()).unwrap(),
        );
    }
    let curve = CurveId::mint("test:approximation:curve#deep").unwrap();
    let construction = ProceduralCurveId::mint("test:approximation:construction#deep").unwrap();
    let context = IntcurveSupportContext::try_new(
        [
            IntcurveSupportSide {
                surface: Some(ir.geometry.faces[0].surface.clone()),
                pcurve: Some(SupportPcurve::new(pcurve, None)),
            },
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
        ],
        [0.0, 1.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },

            fit_tolerance: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Procedural {
            construction,
            cache: None,
        },
        parameter_range: None,
        source_object: None,
    });
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut approximator = Approximator::new(&ir, &context);
    assert!(approximator.curve(curve.as_str()).is_none());
    let refusal = approximator
        .resource_limit()
        .expect("recursion refusal is retained");
    assert_eq!(
        refusal.dimension,
        cadmpeg_core::decode::ResourceDimension::RecursionDepth
    );
}

/// The sampled residual limit of a model whose linear tolerance is `1e-6`.
const RESIDUAL: f64 = 2.5e-7;

#[test]
fn breaks_at_carrier_knots_fit_each_quadratic_span_at_the_seed() {
    let square = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0],
        vec![
            Point3::new(-10.0, -10.0, 0.0),
            Point3::new(10.0, -10.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(-10.0, 10.0, 0.0),
            Point3::new(-10.0, -10.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let mut evaluations = 0_usize;
    let mut extrusion = |u: f64, v: f64| {
        evaluations += 1;
        let point =
            crate::eval::decode::nurbs_curve_point_at(EvaluationAdmission::Standard, &square, u)
                .expect("the square has a point across its domain")
                .get();
        Some(Point3::new(point.x, point.y, point.z - v))
    };
    let mut budget = FitBudget::new(usize::MAX, usize::MAX);
    let grid = sample(
        [
            Axis::new([0.0, 3.0], &[1.0, 2.0], SEED_PATCHES).unwrap(),
            Axis::new([-5.0, 0.0], &[], SEED_PATCHES).unwrap(),
        ],
        false,
        RESIDUAL,
        &mut budget,
        &mut extrusion,
    )
    .expect("a cubic patch holds each quadratic span");
    assert_eq!(
        grid.knots[0],
        [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0]
    );
    assert_eq!(grid.rows.len(), 3 * 3 + 1);
    // One level: the (3 * 3 + 1) by (3 * 4 + 1) grid, and the probes of the 3 by 4 patches,
    // each point once. Neighbouring patches share the probes on their common knot line, so
    // the probes take 13 parameters along u and 17 along v, and the 4 by 5 probes on knot
    // crossings are grid points.
    assert_eq!(evaluations, 10 * 13 + 13 * 17 - 4 * 5);
}

#[test]
fn refinement_reuses_the_points_of_the_pass_before() {
    use std::collections::HashSet;
    let mut asked = 0_usize;
    let mut distinct = HashSet::new();
    let mut torus = |u: f64, v: f64| {
        asked += 1;
        distinct.insert((u.to_bits(), v.to_bits()));
        let ring = 10.0 + 2.0 * v.cos();
        Some(Point3::new(ring * u.cos(), ring * u.sin(), 2.0 * v.sin()))
    };
    let mut budget = FitBudget::new(usize::MAX, usize::MAX);
    let grid = sample(
        [
            Axis::new([0.0, 3.0], &[], SEED_PATCHES).unwrap(),
            Axis::new([0.0, 2.0], &[], SEED_PATCHES).unwrap(),
        ],
        false,
        RESIDUAL,
        &mut budget,
        &mut torus,
    )
    .expect("cubic patches hold a torus to the residual limit");
    // The fit refines past its seed patches and reuses the grid and probes of the pass before.
    // Only a probe from two passes back, which the memo no longer holds, is evaluated again.
    assert!(grid.rows.len() > 3 * SEED_PATCHES + 1);
    assert!(
        (asked - distinct.len()) * 20 < distinct.len(),
        "{asked} evaluations of {} points",
        distinct.len()
    );
    assert_eq!(usize::MAX - budget.samples, asked);
}

#[test]
fn a_sharp_bend_refines_only_the_patches_around_it() {
    let mut asked = 0_usize;
    let mut bend = |u: f64, _: f64| {
        asked += 1;
        Some(Point3::new(u, (u - 0.3).hypot(0.01), 0.0))
    };
    let mut budget = FitBudget::new(usize::MAX, usize::MAX);
    let grid = sample(
        [
            Axis::new([0.0, 1.0], &[], SEED_PATCHES).unwrap(),
            Axis::new([0.0, 1.0], &[], 1).unwrap(),
        ],
        true,
        RESIDUAL,
        &mut budget,
        &mut bend,
    )
    .expect("patches near the bend reach the residual limit");
    // Knots past the clamped end knots: each patch end three times.
    let knots = &grid.knots[0];
    let breaks: Vec<f64> = knots[1..knots.len() - 1]
        .iter()
        .copied()
        .step_by(3)
        .collect();
    let widths: Vec<f64> = breaks.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let narrowest = widths.iter().copied().fold(f64::INFINITY, f64::min);
    let widest = widths.iter().copied().fold(0.0, f64::max);
    // Far from the bend the curve is a straight line, which one coarse patch holds.
    assert!(widest >= 64.0 * narrowest, "{widths:?}");
    let narrow_at = breaks[widths.iter().position(|&width| width == narrowest).unwrap()];
    assert!((narrow_at - 0.3).abs() < 0.05, "{narrow_at}");
    assert!(asked < 2_000, "{asked}");
}

/// Document with a unit cylinder about the Z axis and a bicubic spline surface `z = 0.3 x y`
/// over `[-2, 2]²`, and a curve whose degree-one chart samples their intersection
/// coarsely. Returns the document and the curve identity.
fn cylinder_on_spline_intersection(linear: f64) -> (crate::CadIr, CurveId) {
    use crate::geometry::analytic::CylinderSurface;
    use crate::geometry::intersection_curves::IntcurveSupportSide;
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use crate::ids::SurfaceId;

    let mut ir = crate::examples::unit_cube().unwrap();
    ir.tolerances.linear = crate::scalar::PositiveLength::new(linear).unwrap();
    let grid = [-2.0, -2.0 / 3.0, 2.0 / 3.0, 2.0];
    let spline = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            grid.iter()
                .map(|&x| {
                    grid.iter()
                        .map(|&y| Point3::new(x, y, 0.3 * x * y))
                        .collect()
                })
                .collect(),
            None,
        ),
        false,
    )
    .unwrap();
    let cylinder = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        crate::math::Vector3::new(0.0, 0.0, 1.0),
        crate::math::Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .unwrap();
    let mut add = |name: &str, geometry: SolvedSurfaceGeometry| {
        let id = SurfaceId::mint(name).unwrap();
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
        id
    };
    let cylinder = add(
        "test:approximation:surface#cylinder",
        SolvedSurfaceGeometry::Cylinder(cylinder),
    );
    let spline = add(
        "test:approximation:surface#free-form",
        SolvedSurfaceGeometry::Nurbs(spline),
    );
    let segments = 8_u32;
    let points: Vec<Point3> = (0..=segments)
        .map(|i| {
            let t = 0.3 + 1.6 * f64::from(i) / f64::from(segments);
            Point3::new(t.cos(), t.sin(), 0.15 * (2.0 * t).sin())
        })
        .collect();
    let mut knots = vec![0.0];
    knots.extend((0..=segments).map(f64::from));
    knots.push(f64::from(segments));
    let chart = NurbsCurve::from_lanes(1, knots, points, None, false).unwrap();
    let curve = CurveId::mint("test:approximation:curve#cylinder-on-spline").unwrap();
    let construction =
        ProceduralCurveId::mint("test:approximation:construction#cylinder-on-spline").unwrap();
    let side = |surface| IntcurveSupportSide {
        surface: Some(surface),
        pcurve: None,
    };
    let context = IntcurveSupportContext::try_new(
        [side(cylinder), side(spline)],
        [0.0, f64::from(segments)],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Intersection {
            context,
            asm: None,
            cache: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        },
        parameter_range: None,
        source_object: None,
    });
    (ir, curve)
}

/// The largest departure of `fitted` from the cylinder and from the spline surface of
/// [`cylinder_on_spline_intersection`], over the sampled parameters.
fn departure_from_supports(fitted: &NurbsCurve, steps: u32) -> f64 {
    let domain = crate::eval::nurbs_curve_parameter_domain(fitted)
        .map(crate::topology::IncreasingParameterInterval::endpoints)
        .unwrap();
    (0..=steps)
        .map(|i| {
            let u = domain[0] + (domain[1] - domain[0]) * f64::from(i) / f64::from(steps);
            let p =
                crate::eval::decode::nurbs_curve_point_at(EvaluationAdmission::Standard, fitted, u)
                    .unwrap()
                    .get();
            let on_cylinder = (p.x.hypot(p.y) - 1.0).abs();
            let on_spline =
                (p.z - 0.3 * p.x * p.y).abs() / (1.0 + 0.09 * (p.x * p.x + p.y * p.y)).sqrt();
            on_cylinder.max(on_spline)
        })
        .fold(0.0, f64::max)
}

#[test]
fn a_cylinder_spline_intersection_is_fitted_within_the_document_tolerance() {
    let linear = 1.0e-5;
    let (ir, curve) = cylinder_on_spline_intersection(linear);
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut approximator = Approximator::new(&ir, &context);
    let Some(SolvedCurveGeometry::Nurbs(fitted)) = approximator.exact_intersection(curve.as_str())
    else {
        panic!("a cylinder and a spline surface meet in a fitted carrier");
    };
    assert!(departure_from_supports(&fitted, 4000) <= linear);
    assert_eq!(approximator.free_form_curve_fits().0, 0);
}

#[test]
fn an_offset_refuses_a_source_corner_at_the_end_of_its_range() {
    use crate::geometry::curve_offsets::{CurveOffsetRange, OffsetSide};
    use crate::geometry::curve_payloads::OffsetCurveConstruction;
    use crate::geometry::{Curve, CurveGeometry, ProceduralCurve};
    use crate::math::Vector3;

    let fit = |range: [f64; 2]| {
        let source = CurveId::mint("test:offset:curve#source").unwrap();
        let owner = CurveId::mint("test:offset:curve#offset").unwrap();
        let construction = ProceduralCurveId::mint("test:offset:construction#offset").unwrap();
        // Two straight spans meet at a right angle at the double knot.
        let corner = NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(2.0, 1.0, 0.0),
                Point3::new(2.0, 2.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap();
        let mut ir = crate::examples::unit_cube().unwrap();
        let curve = |id: &CurveId, geometry| Curve {
            id: id.clone(),
            geometry,
            parameter_range: None,
            source_object: None,
        };
        ir.geometry.curves.push(curve(
            &source,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(corner)),
        ));
        ir.geometry.curves.push(curve(
            &owner,
            CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            construction,
            ProceduralCurveDefinition::Offset(
                OffsetCurveConstruction::try_new(
                    source,
                    0.25,
                    OffsetSide::PlaneNormal {
                        normal: Vector3::new(0.0, 0.0, 1.0),
                    },
                    Some(CurveOffsetRange::uniform(range).unwrap()),
                )
                .unwrap(),
            ),
        ));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let context = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        Approximator::new(&ir, &context).curve(owner.as_str())
    };

    assert!(fit([0.0, 0.5]).is_none());
    assert!(fit([0.0, 0.25]).is_some());
    assert!(fit([0.5, 1.0]).is_some());
}

#[test]
fn plane_projection_retains_conic_carriers() {
    use crate::geometry::analytic::PlaneSurface;
    use crate::geometry::SolvedSurfaceGeometry;
    use crate::math::Vector3;
    use crate::units::OrthonormalFrame3;
    let origin = Point3::new(0.0, 0.0, 0.0);
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let plane = SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, z, x).unwrap());
    let frame = OrthonormalFrame3::new(
        Vector3::new(
            0.0,
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
        ),
        x,
    )
    .unwrap();
    let result = super::certified::conic(&plane, origin, &frame, 2.0, 2.0).unwrap();
    let SolvedCurveGeometry::Ellipse(ellipse) = result else {
        panic!("ellipse required")
    };
    assert!((ellipse.major_radius().get() - 2.0).abs() < 1e-12);
    assert!((ellipse.minor_radius().get() - 2.0_f64.sqrt()).abs() < 1e-12);
    let frame = OrthonormalFrame3::new(Vector3::new(0.0, 1.0, 0.0), x).unwrap();
    assert!(matches!(
        super::certified::conic(&plane, origin, &frame, 2.0, 1.0),
        Some(SolvedCurveGeometry::Line(_))
    ));
}

#[test]
fn intersections_fitted_ahead_are_the_fits_asked_for_with_the_same_spending() {
    let linear = 1.0e-5;
    let (mut ir, curve) = cylinder_on_spline_intersection(linear);
    let mut twin = ir.geometry.curves.last().unwrap().clone();
    twin.id = CurveId::mint("test:approximation:curve#cylinder-on-spline-twin").unwrap();
    ir.geometry.curves.push(twin.clone());
    let curves = [curve.as_str(), twin.id.as_str()];
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut asked = Approximator::new(&ir, &context);
    let expected = curves.map(|curve| asked.exact_intersection(curve));
    assert!(expected.iter().all(Option::is_some));

    let mut ahead = Approximator::new(&ir, &context);
    ahead.fit_curves_ahead_with_workers(&curves, &[], 2);
    for curve in curves {
        assert!(ahead.exact_ahead[curve]
            .value
            .as_ref()
            .is_some_and(|fit| fit.fit.is_some()));
    }
    assert_eq!(
        curves.map(|curve| ahead.exact_intersection(curve)),
        expected
    );
    assert!(ahead.exact_ahead.is_empty());
    assert_eq!(ahead.budget.samples, asked.budget.samples);
    assert_eq!(
        ahead.evaluation.counters().map(WorkBudget::consumed),
        asked.evaluation.counters().map(WorkBudget::consumed),
    );
    assert_eq!(ahead.free_form_curve_fits(), asked.free_form_curve_fits());
}

#[test]
fn a_relaxed_worker_fit_commits_the_strict_refusal_only_at_its_original_balance() {
    let ir = crate::examples::unit_cube().unwrap();
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    for earlier in [0, 1] {
        let mut writer = Approximator::new(&ir, &context);
        writer.evaluation.strict_curve_work = WorkBudget::new(5);
        let pools = super::AheadPools::new(
            2,
            writer.evaluation.counters().map(WorkBudget::remaining),
            false,
            writer.budget,
        );
        let jobs = [0, 1];
        let mut forks = context.fork_each(2, &jobs, |ctx, &item| {
            Some(pools.run(
                ctx,
                item,
                1,
                |relaxed: &bool| *relaxed,
                |evaluation, _| {
                    if item == 1 {
                        return false;
                    }
                    assert!(!evaluation.strict_curve_work.charge_by(6));
                    assert!(evaluation.exact_curve_work.charge_by(2));
                    true
                },
            ))
        });
        assert_eq!(forks.len(), 2);
        assert!(forks[0].value.is_some());
        assert!(writer.evaluation.strict_curve_work.charge_by(earlier));
        assert_eq!(writer.take(forks.remove(0)).is_some(), earlier == 0);
        assert_eq!(
            writer.evaluation.strict_curve_work.exhausted(),
            earlier == 0
        );
        assert_eq!(
            writer.evaluation.exact_curve_work.consumed(),
            if earlier == 0 { 2 } else { 0 }
        );
    }
}

#[test]
fn ahead_strict_curve_exhaustion_matches_serial() {
    let linear = 1.0e-5;
    let (mut ir, base_curve) = cylinder_on_spline_intersection(linear);
    let base_record = ir
        .geometry
        .curves
        .iter()
        .find(|c| c.id == base_curve)
        .unwrap()
        .clone();
    let total_curves = 45_usize;
    let mut curve_ids = vec![base_curve];
    for idx in 1..total_curves {
        let mut copy = base_record.clone();
        copy.id =
            CurveId::mint(format!("test:approximation:curve#cylinder-on-spline-{idx}")).unwrap();
        curve_ids.push(copy.id.clone());
        ir.geometry.curves.push(copy);
    }
    let curve_strs: Vec<&str> = curve_ids.iter().map(CurveId::as_str).collect();

    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);

    // Measure strict work of one curve so strict_curve_work exhausts around curve #12.
    let mut probe = Approximator::new(&ir, &context);
    assert!(probe.exact_intersection(curve_strs[0]).is_some());
    let per_curve_strict = probe.evaluation.strict_curve_work.consumed();
    assert!(per_curve_strict > 0);
    let strict_cap = per_curve_strict * 12 + per_curve_strict / 2;

    let run_serial = || {
        let mut app = Approximator::new(&ir, &context);
        app.evaluation.strict_curve_work = WorkBudget::new(strict_cap);
        let curves: Vec<_> = curve_strs
            .iter()
            .map(|c| app.exact_intersection(c))
            .collect();
        (
            curves,
            app.evaluation.counters().map(WorkBudget::consumed),
            app.budget.samples,
            app.budget.poles,
            app.free_form_curve_fits(),
            app.resource_limit(),
        )
    };
    let (expected, exp_work, exp_samples, exp_poles, exp_ff, exp_refusal) = run_serial();
    assert!(expected.iter().all(Option::is_some));
    assert_eq!(exp_ff.0, total_curves - 12);

    for workers in [1_usize, 8_usize, 16_usize] {
        let mut ahead = Approximator::new(&ir, &context);
        ahead.evaluation.strict_curve_work = WorkBudget::new(strict_cap);
        ahead.fit_curves_ahead_with_workers(&curve_strs, &[], workers);

        if workers > 1 {
            // Post-exhaustion curves beyond the initial in-flight batch assume strict exhaustion.
            let post_crossing = (13 + workers).min(total_curves);
            let mut post_exhaustion_hits = 0_usize;
            let mut post_exhaustion_misses = 0_usize;
            for &c in &curve_strs[post_crossing..] {
                if let Some(fit) = ahead.exact_ahead.get(c).and_then(|f| f.value.as_ref()) {
                    if fit.assumed_strict_exhausted {
                        post_exhaustion_hits += 1;
                    }
                } else {
                    post_exhaustion_misses += 1;
                }
            }
            assert_eq!(
                post_exhaustion_misses, 0,
                "workers={workers}: post-exhaustion curves fell back to serial"
            );
            assert_eq!(
                post_exhaustion_hits,
                total_curves - post_crossing,
                "workers={workers}: expected all post-crossing curves cached"
            );
        } else {
            assert!(ahead.exact_ahead.is_empty());
        }

        let actual: Vec<_> = curve_strs
            .iter()
            .map(|c| ahead.exact_intersection(c))
            .collect();
        assert!(ahead.exact_ahead.is_empty());
        assert_eq!(actual.len(), expected.len());
        for (idx, (a, b)) in actual.iter().zip(&expected).enumerate() {
            match (a, b) {
                (Some(SolvedCurveGeometry::Nurbs(na)), Some(SolvedCurveGeometry::Nurbs(nb))) => {
                    assert_eq!(na.degree(), nb.degree(), "curve {idx} degree");
                    assert_eq!(
                        na.knots().iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        nb.knots().iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        "curve {idx} knots"
                    );
                    assert_eq!(
                        na.pole_rows()
                            .raw_points()
                            .iter()
                            .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
                            .collect::<Vec<_>>(),
                        nb.pole_rows()
                            .raw_points()
                            .iter()
                            .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
                            .collect::<Vec<_>>(),
                        "curve {idx} poles"
                    );
                }
                _ => assert_eq!(a, b, "curve {idx}"),
            }
        }
        assert_eq!(
            ahead.evaluation.counters().map(WorkBudget::consumed),
            exp_work,
            "workers={workers} work mismatch"
        );
        assert_eq!(
            ahead.budget.samples, exp_samples,
            "workers={workers} samples"
        );
        assert_eq!(ahead.budget.poles, exp_poles, "workers={workers} poles");
        assert_eq!(ahead.free_form_curve_fits(), exp_ff, "workers={workers} ff");
        assert_eq!(
            ahead.resource_limit(),
            exp_refusal,
            "workers={workers} refusal"
        );
    }
}

#[test]
fn ahead_prefix_sums_stop_early_without_wave_barriers() {
    use super::{AheadPools, AheadRequest};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (mut ir, base_curve) = cylinder_on_spline_intersection(1.0e-5);
    let base_record = ir
        .geometry
        .curves
        .iter()
        .find(|c| c.id == base_curve)
        .unwrap()
        .clone();
    let total_curves = 40_usize;
    let mut curve_ids = vec![base_curve];
    for idx in 1..total_curves {
        let mut copy = base_record.clone();
        copy.id = CurveId::mint(format!("test:approximation:curve#prefix-stop-{idx}")).unwrap();
        curve_ids.push(copy.id.clone());
        ir.geometry.curves.push(copy);
    }
    let curve_strs: Vec<&str> = curve_ids.iter().map(CurveId::as_str).collect();
    let requests: Vec<AheadRequest<'_>> = curve_strs
        .iter()
        .copied()
        .map(AheadRequest::ExactIntersection)
        .collect();

    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);

    let mut probe = Approximator::new(&ir, &context);
    assert!(probe.exact_intersection(curve_strs[0]).is_some());
    let samples_per_curve = super::MAX_SAMPLES - probe.budget.samples;
    let poles_per_curve = super::MAX_POLES - probe.budget.poles;
    let mut probe_exact = Approximator::new(&ir, &context);
    probe_exact.evaluation.strict_curve_work = WorkBudget::new(0);
    probe_exact.evaluation.strict_curve_work.exhaust();
    assert!(probe_exact.exact_intersection(curve_strs[0]).is_some());
    let exact_work_per_curve = probe_exact.evaluation.exact_curve_work.consumed();
    assert!(samples_per_curve > 0 && poles_per_curve > 0 && exact_work_per_curve > 0);

    // 1. Direct AheadPools O(1) short-circuit once prefix 0..=5 exhausts samples, poles, or work.
    for (label, samples_cap, poles_cap, exact_cap) in [
        ("samples", 60, 1000, 1000),
        ("poles", 1000, 60, 1000),
        ("exact_work", 1000, 1000, 60),
    ] {
        let pools = AheadPools::new(
            10,
            [1000, exact_cap, 0],
            true,
            FitBudget::new(samples_cap, poles_cap),
        );
        let calls = AtomicUsize::new(0);
        for item in 0..10 {
            let res = pools.run(
                &context,
                item,
                1,
                |_| true,
                |evaluation, budget| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    assert!(evaluation.exact_curve_work.charge_by(10));
                    evaluation.settle(10);
                    budget.samples -= 10;
                    budget.poles -= 10;
                    budget.largest_grid = 10;
                    true
                },
            );
            assert_eq!(res.is_some(), item < 6, "{label}: item {item}");
        }
        assert_eq!(
            calls.load(Ordering::Relaxed),
            6,
            "{label}: items 6..10 must short-circuit without invoking fit"
        );
    }

    // 2. End-to-end 1T vs 8T vs 16T bit-identical parity and loss counts across exhaustion caps.
    for (label, sample_cap, pole_cap, exact_cap, pre_exhaust_strict) in [
        (
            "samples",
            samples_per_curve * 6 + samples_per_curve / 2,
            super::MAX_POLES,
            super::MAX_EXACT_CURVE_WORK,
            false,
        ),
        (
            "poles_exact",
            super::MAX_SAMPLES,
            poles_per_curve * 6,
            super::MAX_EXACT_CURVE_WORK,
            false,
        ),
        (
            "poles_partial",
            super::MAX_SAMPLES,
            poles_per_curve * 6 + poles_per_curve / 2,
            super::MAX_EXACT_CURVE_WORK,
            false,
        ),
        (
            "exact_work",
            super::MAX_SAMPLES,
            super::MAX_POLES,
            exact_work_per_curve * 6 + exact_work_per_curve / 2,
            true,
        ),
    ] {
        let mut serial = Approximator::new(&ir, &context);
        serial.budget.samples = sample_cap;
        serial.budget.poles = pole_cap;
        serial.evaluation.exact_curve_work = WorkBudget::new(exact_cap);
        if pre_exhaust_strict {
            serial.evaluation.strict_curve_work = WorkBudget::new(0);
            serial.evaluation.strict_curve_work.exhaust();
        }
        let expected: Vec<_> = curve_strs
            .iter()
            .map(|c| serial.exact_intersection(c))
            .collect();

        for workers in [8_usize, 16_usize] {
            let mut ahead = Approximator::new(&ir, &context);
            ahead.budget.samples = sample_cap;
            ahead.budget.poles = pole_cap;
            ahead.evaluation.exact_curve_work = WorkBudget::new(exact_cap);
            if pre_exhaust_strict {
                ahead.evaluation.strict_curve_work = WorkBudget::new(0);
                ahead.evaluation.strict_curve_work.exhaust();
            }
            ahead.fit_requests_ahead_with_workers(&requests, workers);

            let actual: Vec<_> = curve_strs
                .iter()
                .map(|c| ahead.exact_intersection(c))
                .collect();
            assert_eq!(actual.len(), expected.len());
            for (idx, (a, b)) in actual.iter().zip(&expected).enumerate() {
                match (a, b) {
                    (
                        Some(SolvedCurveGeometry::Nurbs(na)),
                        Some(SolvedCurveGeometry::Nurbs(nb)),
                    ) => {
                        assert_eq!(na.degree(), nb.degree(), "{label} w={workers} curve {idx}");
                        assert_eq!(
                            na.knots().iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                            nb.knots().iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                            "{label} w={workers} curve {idx} knots"
                        );
                        assert_eq!(
                            na.pole_rows()
                                .raw_points()
                                .iter()
                                .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
                                .collect::<Vec<_>>(),
                            nb.pole_rows()
                                .raw_points()
                                .iter()
                                .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
                                .collect::<Vec<_>>(),
                            "{label} w={workers} curve {idx} poles"
                        );
                    }
                    _ => assert_eq!(a, b, "{label} w={workers} curve {idx}"),
                }
            }
            assert_eq!(
                ahead.evaluation.counters().map(WorkBudget::consumed),
                serial.evaluation.counters().map(WorkBudget::consumed),
                "{label} w={workers}: work mismatch"
            );
            assert_eq!(
                ahead.budget.samples, serial.budget.samples,
                "{label} w={workers}: samples"
            );
            assert_eq!(
                ahead.budget.poles, serial.budget.poles,
                "{label} w={workers}: poles"
            );
            assert_eq!(
                ahead.free_form_curve_fits(),
                serial.free_form_curve_fits(),
                "{label} w={workers}: free_form_curve_fits"
            );
            assert_eq!(
                ahead.resource_limit(),
                serial.resource_limit(),
                "{label} w={workers}: resource_limit"
            );
        }
    }
}

#[test]
fn commit_ahead_batch_with_chunk_is_atomic_on_mismatch_and_refusal() {
    use super::{AheadKind, AheadRequest, BatchCommitOutcome};

    let (mut ir, curve0) = cylinder_on_spline_intersection(1.0e-5);
    let mut twin = ir.geometry.curves.last().unwrap().clone();
    twin.id = CurveId::mint("test:approximation:curve#atomic-batch-twin").unwrap();
    let curve1 = twin.id.clone();
    ir.geometry.curves.push(twin);
    let requests = [
        AheadRequest::ExactIntersection(curve0.as_str()),
        AheadRequest::ExactIntersection(curve1.as_str()),
    ];

    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut ahead = Approximator::new(&ir, &context);
    ahead.fit_requests_ahead_with_workers(&requests, 4);
    assert!(ahead.exact_ahead.contains_key(curve0.as_str()));
    assert!(ahead.exact_ahead.contains_key(curve1.as_str()));

    let items = vec![
        (AheadKind::ExactIntersection, curve0.as_str()),
        (AheadKind::ExactIntersection, curve1.as_str()),
        (
            AheadKind::ExactIntersection,
            "test:missing:curve#nonexistent",
        ),
    ];
    let dummy_fork = context
        .fork_each(2, &[0_u8, 1_u8], |_, _| Some(()))
        .pop()
        .unwrap();
    let before_samples = ahead.budget.samples;
    let before_poles = ahead.budget.poles;
    assert_eq!(
        ahead.commit_ahead_batch_with_chunk(&items, &dummy_fork),
        BatchCommitOutcome::ApproximatorMismatch
    );
    // Neither budget nor ahead caches were mutated for earlier items in the failed batch.
    assert_eq!(ahead.budget.samples, before_samples);
    assert_eq!(ahead.budget.poles, before_poles);
    assert!(ahead.exact_ahead.contains_key(curve0.as_str()));
    assert!(ahead.exact_ahead.contains_key(curve1.as_str()));
    assert!(ahead.exact_intersections.is_empty());

    // Simulate a chunk fork that trips the context's entity ceiling after ahead items pass.
    let mut tight_policy = DecodePolicy::default();
    tight_policy.limits.max_entities = 2;
    let tight_arena = DecodeArena::new();
    let tight_ctx = DecodeContext::new(&tight_arena, &tight_policy, DecodeDepth::Design);
    let mut tight_ahead = Approximator::new(&ir, &tight_ctx);
    tight_ahead.fit_requests_ahead_with_workers(&requests, 4);
    let heavy_fork = tight_ctx
        .fork_each(2, &[0_u8, 1_u8], |fork_ctx, _| {
            fork_ctx.charge_entities(2, "test entity refusal").ok()?;
            Some(())
        })
        .pop()
        .unwrap();
    tight_ctx
        .charge_entities(1, "consume parent entity budget")
        .unwrap();
    let valid_items = vec![
        (AheadKind::ExactIntersection, curve0.as_str()),
        (AheadKind::ExactIntersection, curve1.as_str()),
    ];
    let tight_samples = tight_ahead.budget.samples;
    let tight_poles = tight_ahead.budget.poles;
    assert_eq!(
        tight_ahead.commit_ahead_batch_with_chunk(&valid_items, &heavy_fork),
        BatchCommitOutcome::ContextRefused
    );
    assert_eq!(tight_ahead.budget.samples, tight_samples);
    assert_eq!(tight_ahead.budget.poles, tight_poles);
    assert!(tight_ahead.exact_ahead.contains_key(curve0.as_str()));
    assert!(tight_ahead.exact_ahead.contains_key(curve1.as_str()));
    assert!(tight_ahead.exact_intersections.is_empty());

    assert_eq!(
        ahead.commit_ahead_batch_with_chunk(&valid_items, &dummy_fork),
        BatchCommitOutcome::Committed
    );
    assert!(ahead.exact_ahead.is_empty());
    assert!(ahead.exact_intersections.contains_key(curve0.as_str()));
    assert!(ahead.exact_intersections.contains_key(curve1.as_str()));
}
