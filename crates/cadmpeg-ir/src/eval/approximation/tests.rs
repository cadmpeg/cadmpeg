// SPDX-License-Identifier: Apache-2.0

use super::{
    chart_ending_on_edge_vertices, missed_trims, sample, Approximator, Axis, CurveEdges, Evaluate,
    FitBudget, FitEvaluation, TrimMiss, SEED_PATCHES,
};
use crate::document::CadIr;
use crate::eval::admission::EvaluationAdmission;
use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles, PlacedPcurve,
};
use crate::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use crate::geometry::surface_curves::SurfaceCurveFamily;
use crate::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, MAX_GEOMETRY_NESTING,
};
use crate::ids::{CurveId, PcurveId, ProceduralCurveId, SurfaceId};
use crate::index::{ModelIndex, StandardIndex};
use crate::math::{Point2, Point3};
use crate::scalar::DirectedParameterRange;
use crate::scalar::FinitePoint2;
use crate::topology::{Face, PcurveUse};
use crate::transform::Transform2;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

/// Whether every stated trim on `faces` meets its edge.
fn trims_meet_vertices(
    ir: &CadIr,
    index: &ModelIndex<'_>,
    faces: &[&Face],
    ranges: [[f64; 2]; 2],
    residual: f64,
    evaluation: &FitEvaluation<'_>,
    evaluate: &mut Evaluate<'_>,
) -> bool {
    missed_trims(
        index,
        &CurveEdges {
            edges: &ir.geometry.edges,
            by_curve: std::sync::OnceLock::new(),
        },
        faces,
        ranges,
        residual,
        evaluation,
        evaluate,
    )
    .is_some_and(|missed| missed.is_empty())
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

fn nurbs_pcurve(degree: u32, knots: Vec<f64>, uv: &[(f64, f64)]) -> PcurveGeometry {
    let points = uv
        .iter()
        .map(|&(u, v)| FinitePoint2::new(Point2::new(u, v)).unwrap())
        .collect();
    let nurbs = PcurveNurbs::new(
        degree,
        knots,
        PcurveNurbsPoles::Polynomial { points },
        false,
    )
    .unwrap();
    PcurveGeometry::Nurbs { nurbs }
}

fn push_surface_curve(
    ir: &mut crate::CadIr,
    name: &str,
    surface: SurfaceId,
    pcurve: PcurveGeometry,
) -> CurveId {
    let curve = CurveId::mint(format!("test:approximation:curve#{name}")).unwrap();
    let construction =
        ProceduralCurveId::mint(format!("test:approximation:construction#{name}")).unwrap();
    let context = IntcurveSupportContext::try_new(
        [
            IntcurveSupportSide {
                surface: Some(surface),
                pcurve: Some(SupportPcurve::new(pcurve, None)),
                ..IntcurveSupportSide::new()
            },
            IntcurveSupportSide::new(),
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
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Procedural {
            construction,
            cache: None,
        },
    ));
    curve
}

fn approximate(ir: &crate::CadIr, curve: &CurveId) -> Option<SolvedCurveGeometry> {
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    Approximator::new(ir, &context).curve(curve.as_str())
}

#[test]
fn a_cornered_curve_on_a_spline_surface_is_fitted_with_a_pole_on_the_corner() {
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};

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
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(spline)),
    ));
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
    let pcurve = nurbs_pcurve(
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
        &uv,
    );
    let curve = push_surface_curve(&mut ir, "cornered", surface.clone(), pcurve);

    let Some(SolvedCurveGeometry::Nurbs(fitted)) = approximate(&ir, &curve) else {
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
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};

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
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(spline)),
    ));
    let pcurve = nurbs_pcurve(1, vec![0.0, 0.0, 1.0, 1.0], &[(1.0, 1.0), (0.0, 1.0)]);
    let curve = push_surface_curve(&mut ir, "isocurve", surface, pcurve);

    let Some(SolvedCurveGeometry::Nurbs(exact)) = approximate(&ir, &curve) else {
        panic!("a constant-parameter curve on a spline surface has an exact spline form");
    };

    assert_eq!(exact.degree(), 2);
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
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::surface_payloads::LinearSweepSurfaceConstruction;
    use crate::geometry::{ProceduralSurface, Surface, SurfaceGeometry};
    use crate::ids::ProceduralSurfaceId;
    use crate::math::Vector3;

    let mut ir = crate::examples::unit_cube().unwrap();
    let knots = vec![0.0, 0.0, 0.0, 0.25, 1.0, 1.0, 1.0];
    let poles = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 2.0, 0.0),
        Point3::new(2.0, -1.0, 0.0),
        Point3::new(3.0, 0.0, 0.0),
    ];
    let directrix = CurveId::mint("test:approximation:curve#directrix").unwrap();
    ir.geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(2, knots.clone(), poles.to_vec(), None, false).unwrap(),
        )),
    ));
    let surface = SurfaceId::mint("test:approximation:surface#sweep").unwrap();
    let sweep = ProceduralSurfaceId::mint("test:approximation:construction#sweep").unwrap();
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Procedural {
            construction: sweep.clone(),
            cache: None,
        },
    ));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        sweep,
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(0.0, 0.0, 2.0))
                .unwrap(),
        ),
        None,
    ));
    let pcurve = nurbs_pcurve(1, vec![0.0, 0.0, 1.0, 1.0], &[(1.0, 0.5), (0.0, 0.5)]);
    let curve = push_surface_curve(&mut ir, "across-sweep", surface, pcurve);

    let Some(SolvedCurveGeometry::Nurbs(exact)) = approximate(&ir, &curve) else {
        panic!("a constant-parameter curve on a linear sweep has an exact spline form");
    };

    assert_eq!(exact.degree(), 2);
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
    let pcurve = nurbs_pcurve(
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
        &uv,
    );
    let curve = push_surface_curve(&mut ir, "kinked", plane.clone(), pcurve);

    let Some(SolvedCurveGeometry::Nurbs(exact)) = approximate(&ir, &curve) else {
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
    let surface = ir.geometry.faces[0].surface.clone();
    let curve = push_surface_curve(&mut ir, "deep", surface, pcurve);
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

#[test]
fn a_trim_must_reach_both_vertices_of_its_edge() {
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    for (range, meets) in [
        ([0.0, 10.0], true),
        ([10.0, 0.0], true),
        ([0.0, 1.0e-9], false),
        ([0.0, 5.0], false),
    ] {
        let mut ir = crate::examples::unit_cube().unwrap();
        let pcurve = PcurveId::mint("test:model:pcurve#bottom").unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
            ),
            metadata: PcurveMetadata::default(),
        });
        let edge = ir.geometry.edges[0].id.clone();
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.edge == edge)
            .unwrap();
        coedge.pcurves = vec![PcurveUse {
            parameter_range: Some(DirectedParameterRange::new(range).unwrap()),
            ..PcurveUse::new(pcurve)
        }];
        let owner = coedge.owner_loop.clone();
        let index = ModelIndex::new_model_only(&ir);
        let owner = index.loops(owner.as_str(), StandardIndex).unwrap();
        let face = index.faces(owner.face.as_str(), StandardIndex).unwrap();
        assert_eq!(
            trims_meet_vertices(
                &ir,
                &index,
                &[face],
                [[0.0, 10.0], [0.0, 10.0]],
                RESIDUAL,
                &Approximator::new(&ir, &context).evaluation,
                &mut |u, v| Some(Point3::new(u, v, 0.0)),
            ),
            meets,
            "{range:?}"
        );
    }
}

