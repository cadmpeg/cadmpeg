// SPDX-License-Identifier: Apache-2.0

use crate::document::CadIr;
use crate::geometry::{CurveGeometry, SolvedCurveGeometry};
use crate::math::{Point3, Vector3};
use crate::report::check::Finding;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

fn finds(
    ir: &CadIr,
    checker: impl Fn(&DecodeContext<'_>, &CadIr, &mut Vec<Finding>) -> Result<(), CodecError>,
    message: &str,
) {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut findings = Vec::new();
    checker(&ctx, ir, &mut findings).unwrap();
    assert!(!findings.is_empty());
    assert!(findings[0].message.starts_with(message), "{findings:?}");
}

#[test]
fn support_side_finding_is_reported() {
    let ir = super::mapped_surface_curve([3.0, 2.0]);
    finds(
        &ir,
        |ctx, ir, findings| {
            let index = crate::index::ModelIndex::new_model_only(ir);
            super::super::check_procedural_support_consistency(
                ctx,
                &index,
                &crate::eval::admission::ModelEvaluationPass::new(),
                findings,
            )
        },
        "procedural support side 0 misses",
    );
}

#[test]
fn surface_offset_distance_finding_is_reported() {
    let mut ir = super::mapped_surface_offset();
    ir.geometry.curves[1].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 2.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    finds(
        &ir,
        |ctx, ir, findings| {
            let index = crate::index::ModelIndex::new_model_only(ir);
            super::super::check_procedural_support_consistency(
                ctx,
                &index,
                &crate::eval::admission::ModelEvaluationPass::new(),
                findings,
            )
        },
        "surface-offset solved curve misses",
    );
}

#[test]
fn edge_endpoint_finding_is_reported() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let id = ir.geometry.edges[0].curve().unwrap().clone();
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == id)
        .unwrap()
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(20.0, 20.0, 20.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    finds(
        &ir,
        |ctx, ir, findings| {
            super::super::check_edge_endpoint_consistency(
                ctx,
                &crate::index::ModelIndex::new_model_only(ir),
                findings,
                None,
            )
        },
        "edge curve endpoints miss",
    );
}

