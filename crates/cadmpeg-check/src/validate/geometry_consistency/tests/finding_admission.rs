// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::check::Finding;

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
fn coedge_use_curve_finding_is_reported() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut curve = ir.geometry.curves[0].clone();
    curve.id = "test:model:curve#use".try_into().unwrap();
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(20.0, 20.0, 20.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    ir.geometry.coedges[0].use_curve = Some(cadmpeg_ir::topology::CoedgeUseCurve {
        curve: curve.id.clone(),
        parameter_range: cadmpeg_ir::topology::ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    ir.geometry.curves.push(curve);
    finds(
        &ir,
        |ctx, ir, findings| {
            super::super::check_edge_endpoint_consistency(
                ctx,
                &cadmpeg_ir::index::ModelIndex::new_model_only(ir),
                findings,
                None,
            )
        },
        "coedge use-curve endpoints miss",
    );
}

fn charted(with_supports: bool) -> CadIr {
    let mut ir = CadIr::empty();
    let supports: [cadmpeg_ir::ids::SurfaceId; 2] =
        ["test:model:surface#first", "test:model:surface#second"].map(|id| id.try_into().unwrap());
    if with_supports {
        ir.geometry.surfaces.extend([
            super::plane_surface(supports[0].clone(), Vector3::new(0.0, 0.0, 1.0)),
            super::plane_surface(supports[1].clone(), Vector3::new(0.0, -1.0, 0.0)),
        ]);
    }
    let pcurve = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            cadmpeg_ir::math::Point2::new(0.0, 0.0),
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
        )
        .unwrap(),
    );
    super::add_charted_intersection(
        &mut ir,
        cadmpeg_ir::geometry::intersection_curves::TolerantIntersectionConstruction::try_new(
            supports,
            [Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
            0.01,
        )
        .unwrap(),
        pcurve,
        [0.0, 1.0],
    );
    ir
}

#[test]
fn charted_intersection_missing_evaluation_finding_is_reported() {
    finds(
        &charted(false),
        super::support_checks,
        "charted tolerant intersection does not evaluate",
    );
}

#[test]
fn charted_intersection_witness_finding_is_reported() {
    finds(
        &charted(true),
        super::support_checks,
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
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let mut findings = Vec::new();
        super::super::check_procedural_support_consistency(
            &ctx,
            &index,
            &cadmpeg_ir::eval::admission::ModelEvaluationPass::new(),
            &mut findings,
        )
        .unwrap();
        assert!(!findings.is_empty());
        assert!(
            findings
                .iter()
                .all(|finding| finding.severity == cadmpeg_ir::report::Severity::Warning),
            "{findings:?}"
        );
    }
}