#[test]
fn a_trim_must_follow_its_edge_in_the_middle_and_in_order() {
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    for (degree, knots, uv, label, least) in [
        (
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &[(0.0, 0.0), (5.0, 2.0), (10.0, 0.0)][..],
            "bulge",
            0.9,
        ),
        (
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            &[(0.0, 0.0), (12.0, 0.0), (-2.0, 0.0), (10.0, 0.0)][..],
            "fold",
            0.5,
        ),
        (
            1,
            vec![0.0, 0.0, 0.01, 0.03, 0.05, 1.0, 1.0],
            &[(0.0, 0.0), (0.1, 0.0), (0.3, 2.0), (0.5, 0.0), (10.0, 0.0)][..],
            "spike at a knot between two samples",
            0.9,
        ),
    ] {
        let mut ir = crate::examples::unit_cube().unwrap();
        let pcurve = PcurveId::mint("test:model:pcurve#bad").unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve.clone(),
            geometry: nurbs_pcurve(degree, knots, uv),
            metadata: PcurveMetadata::default(),
        });
        let edge = ir.geometry.edges[0].id.clone();
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.edge == edge)
            .unwrap();
        coedge.pcurves = vec![PcurveUse {
            parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
            ..PcurveUse::new(pcurve)
        }];
        let owner = coedge.owner_loop.clone();
        let index = ModelIndex::new_model_only(&ir);
        let owner = index.loops(owner.as_str(), StandardIndex).unwrap();
        let face = index.faces(owner.face.as_str(), StandardIndex).unwrap();
        let missed = missed_trims(
            &index,
            &CurveEdges {
                edges: &ir.geometry.edges,
                by_curve: std::sync::OnceLock::new(),
            },
            &[face],
            [[0.0, 10.0], [-5.0, 10.0]],
            RESIDUAL,
            &Approximator::new(&ir, &context).evaluation,
            &mut |u, v| Some(Point3::new(u, v, 0.0)),
        )
        .expect("a miss between the ends does not refuse the surface");
        assert!(
            matches!(
                missed.as_slice(),
                [(_, _, TrimMiss::Between(deviation))] if *deviation > least
            ),
            "{label}: {missed:?}"
        );
    }
}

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
    assert_eq!(evaluations, 10 * 13 + 13 * 17 - 4 * 5);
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
    let knots = &grid.knots[0];
    let breaks: Vec<f64> = knots[1..knots.len() - 1]
        .iter()
        .copied()
        .step_by(3)
        .collect();
    let widths: Vec<f64> = breaks.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let narrowest = widths.iter().copied().fold(f64::INFINITY, f64::min);
    let widest = widths.iter().copied().fold(0.0, f64::max);
    assert!(widest >= 64.0 * narrowest, "{widths:?}");
    let narrow_at = breaks[widths.iter().position(|&width| width == narrowest).unwrap()];
    assert!((narrow_at - 0.3).abs() < 0.05, "{narrow_at}");
    assert!(asked < 2_000, "{asked}");
}

