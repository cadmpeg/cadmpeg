// SPDX-License-Identifier: Apache-2.0

use std::cell::Cell;

use super::super::{keep_refusal, FitBudget, FitEvaluation, MAX_POLES, MAX_SAMPLES};
use super::LinearSweep;
use crate::eval::admission::EvaluationAdmission;
use crate::eval::{model_surface_point_by_id, procedural_surface_breaks};
use crate::geometry::analytic::CircleCurve;
use crate::geometry::legacy_cache::CacheContract;
use crate::geometry::nurbs::{NurbsCurve, NurbsSurface};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::revision_forms::{
    RevisionCacheForm, RevisionSurfaceForm, RevisionSurfaceParameterization,
};
use crate::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use crate::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use crate::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use crate::index::{ModelIndex, StandardIndex};
use crate::math::{Point3, Vector3};
use crate::CadIr;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, WorkBudget};

/// A rational quadratic over the directrix domain `[0, 2]`.
fn rational_directrix() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 0.5, 2.0, 2.0, 2.0],
            vec![
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.5),
                Point3::new(-0.5, 2.0, 1.0),
                Point3::new(-1.0, 0.0, 2.0),
            ],
            Some(vec![1.0, 0.7, 1.3, 1.0]),
            false,
        )
        .unwrap(),
    )
}

fn reversed_form() -> Option<CacheContract<RevisionSurfaceForm>> {
    CacheContract::from_form(Some(RevisionSurfaceForm {
        revision: crate::scalar::PositiveI64::new(1).unwrap(),
        support_bounds: [None; 4],
        reference_endpoints: [None; 2],
        second_endpoints: [None; 2],
        flags: vec![true],
        cache: RevisionCacheForm::Parameterization(RevisionSurfaceParameterization::default()),
        discontinuities: Default::default(),
        tail_flag: false,
        trailing_flags: Vec::new(),
    }))
}

fn extrusion(
    directrix: SolvedCurveGeometry,
    interval: Option<[f64; 2]>,
    surface_interval: Option<[f64; 2]>,
    reversed: bool,
) -> (CadIr, SurfaceId) {
    let curve = CurveId::mint("test:approximation:curve#sweep-directrix").unwrap();
    let surface = SurfaceId::mint("test:approximation:surface#extrusion").unwrap();
    let construction =
        ProceduralSurfaceId::mint("test:approximation:construction#extrusion").unwrap();
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(directrix),
        parameter_range: None,
        source_object: None,
    });
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                curve,
                interval,
                Vector3::new(0.25, -0.5, 3.0),
                Some(Point3::new(0.0, 0.0, 0.0)),
                reversed.then(reversed_form).flatten(),
            )
            .unwrap(),
        ),
        surface_interval.map(|[start, end]| {
            RecordBounds::try_new([Some(start), Some(end), None, None]).unwrap()
        }),
    ));
    (ir, surface)
}

/// The sweep fit of `surface` over `ranges`, and the point evaluations it made.
fn fit(ir: &CadIr, surface: &SurfaceId, ranges: [[f64; 2]; 2]) -> (NurbsSurface, usize) {
    let index = ModelIndex::new_model_only(ir);
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let evaluation = FitEvaluation {
        context: &context,
        work: WorkBudget::new(1 << 24),
        exact_curve_work: WorkBudget::new(0),
        strict_curve_work: WorkBudget::new(0),
        refusal: Cell::new(None),
        ahead: None,
    };
    let mut budget = FitBudget::new(MAX_SAMPLES, MAX_POLES);
    let mut evaluate = |u: f64, v: f64| {
        keep_refusal(
            &evaluation.refusal,
            evaluation
                .admission()
                .within_work_slice(&evaluation.work, |admission| {
                    model_surface_point_by_id(admission, &index, surface, u, v)
                }),
        )
        .map(crate::units::FinitePoint3::get)
    };
    let procedural = index
        .procedural_surface_for_surface(surface.as_str(), StandardIndex)
        .unwrap();
    let breaks =
        procedural_surface_breaks(EvaluationAdmission::Standard, &index, surface, ranges).unwrap();
    let fitted = LinearSweep::of(&index, procedural)
        .unwrap()
        .fit(
            ranges,
            &breaks[0],
            TOLERANCE,
            &evaluation,
            &mut budget,
            &mut evaluate,
        )
        .unwrap();
    (fitted, MAX_SAMPLES - budget.samples)
}

