// SPDX-License-Identifier: Apache-2.0

use super::{check_replaced_agreements_on, ReplacedAgreementCheck, TolerantEdges};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};
use std::collections::HashSet;

#[test]
fn check_replaced_agreements_parallel_matches_serial() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let edge_ids: Vec<_> = ir
        .geometry
        .edges
        .iter()
        .take(4)
        .map(|e| e.id.clone())
        .collect();
    let pcurve_geom = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    let pcurve_id: cadmpeg_ir::ids::PcurveId = "test:par:pcurve#0".try_into().unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: pcurve_geom,
        metadata: PcurveMetadata::default(),
    });
    for (edge_idx, edge_id) in edge_ids.iter().enumerate() {
        ir.geometry.edges[edge_idx].tolerance = cadmpeg_ir::scalar::PositiveLength::new(1e-5);
        if let Some(coedge) = ir.geometry.coedges.iter_mut().find(|c| c.edge == *edge_id) {
            coedge.pcurves.push(PcurveUse {
                parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
                ..PcurveUse::new(pcurve_id.clone())
            });
        }
    }
    let prep = TolerantEdges::of(&ir);
    let pairs: Vec<(usize, usize)> = (0..4).map(|i| (i, i)).collect();
    let run = |workers: usize| {
        let mut doc = ir.clone();
        let mut rec: HashSet<_> = edge_ids.iter().cloned().collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let check = ReplacedAgreementCheck {
            ir: &ir,
            prep: &prep,
            replaced_pairs: &pairs,
            sampled_fits: &[],
            context: &ctx,
        };
        check_replaced_agreements_on(&check, &mut doc, &mut rec, workers).unwrap();
        let mut out: Vec<_> = rec.into_iter().collect();
        out.sort();
        (out, doc.geometry.edges)
    };
    assert_eq!(run(1), run(4));
}

#[test]
fn check_replaced_agreements_accepts_reversed_and_nonuniform_equal_curves() {
    for (case, reversed, offset, expect_replaced) in [
        ("nonuniform_equal", false, 0.0, false),
        ("reversed_equal", true, 0.0, false),
        ("bowed_same_endpoints", false, 0.01, true),
    ] {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let edge_id = ir.geometry.edges[0].id.clone();
        let curve_id = ir.geometry.edges[0].curve().unwrap().clone();
        let (p0, p1) = {
            let edge = &ir.geometry.edges[0];
            let range = edge.param_range().unwrap().get();
            let solved = ir
                .geometry
                .curves
                .iter()
                .find(|c| c.id == curve_id)
                .unwrap()
                .geometry
                .solved()
                .unwrap();
            let a = cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(&ctx),
                solved,
                range[0],
            )
            .unwrap()
            .get();
            let b = cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(&ctx),
                solved,
                range[1],
            )
            .unwrap()
            .get();
            (a, b)
        };
        let mut doc = ir.clone();
        let new_poles = if reversed {
            vec![p1, p0]
        } else {
            let mid = Point3::new(
                p0.x + 0.1 * (p1.x - p0.x),
                p0.y + 0.1 * (p1.y - p0.y) + offset,
                p0.z + 0.1 * (p1.z - p0.z) + offset,
            );
            vec![p0, mid, p1]
        };
        let new_nurbs = if reversed {
            NurbsCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                NurbsPoles3::Polynomial { points: new_poles },
                false,
            )
            .unwrap()
        } else {
            NurbsCurve::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                NurbsPoles3::Polynomial { points: new_poles },
                false,
            )
            .unwrap()
        };
        let new_curve_id: cadmpeg_ir::ids::CurveId = "test:reparam:curve#0".try_into().unwrap();
        doc.geometry.curves.push(cadmpeg_ir::geometry::Curve::new(
            new_curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(new_nurbs)),
        ));
        doc.geometry.edges[0].carrier =
            EdgeCarrier::new(Some(new_curve_id), Some([0.0, 1.0])).unwrap();

        ir.geometry.edges[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(1e-5);
        let construction: cadmpeg_ir::ids::ProceduralCurveId =
            "test:reparam:construction#0".try_into().unwrap();
        ir.geometry
            .procedural_curves
            .push(cadmpeg_ir::geometry::ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context: IntcurveSupportContext::without_discontinuities(
                            [IntcurveSupportSide::new(), IntcurveSupportSide::new()],
                            [0.0, 1.0],
                        )
                        .unwrap(),
                        tail: None,
                    },
                    fit_tolerance: Some(
                        cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(0.1).unwrap(),
                    ),
                },
            ));
        let old_solved = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == curve_id)
            .unwrap()
            .geometry
            .solved()
            .unwrap()
            .clone();
        ir.geometry
            .curves
            .iter_mut()
            .find(|c| c.id == curve_id)
            .unwrap()
            .geometry = CurveGeometry::Procedural {
            construction,
            cache: Some(old_solved),
        };
        let prep = TolerantEdges::of(&ir);
        let pairs = [(0, 0)];
        let mut rec = HashSet::from([edge_id.clone()]);
        let check = ReplacedAgreementCheck {
            ir: &ir,
            prep: &prep,
            replaced_pairs: &pairs,
            sampled_fits: &[],
            context: &ctx,
        };
        check_replaced_agreements_on(&check, &mut doc, &mut rec, 1).unwrap();
        assert_eq!(
            rec.contains(&edge_id),
            expect_replaced,
            "case {case}: expected replaced={expect_replaced}"
        );
    }
}