fn cylinder_on_spline_intersection(linear: f64) -> (crate::CadIr, CurveId) {
    cylinder_on_spline_from(linear, -2.0)
}

/// The spline surface lies between `border` and 2 along x.
fn cylinder_on_spline_from(linear: f64, border: f64) -> (crate::CadIr, CurveId) {
    use crate::geometry::analytic::CylinderSurface;
    use crate::geometry::intersection_curves::IntcurveSupportSide;
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};

    let mut ir = crate::examples::unit_cube().unwrap();
    ir.tolerances.linear = crate::scalar::PositiveLength::new(linear).unwrap();
    let between = |first: f64| [0.0, 1.0, 2.0, 3.0].map(|step| first + (2.0 - first) * step / 3.0);
    let (across, along) = (between(border), between(-2.0));
    let spline = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            across
                .iter()
                .map(|&x| {
                    along
                        .iter()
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
        ir.geometry
            .surfaces
            .push(Surface::new(id.clone(), SurfaceGeometry::Solved(geometry)));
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
        ..IntcurveSupportSide::new()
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
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        },
    ));
    (ir, curve)
}

fn departure_from_supports(fitted: &NurbsCurve, steps: u32) -> f64 {
    let domain = crate::geometry::nurbs::nurbs_curve_parameter_domain(fitted)
        .map(crate::scalar::IncreasingParameterInterval::endpoints)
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
fn an_intersection_that_leaves_a_surface_is_fitted_where_its_edges_run() {
    use crate::ids::EdgeId;
    use crate::topology::{Edge, EdgeCarrier};

    let linear = 1.0e-5;
    let fitted_within = |ranges: &[[f64; 2]], stated: Option<f64>| {
        let (mut ir, curve) = cylinder_on_spline_from(linear, -0.2);
        let ProceduralCurveDefinition::Intersection { context, asm, .. } =
            ir.geometry.procedural_curves[0].definition().clone()
        else {
            panic!("an intersection");
        };
        ir.geometry.procedural_curves[0] = ProceduralCurve::new(
            ir.geometry.procedural_curves[0].id.clone(),
            ProceduralCurveDefinition::Intersection {
                context,
                asm,
                cache: stated
                    .map(|fit| crate::geometry::legacy_cache::LegacyCache::try_new(fit).unwrap()),
            },
        );
        for (ordinal, &range) in ranges.iter().enumerate() {
            ir.geometry.edges.push(Edge::new(
                EdgeId::mint(format!("test:approximation:edge#{ordinal}")).unwrap(),
                EdgeCarrier::new(Some(curve.clone()), Some(range)).unwrap(),
            ));
        }
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        match Approximator::new(&ir, &context).exact_intersection(curve.as_str()) {
            Some(SolvedCurveGeometry::Nurbs(fitted)) => Some(fitted),
            _ => None,
        }
    };
    let fitted = |ranges: &[[f64; 2]]| fitted_within(ranges, None);
    let on_the_surface = fitted(&[[4.0, 6.5], [1.0, 4.0]]).unwrap();
    let domain = crate::geometry::nurbs::nurbs_curve_parameter_domain(&on_the_surface)
        .map(crate::scalar::IncreasingParameterInterval::endpoints);
    assert_eq!(domain, Some([1.0, 6.5]));
    assert!(departure_from_supports(&on_the_surface, 4000) <= linear);
    assert!(fitted(&[]).is_none());
    assert!(fitted(&[[1.0, 4.0], [4.0, 7.9]]).is_none());

    // The edge ends about 0.002 past the border.
    let past = [[1.0, 7.37]];
    assert!(fitted_within(&past, Some(0.0005)).is_none());
    let over_the_border = fitted_within(&past, Some(0.02)).unwrap();
    assert!(departure_from_supports(&over_the_border, 4000) <= linear);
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
        let curve = |id: &CurveId, geometry| Curve::new(id.clone(), geometry);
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
        approximate(&ir, &owner)
    };

    assert!(fit([0.0, 0.5]).is_none());
    assert!(fit([0.0, 0.25]).is_some());
    assert!(fit([0.5, 1.0]).is_some());
}