const TOLERANCE: f64 = 1.0e-6;

/// The largest distance between `fitted` and the model surface on a grid over `ranges`.
fn deviation(ir: &CadIr, surface: &SurfaceId, fitted: NurbsSurface, ranges: [[f64; 2]; 2]) -> f64 {
    let index = ModelIndex::new_model_only(ir);
    let fitted = SolvedSurfaceGeometry::Nurbs(fitted);
    let mut largest: f64 = 0.0;
    for i in 0..=32 {
        for j in 0..=4 {
            let u = ranges[0][0] + (ranges[0][1] - ranges[0][0]) * f64::from(i) / 32.0;
            let v = ranges[1][0] + (ranges[1][1] - ranges[1][0]) * f64::from(j) / 4.0;
            let exact =
                model_surface_point_by_id(EvaluationAdmission::Standard, &index, surface, u, v)
                    .unwrap();
            let point = crate::eval::decode::surface_point_solved(
                EvaluationAdmission::Standard,
                &fitted,
                u,
                v,
            )
            .unwrap();
            largest = largest.max(point.get().distance(exact.get()));
        }
    }
    largest
}

#[test]
fn an_extrusion_of_a_stored_spline_is_its_moved_directrix_of_degree_one_along_the_sweep() {
    let cases = [
        (Some([0.0, 2.0]), Some([10.0, 14.0]), false, [10.0, 14.0]),
        (Some([0.0, 2.0]), Some([10.0, 14.0]), false, [10.5, 13.25]),
        (
            Some([-2.0, 0.0]),
            Some([-1.75, -0.25]),
            true,
            [-1.75, -0.25],
        ),
        (Some([-2.0, 0.0]), None, true, [-1.5, 0.0]),
        // Under a revision form, bounds inside the interval leave the chart.
        (Some([-2.0, 0.0]), Some([-1.5, -0.5]), true, [-2.0, 0.0]),
        (None, Some([0.0, 2.0]), false, [0.0, 2.0]),
        (None, None, false, [0.25, 1.75]),
    ];
    for (interval, surface_interval, reversed, u_range) in cases {
        let (ir, surface) = extrusion(rational_directrix(), interval, surface_interval, reversed);
        let ranges = [u_range, [-1.0, 3.0]];
        let (fitted, samples) = fit(&ir, &surface, ranges);

        assert_eq!(samples, 3, "{interval:?} {surface_interval:?} {reversed}");
        assert_eq!((fitted.u_degree(), fitted.v_degree()), (2, 1));
        assert_eq!((fitted.u_count(), fitted.v_count()), (4, 2));
        assert!(fitted.weights().is_some());
        assert_eq!(fitted.v_knots().as_slice(), [-1.0, -1.0, 3.0, 3.0]);
        let deviation = deviation(&ir, &surface, fitted, ranges);
        assert!(
            deviation <= 1.0e-12,
            "{interval:?} {surface_interval:?} {reversed}: {deviation}"
        );
    }
}

#[test]
fn a_sweep_along_a_directrix_without_a_stored_spline_is_fitted_along_u_only() {
    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap(),
    );
    let (ir, surface) = extrusion(circle, None, None, false);
    let ranges = [[0.25, 2.5], [-1.0, 3.0]];
    let (fitted, samples) = fit(&ir, &surface, ranges);

    assert_eq!((fitted.u_degree(), fitted.v_degree()), (3, 1));
    assert_eq!(fitted.v_count(), 2);
    assert!(fitted.weights().is_none());
    assert!(samples < 3 * fitted.u_count(), "{samples}");
    assert!(deviation(&ir, &surface, fitted, ranges) <= TOLERANCE);
}
