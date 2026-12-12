// SPDX-License-Identifier: Apache-2.0

use crate::StepCodec;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::eval::{admission::EvaluationAdmission, decode, model_surface_point_by_id};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};
use std::io::Cursor;

#[test]
fn tolerant_pcurves_recover_and_parse_on_plane_cylinder_and_nurbs() {
    let surfaces = [
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        ),
        SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::new(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsPoleGrid::Polynomial {
                    rows: vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0)],
                    ],
                },
                true,
            )
            .unwrap(),
        ),
    ];
    for surface_geometry in surfaces {
        for mode in 0..3 {
            let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let coedge = ir
                .geometry
                .coedges
                .iter()
                .position(|c| c.edge == ir.geometry.edges[0].id)
                .unwrap();
            let lp = ir
                .geometry
                .loops
                .iter()
                .find(|lp| lp.id == ir.geometry.coedges[coedge].owner_loop)
                .unwrap();
            let face = ir
                .geometry
                .faces
                .iter()
                .find(|face| face.id == lp.face)
                .unwrap();
            let surface_id = face.surface.clone();
            ir.geometry
                .surfaces
                .iter_mut()
                .find(|s| s.id == surface_id)
                .unwrap()
                .geometry = SurfaceGeometry::Solved(surface_geometry.clone());
            let geometry = PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)).unwrap(),
            );
            let expected = {
                let index = ModelIndex::new_model_only(&ir);
                (0..=128)
                    .map(|i| {
                        let t = f64::from(i) / 128.0;
                        model_surface_point_by_id(
                            EvaluationAdmission::Standard,
                            &index,
                            &surface_id,
                            t,
                            t,
                        )
                        .unwrap()
                        .get()
                    })
                    .collect::<Vec<_>>()
            };
            let ends = ir.geometry.edges[0].ends.clone().unwrap();
            for (id, point) in [(&ends.start, expected[0]), (&ends.end, expected[128])] {
                let vertex = ir.geometry.vertices.iter().find(|v| v.id == *id).unwrap();
                ir.geometry
                    .points
                    .iter_mut()
                    .find(|p| p.id == vertex.point)
                    .unwrap()
                    .set_position(cadmpeg_ir::units::FinitePoint3::new(point).unwrap());
            }
            let id: cadmpeg_ir::ids::PcurveId = "test:tolerant:pcurve#0".try_into().unwrap();
            ir.geometry.pcurves.push(Pcurve {
                id: id.clone(),
                geometry,
                metadata: PcurveMetadata::default(),
            });
            ir.geometry.coedges[coedge].pcurves.push(PcurveUse {
                pcurve: id,
                isoparametric: None,
                parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
            });
            if mode == 0 {
                ir.geometry.edges[0].carrier = EdgeCarrier::Free;
            } else {
                let id = ir.geometry.edges[0].curve().unwrap().clone();
                ir.geometry
                    .curves
                    .iter_mut()
                    .find(|c| c.id == id)
                    .unwrap()
                    .geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedCurveGeometry::Unknown { record: None },
                );
            }
            if mode >= 2 {
                use cadmpeg_ir::geometry::intersection_curves::{
                    IntcurveSupportContext, IntcurveSupportSide,
                };
                use cadmpeg_ir::geometry::procedural_curves::{
                    ProceduralCurveDefinition, SupportPcurve,
                };
                use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
                let construction: cadmpeg_ir::ids::ProceduralCurveId =
                    "test:tolerant:construction#0".try_into().unwrap();
                let context = IntcurveSupportContext::without_discontinuities(
                    [
                        IntcurveSupportSide {
                            surface: Some(surface_id.clone()),
                            pcurve: Some(SupportPcurve::new(
                                ir.geometry.pcurves.last().unwrap().geometry.clone(),
                                Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
                            )),
                        },
                        IntcurveSupportSide {
                            surface: None,
                            pcurve: None,
                        },
                    ],
                    [0.0, 1.0],
                )
                .unwrap();
                ir.geometry
                    .procedural_curves
                    .push(cadmpeg_ir::geometry::ProceduralCurve::new(
                        construction.clone(),
                        ProceduralCurveDefinition::SurfaceCurve {
                            family: SurfaceCurveFamily::Parametric {
                                context,
                                tail: None,
                            },
                            fit_tolerance: Some(
                                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(0.1)
                                    .unwrap(),
                            ),
                        },
                    ));
                let id = ir.geometry.edges[0].curve().unwrap().clone();
                let cache = cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(
                    cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                            points: vec![
                                Point3::new(20.0, 20.0, 20.0),
                                Point3::new(21.0, 20.0, 20.0),
                            ],
                        },
                        false,
                    )
                    .unwrap(),
                );
                ir.geometry
                    .curves
                    .iter_mut()
                    .find(|c| c.id == id)
                    .unwrap()
                    .geometry = cadmpeg_ir::geometry::CurveGeometry::Procedural {
                    construction,
                    cache: (mode == 2).then_some(cache),
                };
            }
            let tolerance = 1.0e-5;
            ir.geometry.edges[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(tolerance);
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let context = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
            let mut refused = ir.clone();
            let end_point = refused
                .geometry
                .vertices
                .iter()
                .find(|vertex| vertex.id == ends.end)
                .unwrap()
                .point
                .clone();
            refused
                .geometry
                .points
                .iter_mut()
                .find(|point| point.id == end_point)
                .unwrap()
                .set_position(
                    cadmpeg_ir::units::FinitePoint3::new(Point3::new(100.0, 100.0, 100.0)).unwrap(),
                );
            let refusal =
                crate::writer::target::recover_tolerant_edges(&refused, &context).unwrap();
            assert_eq!(
                refusal.document.geometry.edges[0].carrier,
                refused.geometry.edges[0].carrier
            );
            let recovered = crate::writer::target::recover_tolerant_edges(&ir, &context).unwrap();
            if mode == 2 {
                assert_ne!(
                    recovered.document.geometry.edges[0].carrier,
                    ir.geometry.edges[0].carrier
                );
            }
            let edge = &recovered.document.geometry.edges[0];
            let curve = recovered
                .document
                .geometry
                .curves
                .iter()
                .find(|c| Some(&c.id) == edge.curve())
                .unwrap();
            let range = edge.param_range().unwrap().get();
            for (i, point) in expected.iter().enumerate() {
                let t =
                    range[0] + (range[1] - range[0]) * f64::from(u32::try_from(i).unwrap()) / 128.0;
                let actual = decode::curve_point(EvaluationAdmission::Standard, &curve.geometry, t)
                    .unwrap()
                    .get();
                assert!(actual.distance(*point) <= tolerance);
            }
            let plan = StepCodec::default()
                .plan(EncodeInput::new(&ir, None))
                .unwrap();
            let mut bytes = Vec::new();
            plan.write_to(&mut bytes).unwrap();
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(text.contains("PCURVE("));
            assert!(text.contains("SURFACE_CURVE("));
            StepCodec::default()
                .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
                .unwrap();
        }
    }
}