#[test]
fn a_spatial_offset_of_a_spline_is_fitted_over_the_domain_of_the_spline() {
    use crate::geometry::curve_payloads::SpatialOffsetCurveConstruction;
    use crate::math::Vector3;

    let source = CurveId::mint("test:offset:curve#source").unwrap();
    let owner = CurveId::mint("test:offset:curve#offset").unwrap();
    let construction = ProceduralCurveId::mint("test:offset:construction#offset").unwrap();
    let parabola = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 2.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let mut ir = crate::examples::unit_cube().unwrap();
    for (id, geometry) in [
        (
            &source,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(parabola)),
        ),
        (
            &owner,
            CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ),
    ] {
        ir.geometry.curves.push(Curve::new(id.clone(), geometry));
    }
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction,
        ProceduralCurveDefinition::SpatialOffset(
            SpatialOffsetCurveConstruction::try_new(
                source,
                0.25,
                Vector3::new(0.0, 0.0, 1.0),
                None,
            )
            .unwrap(),
        ),
    ));
    let fitted = approximate(&ir, &owner).expect("fitted offset");
    for t in [0.0_f64, 0.31, 0.77, 1.0] {
        let normal = 0.25 / 1.0_f64.hypot(2.0 * t);
        let expected = Point3::new(2.0 * t - 2.0 * t * normal, 2.0 * t * t + normal, 0.0);
        let actual = crate::eval::decode::curve_point(EvaluationAdmission::Standard, &fitted, t)
            .unwrap()
            .get();
        assert!(actual.distance(expected) <= ir.tolerances.linear.get());
    }
}