#[test]
fn coedge_use_curve_finding_is_reported() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let mut curve = ir.geometry.curves[0].clone();
    curve.id = "test:model:curve#use".try_into().unwrap();
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(20.0, 20.0, 20.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    ir.geometry.coedges[0].use_curve = Some(crate::topology::CoedgeUseCurve {
        curve: curve.id.clone(),
        parameter_range: crate::topology::ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    ir.geometry.curves.push(curve);
    finds(
        &ir,
        |ctx, ir, findings| {
            super::super::check_edge_endpoint_consistency(
                ctx,
                &crate::index::ModelIndex::new_model_only(ir),
                findings,
                None,
            )
        },
        "coedge use-curve endpoints miss",
    );
}

#[test]
fn mapped_pcurve_finding_is_reported() {
    let mut ir = super::untrimmed_surface_curve();
    let crate::geometry::pcurve::PcurveGeometry::Circle(circle) = &ir.geometry.pcurves[0].geometry
    else {
        panic!("circle fixture");
    };
    ir.geometry.pcurves[0].geometry = crate::geometry::pcurve::PcurveGeometry::Circle(
        crate::geometry::pcurve::CirclePcurve::try_new(
            circle.center().get(),
            circle.x_axis().get(),
            circle.y_axis().get(),
            2.0,
        )
        .unwrap(),
    );
    finds(
        &ir,
        |ctx, ir, findings| {
            let index = crate::index::ModelIndex::new_model_only(ir);
            super::super::check_pcurve_surface_consistency(
                ctx,
                &index,
                &crate::eval::admission::ModelEvaluationPass::new(),
                findings,
                None,
            )
        },
        "pcurve mapped through the face surface misses",
    );
}

fn charted(with_supports: bool) -> CadIr {
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::{ProceduralCurve, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    let mut ir = CadIr::empty();
    let supports: [crate::ids::SurfaceId; 2] =
        ["test:model:surface#first", "test:model:surface#second"].map(|id| id.try_into().unwrap());
    if with_supports {
        for (id, normal) in supports
            .iter()
            .zip([Vector3::new(0.0, 0.0, 1.0), Vector3::new(0.0, -1.0, 0.0)])
        {
            ir.geometry.surfaces.push(Surface {
                id: id.clone(),
                source_object: None,
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    crate::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        normal,
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
            });
        }
    }
    let curve: crate::ids::CurveId = "test:model:curve#charted".try_into().unwrap();
    ir.geometry.curves.push(crate::geometry::Curve {
        parameter_range: None,
        id: curve.clone(),
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    });
    let pcurve = crate::geometry::pcurve::PcurveGeometry::Line(
        crate::geometry::pcurve::LinePcurve::try_new(
            crate::math::Point2::new(0.0, 0.0),
            crate::math::Point2::new(1.0, 0.0),
        )
        .unwrap(),
    );
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                "test:model:procedural#charted".try_into().unwrap(),
                ProceduralCurveDefinition::TolerantIntersection {
                    construction: crate::geometry::intersection_curves::TolerantIntersectionConstruction::try_new(
                        supports,
                        [Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                        0.01,
                    )
                    .unwrap(),
                    parameterization: Some(
                        crate::geometry::intersection_curves::TolerantIntersectionParameterization::try_new(
                            [pcurve.clone(), pcurve],
                            [0.0, 1.0],
                        )
                        .unwrap(),
                    ),
                    cache: None,
                },
            ),
        )
        .unwrap();
    ir
}

#[test]
fn charted_intersection_missing_evaluation_finding_is_reported() {
    finds(
        &charted(false),
        |ctx, ir, findings| {
            let index = crate::index::ModelIndex::new_model_only(ir);
            super::super::check_procedural_support_consistency(
                ctx,
                &index,
                &crate::eval::admission::ModelEvaluationPass::new(),
                findings,
            )
        },
        "charted tolerant intersection does not evaluate",
    );
}

#[test]
fn charted_intersection_witness_finding_is_reported() {
    finds(
        &charted(true),
        |ctx, ir, findings| {
            let index = crate::index::ModelIndex::new_model_only(ir);
            super::super::check_procedural_support_consistency(
                ctx,
                &index,
                &crate::eval::admission::ModelEvaluationPass::new(),
                findings,
            )
        },
        "charted tolerant intersection misses its endpoint witnesses",
    );
}

#[test]
fn procedural_cache_disagreements_are_warnings() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for ir in [
        super::mapped_surface_curve([3.0, 2.0]),
        charted(false),
        charted(true),
    ] {
        let index = crate::index::ModelIndex::new_model_only(&ir);
        let mut findings = Vec::new();
        super::super::check_procedural_support_consistency(
            &ctx,
            &index,
            &crate::eval::admission::ModelEvaluationPass::new(),
            &mut findings,
        )
        .unwrap();
        assert!(!findings.is_empty());
        assert!(
            findings
                .iter()
                .all(|finding| finding.severity == crate::report::Severity::Warning),
            "{findings:?}"
        );
    }
}

#[test]
fn cache_support_failures_return_side_indexes_with_the_validator_allowance() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (mapping, fit, expected) in [
        ([2.0, 3.0], None, Vec::new()),
        ([3.0, 2.0], None, vec![0]),
        ([3.0, 2.0], Some(2.0), Vec::new()),
    ] {
        let ir = super::mapped_surface_curve(mapping);
        let index = crate::index::ModelIndex::new_model_only(&ir);
        let crate::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
            family,
            ..
        } = ir.geometry.procedural_curves[0].definition()
        else {
            panic!("surface curve");
        };
        assert_eq!(
            super::super::cache_support_endpoint_failures(
                &ctx,
                &index,
                &ir.geometry.curves[0],
                family.context(),
                fit,
            )
            .unwrap(),
            expected
        );
    }
}
