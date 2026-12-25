// SPDX-License-Identifier: Apache-2.0

use crate::test_support::exchange::decode_source;
use crate::StepCodec;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::eval::{admission::EvaluationAdmission, decode, model_surface_point_by_id};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};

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
            decode_source(bytes);
        }
    }
}

#[test]
fn recover_tolerant_edges_hoisted_index_handles_mixed_restored_kept_and_sampled_fits() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::geometry::{CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{PcurveId, ProceduralCurveId};

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let tolerance = 1.0e-5;

    // Attach pcurves and set tolerance on edges 0 (Unknown), 1 (agrees -> restored), and 2 (disagrees -> kept).
    let setup_edge = |ir: &mut cadmpeg_ir::CadIr, edge_idx: usize, nth_coedge: usize, tag: &str| {
        let edge_id = ir.geometry.edges[edge_idx].id.clone();
        let coedge_idx = ir
            .geometry
            .coedges
            .iter()
            .enumerate()
            .filter(|(_, c)| c.edge == edge_id)
            .nth(nth_coedge)
            .unwrap()
            .0;
        let lp_face = ir
            .geometry
            .loops
            .iter()
            .find(|lp| lp.id == ir.geometry.coedges[coedge_idx].owner_loop)
            .unwrap()
            .face
            .clone();
        let surface_id = ir
            .geometry
            .faces
            .iter()
            .find(|face| face.id == lp_face)
            .unwrap()
            .surface
            .clone();
        let ends = ir.geometry.edges[edge_idx].ends.clone().unwrap();
        let start_pt = {
            let v = ir
                .geometry
                .vertices
                .iter()
                .find(|v| v.id == ends.start)
                .unwrap();
            ir.geometry
                .points
                .iter()
                .find(|p| p.id == v.point)
                .unwrap()
                .position()
                .get()
        };
        let end_pt = {
            let v = ir
                .geometry
                .vertices
                .iter()
                .find(|v| v.id == ends.end)
                .unwrap();
            ir.geometry
                .points
                .iter()
                .find(|p| p.id == v.point)
                .unwrap()
                .position()
                .get()
        };
        let surface = ir
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id == surface_id)
            .unwrap();
        let SolvedSurfaceGeometry::Plane(plane) = surface.geometry.solved().unwrap() else {
            panic!("unit_cube uses plane faces");
        };
        let project = |pt: Point3| {
            let orig = plane.origin().get();
            let delta = Vector3::new(pt.x - orig.x, pt.y - orig.y, pt.z - orig.z);
            let u_dir = *plane.frame().reference().as_raw();
            let n_dir = *plane.frame().axis().as_raw();
            let v_dir = Vector3::new(
                n_dir.y * u_dir.z - n_dir.z * u_dir.y,
                n_dir.z * u_dir.x - n_dir.x * u_dir.z,
                n_dir.x * u_dir.y - n_dir.y * u_dir.x,
            );
            Point2::new(delta.dot(u_dir), delta.dot(v_dir))
        };
        let uv0 = project(start_pt);
        let uv1 = project(end_pt);
        let range = ir.geometry.edges[edge_idx].param_range().unwrap().get();
        let span = range[1] - range[0];
        let dir = Point2::new((uv1.u - uv0.u) / span, (uv1.v - uv0.v) / span);
        let orig = Point2::new(uv0.u - range[0] * dir.u, uv0.v - range[0] * dir.v);
        let pcurve_geom = PcurveGeometry::Line(LinePcurve::try_new(orig, dir).unwrap());
        let pcurve_id = PcurveId::mint(format!("test:tolerant:pcurve#{tag}")).unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_id.clone(),
            geometry: pcurve_geom.clone(),
            metadata: PcurveMetadata::default(),
        });
        let dir_range =
            if ir.geometry.coedges[coedge_idx].sense == cadmpeg_ir::topology::Sense::Forward {
                [range[0], range[1]]
            } else {
                [range[1], range[0]]
            };
        ir.geometry.coedges[coedge_idx].pcurves.push(PcurveUse {
            pcurve: pcurve_id,
            isoparametric: None,
            parameter_range: Some(DirectedParameterRange::new(dir_range).unwrap()),
        });
        ir.geometry.edges[edge_idx].tolerance = cadmpeg_ir::scalar::PositiveLength::new(tolerance);
        (surface_id, pcurve_geom, start_pt, end_pt, range, dir_range)
    };

    let _ = setup_edge(&mut ir, 0, 0, "e0");
    let c0 = ir.geometry.edges[0].curve().unwrap().clone();
    ir.geometry
        .curves
        .iter_mut()
        .find(|c| c.id == c0)
        .unwrap()
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });

    // Edges 1 and 2 have a pcurve on both faces, so their agreement is sampled.
    let _ = setup_edge(&mut ir, 1, 1, "e1-other");
    let _ = setup_edge(&mut ir, 2, 1, "e2-other");
    let (surf1, pc1, s1, e1, r1, dr1) = setup_edge(&mut ir, 1, 0, "e1");
    let (surf2, pc2, s2, _e2, r2, dr2) = setup_edge(&mut ir, 2, 0, "e2");

    for (edge_idx, surf_id, pc_geom, cache_pts, range, dir_range, tag) in [
        (1_usize, surf1, pc1, [s1, e1], r1, dr1, "e1"),
        (
            2_usize,
            surf2,
            pc2,
            [
                Point3::new(s2.x + 10.0, s2.y + 10.0, s2.z + 10.0),
                Point3::new(s2.x + 11.0, s2.y + 10.0, s2.z + 10.0),
            ],
            r2,
            dr2,
            "e2",
        ),
    ] {
        let proc_id = ProceduralCurveId::mint(format!("test:tolerant:construction#{tag}")).unwrap();
        let context = IntcurveSupportContext::without_discontinuities(
            [
                IntcurveSupportSide {
                    surface: Some(surf_id),
                    pcurve: Some(SupportPcurve::new(
                        pc_geom,
                        Some(DirectedParameterRange::new(dir_range).unwrap()),
                    )),
                },
                IntcurveSupportSide {
                    surface: None,
                    pcurve: None,
                },
            ],
            range,
        )
        .unwrap();
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            proc_id.clone(),
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context,
                    tail: None,
                },
                fit_tolerance: Some(
                    cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(0.1).unwrap(),
                ),
            },
        ));
        let cid = ir.geometry.edges[edge_idx].curve().unwrap().clone();
        let cache = SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                vec![range[0], range[0], range[1], range[1]],
                NurbsPoles3::Polynomial {
                    points: cache_pts.to_vec(),
                },
                false,
            )
            .unwrap(),
        );
        ir.geometry
            .curves
            .iter_mut()
            .find(|c| c.id == cid)
            .unwrap()
            .geometry = CurveGeometry::Procedural {
            construction: proc_id,
            cache: Some(cache),
        };
    }

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let context = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let recovered = crate::writer::target::recover_tolerant_edges(&ir, &context).unwrap();

    assert!(recovered.recovered_edges.contains(&ir.geometry.edges[0].id));
    assert!(!recovered.recovered_edges.contains(&ir.geometry.edges[1].id));
    assert!(recovered.recovered_edges.contains(&ir.geometry.edges[2].id));
    assert_eq!(
        recovered.document.geometry.edges[1].carrier,
        ir.geometry.edges[1].carrier
    );
    assert_ne!(
        recovered.document.geometry.edges[2].carrier,
        ir.geometry.edges[2].carrier
    );
    // Edge 1 keeps its own curve, so no loss counts it.
    assert_eq!(
        recovered.sampled.agreements,
        [ir.geometry.edges[2].id.clone()]
    );

    // The curve recovered for edge 1 is no record of the document, so the
    // report does not name it.
    let plan = StepCodec::default()
        .plan(EncodeInput::new(&ir, None))
        .unwrap();
    let losses = &plan.report().losses;
    assert!(
        (losses.iter()).all(|loss| !loss.message.contains("cadmpeg:export:curve")),
        "{losses:#?}"
    );
}