#[test]
fn plane_projection_retains_conic_carriers() {
    use crate::geometry::analytic::PlaneSurface;
    use crate::geometry::SolvedSurfaceGeometry;
    use crate::math::Vector3;
    use crate::scalar::OrthonormalFrame3;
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

#[track_caller]
fn assert_same_carriers(
    actual: &[Option<SolvedCurveGeometry>],
    expected: &[Option<SolvedCurveGeometry>],
    case: &str,
) {
    for (idx, (a, b)) in actual.iter().zip(expected).enumerate() {
        match (a, b) {
            (Some(SolvedCurveGeometry::Nurbs(na)), Some(SolvedCurveGeometry::Nurbs(nb))) => {
                assert_eq!(na.degree(), nb.degree(), "{case}curve {idx} degree");
                assert_eq!(
                    na.knots().iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    nb.knots().iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    "{case}curve {idx} knots"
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
                    "{case}curve {idx} poles"
                );
            }
            _ => assert_eq!(a, b, "{case}curve {idx}"),
        }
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
        ahead.fit_requests_ahead_with_workers(
            curve_strs
                .iter()
                .copied()
                .map(super::AheadRequest::ExactIntersection),
            workers,
        );

        if workers > 1 {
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
        assert_same_carriers(&actual, &expected, "");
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
            ahead.fit_requests_ahead_with_workers(requests.iter().copied(), workers);

            let actual: Vec<_> = curve_strs
                .iter()
                .map(|c| ahead.exact_intersection(c))
                .collect();
            assert_eq!(actual.len(), expected.len());
            assert_same_carriers(&actual, &expected, &format!("{label} w={workers} "));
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
    ahead.fit_requests_ahead_with_workers(requests, 4);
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
    assert_eq!(ahead.budget.samples, before_samples);
    assert_eq!(ahead.budget.poles, before_poles);
    assert!(ahead.exact_ahead.contains_key(curve0.as_str()));
    assert!(ahead.exact_ahead.contains_key(curve1.as_str()));
    assert!(ahead.exact_intersections.is_empty());

    let mut tight_policy = DecodePolicy::default();
    tight_policy.limits.max_entities = 2;
    let tight_arena = DecodeArena::new();
    let tight_ctx = DecodeContext::new(&tight_arena, &tight_policy, DecodeDepth::Design);
    let mut tight_ahead = Approximator::new(&ir, &tight_ctx);
    tight_ahead.fit_requests_ahead_with_workers(requests, 4);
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
    assert_eq!(ahead.exact_ahead.len(), 0);
    assert!(ahead.exact_intersections.contains_key(curve0.as_str()));
    assert!(ahead.exact_intersections.contains_key(curve1.as_str()));
}

#[test]
fn certified_projection_sets_samples_ran_out_when_budget_refuses() {
    use crate::geometry::analytic::{CylinderSurface, LineCurve};
    use crate::geometry::curve_payloads::ProjectionCurvePayload;
    use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::surface_curves::ProjectionTail;
    use crate::geometry::{
        Curve, CurveGeometry, ProceduralCurve, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use crate::ids::{ProceduralCurveId, SurfaceId};
    use crate::math::Vector3;
    use crate::CadIr;

    let mut ir = CadIr::empty();
    let source = CurveId::mint("test:certified:curve#source").unwrap();
    let support = SurfaceId::mint("test:certified:surface#cylinder").unwrap();
    let owner = CurveId::mint("test:certified:curve#projected").unwrap();
    let construction = ProceduralCurveId::mint("test:certified:construction#projected").unwrap();
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let line = LineCurve::try_new(Point3::new(3.0, 0.0, 0.0), z).unwrap();
    let cylinder = CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), z, x, 1.0).unwrap();
    let side = |surface| IntcurveSupportSide {
        surface,
        ..IntcurveSupportSide::new()
    };
    let context = IntcurveSupportContext::try_new(
        [side(Some(support.clone())), side(None)],
        [0.0, 1.0],
        std::array::from_fn(|_| Vec::new()),
    )
    .unwrap();
    let payload = ProjectionCurvePayload::try_new(
        context,
        false,
        source.clone(),
        ProjectionTail::EarlyClose { flag: false },
        None,
    )
    .unwrap();
    ir.geometry.curves.push(Curve::new(
        source,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
    ));
    ir.geometry.surfaces.push(Surface::new(
        support,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)),
    ));
    ir.geometry.curves.push(Curve::new(
        owner.clone(),
        CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction,
        ProceduralCurveDefinition::Projection(payload.clone()),
    ));

    let arena = DecodeArena::new();
    let decode_ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let approxi = Approximator::new(&ir, &decode_ctx);
    let index = ModelIndex::new_model_only(&ir);
    let mut budget = FitBudget::new(2, 100);
    let fit = super::certified::fit(
        &index,
        &payload,
        [0.0, 1.0],
        1e-4,
        &approxi.evaluation,
        &mut budget,
        &owner,
    );
    assert!(fit.is_none());
    assert!(
        budget.samples_ran_out,
        "certified::fit returned None on exhausted sample budget without setting samples_ran_out"
    );
}

#[test]
fn surface_fit_at_far_angle_matches_origin_within_tolerance() {
    use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use crate::math::portable::Portable;

    let radius = 10.0_f64;
    let span = 1.0_f64;
    let fit_at = |start: f64, doc_tol: f64| {
        let tol = doc_tol * super::TOLERANCE_FRACTION;
        let mut cyl = |u: f64, v: f64| {
            Some(Point3::new(
                radius * u.portable_cos(),
                radius * u.portable_sin(),
                v,
            ))
        };
        let mut budget = FitBudget::new(usize::MAX, usize::MAX);
        let grid = sample(
            [
                Axis::new([start, start + span], &[], SEED_PATCHES).unwrap(),
                Axis::new([0.0, 10.0], &[], SEED_PATCHES).unwrap(),
            ],
            false,
            tol,
            &mut budget,
            &mut cyl,
        )
        .expect("cylinder fits");
        let [u_knots, v_knots] = grid.knots;
        let surface = NurbsSurface::new(
            NurbsSurfaceAxis::new(3, u_knots, false),
            NurbsSurfaceAxis::new(3, v_knots, false),
            NurbsPoleGrid::Polynomial { rows: grid.rows },
            false,
        )
        .unwrap();
        let mut max_err = 0.0_f64;
        for i in 0..=80 {
            let u = start + span * (f64::from(i) + 0.37) / 81.0;
            let v = 10.0 * (f64::from(i % 20) + 0.41) / 20.0;
            let actual = crate::eval::decode::nurbs_surface_point(
                EvaluationAdmission::Standard,
                &surface,
                u,
                v,
            )
            .unwrap()
            .get();
            let expected = cyl(u, v).unwrap();
            max_err = max_err.max(actual.distance(expected));
        }
        (max_err, tol)
    };
    for doc_tol in [1.0e-5, 1.0e-7] {
        let (far_err, tol) = fit_at(-27298.0, doc_tol);
        let (near_err, _) = fit_at(0.0, doc_tol);
        assert!(
            far_err <= tol,
            "far angle error {far_err} exceeded tol {tol} (doc_tol {doc_tol})"
        );
        assert!(
            near_err <= tol,
            "near angle error {near_err} exceeded tol {tol} (doc_tol {doc_tol})"
        );
    }
}

#[test]
fn two_faces_on_one_procedural_surface_with_one_bad_trim_keeps_the_surface() {
    use crate::geometry::analytic::LineCurve;
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::surface_payloads::ExtrusionSurfaceConstruction;
    use crate::geometry::{ProceduralSurface, SurfaceGeometry};
    use crate::ids::{CoedgeId, LoopId, ProceduralSurfaceId};
    use crate::math::Vector3;

    let mut ir = crate::examples::unit_cube().unwrap();
    let face_index = ir
        .geometry
        .faces
        .iter()
        .position(|face| {
            let Some(loop_id) = face.loops.stated().next() else {
                return false;
            };
            let Some(lp) = ir.geometry.loops.iter().find(|l| &l.id == loop_id) else {
                return false;
            };
            lp.coedges().iter().all(|cid| {
                let Some(c) = ir.geometry.coedges.iter().find(|c| &c.id == cid) else {
                    return false;
                };
                let Some(e) = ir.geometry.edges.iter().find(|e| e.id == c.edge) else {
                    return false;
                };
                e.vertices().all(|vid| {
                    let Some(v) = ir.geometry.vertices.iter().find(|v| &v.id == vid) else {
                        return false;
                    };
                    ir.geometry
                        .points
                        .iter()
                        .find(|p| p.id == v.point)
                        .is_some_and(|p| p.position().get().z == 0.0)
                })
            })
        })
        .expect("unit cube has a z=0 face");
    let shared_surface = ir.geometry.faces[face_index].surface.clone();
    let directrix = CurveId::mint("test:model:curve#directrix").unwrap();
    ir.geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
    ));
    let construction = ProceduralSurfaceId::mint("test:model:construction#plane").unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                directrix,
                None,
                Vector3::new(0.0, 1.0, 0.0),
                None,
                None,
            )
            .unwrap(),
        ),
        None,
    ));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == shared_surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    let point_of_vertex = |vid: &crate::ids::VertexId| {
        let v = ir.geometry.vertices.iter().find(|v| &v.id == vid).unwrap();
        ir.geometry
            .points
            .iter()
            .find(|p| p.id == v.point)
            .unwrap()
            .position()
            .get()
    };
    let face0_loop = ir.geometry.faces[face_index]
        .loops
        .stated()
        .next()
        .unwrap()
        .clone();
    let face0_coedges: Vec<_> = ir
        .geometry
        .loops
        .iter()
        .find(|l| l.id == face0_loop)
        .unwrap()
        .coedges()
        .to_vec();
    let mut face0_first = None;
    let mut face0_first_pcurve = None;
    for (idx, cid) in face0_coedges.iter().enumerate() {
        let coedge = ir
            .geometry
            .coedges
            .iter()
            .find(|c| &c.id == cid)
            .unwrap()
            .clone();
        let edge = ir
            .geometry
            .edges
            .iter()
            .find(|e| e.id == coedge.edge)
            .unwrap();
        let ends = edge.ends.as_ref().unwrap();
        let p0 = point_of_vertex(&ends.start);
        let p1 = point_of_vertex(&ends.end);
        let dir = p1.vector_from(p0);
        let len = dir.norm();
        let pid = PcurveId::mint(format!("test:model:pcurve#side{idx}")).unwrap();
        let line_geom = PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(p0.x, p0.y),
                Point2::new(dir.x / len, dir.y / len),
            )
            .unwrap(),
        );
        ir.geometry.pcurves.push(Pcurve {
            id: pid.clone(),
            geometry: line_geom,
            metadata: PcurveMetadata::default(),
        });
        let range = if idx == 0 {
            face0_first = Some(coedge.clone());
            face0_first_pcurve = Some(pid.clone());
            [0.0, 1.0e-9]
        } else {
            [0.0, len]
        };
        ir.geometry
            .coedges
            .iter_mut()
            .find(|c| &c.id == cid)
            .unwrap()
            .pcurves = vec![PcurveUse {
            parameter_range: Some(DirectedParameterRange::new(range).unwrap()),
            ..PcurveUse::new(pid)
        }];
    }
    // Attach face 1 to the same procedural surface with a valid trim on side 0.
    let face0_coedge = face0_first.unwrap();
    let edge0 = ir
        .geometry
        .edges
        .iter()
        .find(|e| e.id == face0_coedge.edge)
        .unwrap();
    let ends0 = edge0.ends.as_ref().unwrap();
    let len0 = point_of_vertex(&ends0.end).distance(point_of_vertex(&ends0.start));
    let mut face1 = ir.geometry.faces[face_index].clone();
    face1.id = crate::ids::FaceId::mint("test:model:face#extra").unwrap();
    let loop1_id = LoopId::mint("test:model:loop#extra").unwrap();
    let coedge1_id = CoedgeId::mint("test:model:coedge#extra").unwrap();
    let mut loop1 = ir
        .geometry
        .loops
        .iter()
        .find(|l| l.id == face0_loop)
        .unwrap()
        .clone();
    loop1.id = loop1_id.clone();
    loop1.face = face1.id.clone();
    loop1
        .replace_ring(vec![coedge1_id.clone()], Vec::new())
        .unwrap();
    let mut coedge1 = face0_coedge;
    coedge1.id = coedge1_id;
    coedge1.owner_loop = loop1_id.clone();
    coedge1.pcurves = vec![PcurveUse {
        parameter_range: Some(DirectedParameterRange::new([0.0, len0]).unwrap()),
        ..PcurveUse::new(face0_first_pcurve.unwrap())
    }];
    face1.loops = crate::topology::FaceLoops::unspecified(vec![loop1_id]);
    ir.geometry.faces.push(face1);
    ir.geometry.loops.push(loop1);
    ir.geometry.coedges.push(coedge1);

    let face0 = ir.geometry.faces[face_index].id.clone();
    let extra = "test:model:face#extra";
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut approximator = Approximator::new(&ir, &context);
    assert!(
        approximator.surface(shared_surface.as_str()).is_some(),
        "the face whose trims meet keeps the shared procedural surface fitted"
    );
    let missed =
        |face: &str, side: &str| approximator.trim_miss(shared_surface.as_str(), face, side);
    assert_eq!(
        missed(face0.as_str(), "test:model:pcurve#side0"),
        Some(TrimMiss::Ends)
    );
    assert_eq!(missed(face0.as_str(), "test:model:pcurve#side1"), None);
    assert_eq!(missed(extra, "test:model:pcurve#side0"), None);

    // With a bad trim on each face, no face shows that the fit is right.
    ir.geometry.coedges.last_mut().unwrap().pcurves[0].parameter_range =
        Some(DirectedParameterRange::new([0.0, 1.0e-9]).unwrap());
    let mut approximator = Approximator::new(&ir, &context);
    assert!(approximator.surface(shared_surface.as_str()).is_none());
}

mod trims;

#[test]
fn curve_domain_uses_closed_traversal_range_for_circle_and_ellipse() {
    use crate::geometry::analytic::{CircleCurve, EllipseCurve};
    use crate::math::Vector3;
    use std::f64::consts::TAU;

    let mut ir = crate::examples::unit_cube().unwrap();
    let circle_id = CurveId::mint("test:model:curve#circle").unwrap();
    let ellipse_id = CurveId::mint("test:model:curve#ellipse").unwrap();
    ir.geometry.curves.push(Curve::new(
        circle_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        )),
    ));
    ir.geometry.curves.push(Curve::new(
        ellipse_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
                3.0,
            )
            .unwrap(),
        )),
    ));
    let index = ModelIndex::new_model_only(&ir);
    let edges = super::CurveEdges {
        edges: &ir.geometry.edges,
        by_curve: std::sync::OnceLock::new(),
    };
    assert_eq!(
        super::curve_domain(&index, &edges, &circle_id),
        Some([0.0, TAU])
    );
    assert_eq!(
        super::curve_domain(&index, &edges, &ellipse_id),
        Some([0.0, TAU])
    );
}

#[test]
fn curve_domain_prefers_edge_arc_over_full_circle_turn() {
    use crate::geometry::analytic::CircleCurve;
    use crate::math::Vector3;
    use crate::topology::EdgeCarrier;
    use std::f64::consts::FRAC_PI_2;

    let mut ir = crate::examples::unit_cube().unwrap();
    let arc_id = CurveId::mint("test:model:curve#arc").unwrap();
    ir.geometry.curves.push(Curve::new(
        arc_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        )),
    ));
    let arc_range = [3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2];
    let mut edge = ir.geometry.edges[0].clone();
    edge.id = crate::ids::EdgeId::mint("test:model:edge#arc").unwrap();
    edge.carrier = EdgeCarrier::new(Some(arc_id.clone()), Some(arc_range)).unwrap();
    ir.geometry.edges.push(edge);
    let index = ModelIndex::new_model_only(&ir);
    let edges = super::CurveEdges {
        edges: &ir.geometry.edges,
        by_curve: std::sync::OnceLock::new(),
    };
    assert_eq!(
        super::curve_domain(&index, &edges, &arc_id),
        Some(arc_range)
    );
}

#[test]
fn non_proportional_trim_on_circular_edge_passes_trims_meet_vertices() {
    use crate::geometry::analytic::CircleCurve;
    use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
    use crate::math::portable::Portable;
    use crate::math::Vector3;
    use crate::scalar::FinitePoint3;
    use crate::topology::EdgeCarrier;
    use std::f64::consts::FRAC_PI_2;

    // Quarter-circle edge of radius 10 in the z=0 plane (chord sagitta ~0.012 mm > 1e-4).
    let radius = 10.0_f64;
    let mut ir = crate::examples::unit_cube().unwrap();
    let arc_id = CurveId::mint("test:model:curve#quarter").unwrap();
    ir.geometry.curves.push(Curve::new(
        arc_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )),
    ));
    let face0_loop = ir.geometry.faces[0].loops.stated().next().unwrap().clone();
    let coedge_idx = ir
        .geometry
        .coedges
        .iter()
        .position(|c| c.owner_loop == face0_loop)
        .unwrap();
    let edge_id = ir.geometry.coedges[coedge_idx].edge.clone();
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|e| e.id == edge_id)
        .unwrap();
    edge.carrier = EdgeCarrier::new(Some(arc_id), Some([0.0, FRAC_PI_2])).unwrap();
    let ends = edge.ends.as_ref().unwrap().clone();
    let start_point_id = ir
        .geometry
        .vertices
        .iter()
        .find(|v| v.id == ends.start)
        .unwrap()
        .point
        .clone();
    let end_point_id = ir
        .geometry
        .vertices
        .iter()
        .find(|v| v.id == ends.end)
        .unwrap()
        .point
        .clone();
    ir.geometry
        .points
        .iter_mut()
        .find(|p| p.id == start_point_id)
        .unwrap()
        .set_position(FinitePoint3::new(Point3::new(radius, 0.0, 0.0)).unwrap());
    ir.geometry
        .points
        .iter_mut()
        .find(|p| p.id == end_point_id)
        .unwrap()
        .set_position(FinitePoint3::new(Point3::new(0.0, radius, 0.0)).unwrap());
    // Non-proportional quadratic B-spline pcurve in cylinder (u = angle, v = z):
    // u(t) = FRAC_PI_2 * t^2 (control points 0, 0, FRAC_PI_2).
    let pcurve_id = PcurveId::mint("test:model:pcurve#nonprop").unwrap();
    let nurbs = PcurveNurbs::new(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                FinitePoint2::new(Point2::new(FRAC_PI_2, 0.0)).unwrap(),
            ],
        },
        false,
    )
    .unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Nurbs { nurbs },
        metadata: PcurveMetadata::default(),
    });
    // Keep only the single coedge on face 0's loop so the check exercises the circular trim.
    let coedge_id = ir.geometry.coedges[coedge_idx].id.clone();
    ir.geometry.coedges[coedge_idx].pcurves = vec![PcurveUse {
        parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        ..PcurveUse::new(pcurve_id)
    }];
    ir.geometry
        .loops
        .iter_mut()
        .find(|l| l.id == face0_loop)
        .unwrap()
        .replace_ring(vec![coedge_id], Vec::new())
        .unwrap();
    let index = ModelIndex::new_model_only(&ir);
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let evaluation = super::FitEvaluation {
        context: &context,
        work: WorkBudget::new(1 << 20),
        exact_curve_work: WorkBudget::new(1 << 20),
        strict_curve_work: WorkBudget::new(1 << 20),
        refusal: std::cell::Cell::new(None),
        ahead: None,
    };
    let mut cyl_eval = |u: f64, v: f64| {
        Some(Point3::new(
            radius * u.portable_cos(),
            radius * u.portable_sin(),
            v,
        ))
    };
    let face_ref = &ir.geometry.faces[0];
    assert!(
        trims_meet_vertices(
            &ir,
            &index,
            &[face_ref],
            [[0.0, FRAC_PI_2], [-1.0, 1.0]],
            1.0e-4,
            &evaluation,
            &mut cyl_eval,
        ),
        "valid non-proportional trim on radius-10 circular edge must pass"
    );
}
