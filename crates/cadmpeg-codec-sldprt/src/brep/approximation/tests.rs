// SPDX-License-Identifier: Apache-2.0

use super::*;

/// An intersection chart curve with the stored fit tolerance `tolerance`.
fn chart(tolerance: Option<f64>) -> ApproximationEvent {
    ApproximationEvent::Intersection(tolerance)
}

#[test]
fn approximation_losses_aggregate_counts_and_maxima_by_kind() {
    let mut counts = ApproximationCounts::default();
    for tolerance in [0.25, 0.5, 0.125] {
        counts.record(chart(Some(tolerance)));
        counts.surface_curve(tolerance);
        counts.blend(tolerance);
        counts.inverse_boundary(tolerance);
    }
    counts.record(chart(None));
    counts.record(chart(None));
    let notes = counts.take_notes();
    assert_eq!(notes.len(), 5);
    assert!(notes
        .iter()
        .all(|note| note.code == SldprtLossCode::GeometryCarrierApproximated.kind()));
    assert_eq!(notes.iter().map(|note| note.message.as_str()).collect::<Vec<_>>(), [
        "3 intersection chart curve(s) use approximate carriers; largest fit tolerance 0.5 mm.",
        "3 fitted surface-parameter curve(s) use approximate carriers; largest sampled fit tolerance 0.5 mm.",
        "3 fitted blend surface(s) use approximate carriers; largest fit tolerance 0.5 mm.",
        "3 inverse NURBS boundary cache(s) use approximate carriers; largest sampled maximum distance 0.5 mm.",
        "2 intersection chart curve(s) use approximate carriers with absent source tolerance; largest fit tolerance unavailable.",
    ]);
    assert!(counts.take_notes().is_empty());
}

#[test]
fn approximation_losses_keep_stream_counts_separate_and_exact_carriers_add_nothing() {
    let mut first = ApproximationCounts::default();
    assert!(first.take_notes().is_empty());
    first.record(chart(Some(0.125)));
    first.record(chart(Some(0.5)));
    let mut second = ApproximationCounts::default();
    second.record(chart(Some(0.25)));
    assert_eq!(
        first.take_notes()[0].message,
        "2 intersection chart curve(s) use approximate carriers; largest fit tolerance 0.5 mm."
    );
    assert_eq!(
        second.take_notes()[0].message,
        "1 intersection chart curve(s) use approximate carriers; largest fit tolerance 0.25 mm."
    );
}

#[test]
fn approximation_losses_keep_null_charts_out_of_the_largest_tolerance() {
    let mut counts = ApproximationCounts::default();
    counts.record(chart(Some(0.25)));
    counts.record(chart(None));
    let notes = counts.take_notes();
    assert_eq!(notes.iter().map(|note| note.message.as_str()).collect::<Vec<_>>(), [
        "1 intersection chart curve(s) use approximate carriers; largest fit tolerance 0.25 mm.",
        "1 intersection chart curve(s) use approximate carriers with absent source tolerance; largest fit tolerance unavailable.",
    ]);
}

#[test]
fn approximation_losses_count_no_zero_error_chart() {
    let mut counts = ApproximationCounts::default();
    counts.record(chart(Some(0.0)));
    assert!(counts.take_notes().is_empty());
}

#[test]
fn a_chart_seam_crossing_charges_the_seam_crossing_assumption() {
    let mut counts = ApproximationCounts::default();
    counts.record(ApproximationEvent::ChartSeamCrossing);
    counts.record(ApproximationEvent::ChartSeamCrossing);
    let notes = counts.take_notes();
    let [note] = notes.as_slice() else {
        panic!("one note");
    };
    assert_eq!(
        note.code,
        SldprtLossCode::GeometryChartSeamCrossingAssumed.kind()
    );
    assert!(
        note.message
            .starts_with("2 bounded intersection curve(s) state a parameter"),
        "{}",
        note.message
    );
}

use cadmpeg_ir::math::Point3;

fn test_curve() -> cadmpeg_ir::geometry::CurveGeometry {
    use cadmpeg_ir::geometry::{nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry};
    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                points: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            },
            false,
        )
        .unwrap(),
    ))
}

#[test]
fn chart_support_projection_measures_deviation_without_moving_the_surface() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.01),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let original = plane.clone();
    let curve = test_curve();
    let measured = support_deviation(&curve, &plane).unwrap();
    assert!(measured.complete);
    assert!((measured.maximum - 0.01).abs() < 1.0e-9);
    assert_eq!(plane, original);
}

#[test]
fn rational_patch_support_projection_measures_normal_offset() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let poles = (0..4)
        .map(|u| {
            (0..3)
                .map(|v| Point3::new(f64::from(u) / 3.0, f64::from(v) / 2.0, 0.01))
                .collect()
        })
        .collect();
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::new(
            NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsPoleGrid::from_lanes(poles, Some(vec![vec![1.0; 3]; 4])).unwrap(),
            false,
        )
        .unwrap(),
    ));
    let curve = test_curve();
    let measured = support_deviation(&curve, &surface).unwrap();
    assert!(measured.complete);
    assert!((measured.maximum - 0.01).abs() < 1.0e-9);
}

#[test]
fn boundary_pcurves_report_fit_tolerance_beyond_chart_and_linear_resolution() {
    use cadmpeg_ir::document::Topology;
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::legacy_cache::{FitTolerance, LegacyCache};
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, PcurveId, ProceduralCurveId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, PcurveUse, Sense};
    use cadmpeg_parasolid::xt::emitted::fit::FIT_TOLERANCE_MM;

    let mut model = Topology::default();
    let p_id = ProceduralCurveId::mint("sldprt:brep:proc#1").unwrap();
    let c_id = CurveId::mint("sldprt:brep:crv#1").unwrap();
    let e_id = EdgeId::mint("sldprt:brep:edge#1").unwrap();
    let l_id = LoopId::mint("sldprt:brep:loop#1").unwrap();
    let ce_id = CoedgeId::mint("sldprt:brep:coedge#1").unwrap();
    let pc_exceeds = PcurveId::mint("sldprt:brep:pcurve#intersection-pcurve-completed:1").unwrap();
    let pc_covered = PcurveId::mint("sldprt:brep:pcurve#intersection-pcurve-completed:2").unwrap();
    let pc_cylinder = PcurveId::mint("sldprt:brep:pcurve#cylinder:3").unwrap();

    model.procedural_curves.push(ProceduralCurve::new(
        p_id.clone(),
        ProceduralCurveDefinition::Intersection {
            context: IntcurveSupportContext::try_new(
                [
                    IntcurveSupportSide {
                        surface: None,
                        pcurve: None,
                    },
                    IntcurveSupportSide {
                        surface: None,
                        pcurve: None,
                    },
                ],
                [0.0, 1.0],
                [Vec::new(), Vec::new(), Vec::new()],
            )
            .unwrap(),
            asm: None,
            cache: Some(LegacyCache::try_new(FIT_TOLERANCE_MM).unwrap()),
        },
    ));
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = test_curve() else {
        panic!("test curve");
    };
    model.curves.push(Curve {
        id: c_id.clone(),
        source_object: None,
        geometry: CurveGeometry::Procedural {
            construction: p_id,
            cache: Some(SolvedCurveGeometry::Nurbs(nurbs)),
        },
        parameter_range: None,
    });
    model.edges.push(Edge {
        id: e_id.clone(),
        carrier: EdgeCarrier::new(Some(c_id), None).unwrap(),
        ends: None,
        tolerance: None,
    });
    let line = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    model.pcurves.push(Pcurve {
        id: pc_exceeds.clone(),
        geometry: line.clone(),
        metadata: PcurveMetadata::general(None, None, Some(FitTolerance::try_new(0.05).unwrap())),
    });
    model.pcurves.push(Pcurve {
        id: pc_covered.clone(),
        geometry: line.clone(),
        metadata: PcurveMetadata::general(
            None,
            None,
            Some(FitTolerance::try_new(FIT_TOLERANCE_MM).unwrap()),
        ),
    });
    model.pcurves.push(Pcurve {
        id: pc_cylinder.clone(),
        geometry: line,
        metadata: PcurveMetadata::general(None, None, Some(FitTolerance::try_new(0.25).unwrap())),
    });
    model.coedges.push(Coedge {
        id: ce_id.clone(),
        owner_loop: l_id,
        edge: e_id,
        radial_next: ce_id,
        sense: Sense::Forward,
        pcurves: vec![
            PcurveUse {
                pcurve: pc_exceeds,
                isoparametric: None,
                parameter_range: None,
            },
            PcurveUse {
                pcurve: pc_covered,
                isoparametric: None,
                parameter_range: None,
            },
            PcurveUse {
                pcurve: pc_cylinder,
                isoparametric: None,
                parameter_range: None,
            },
        ],
        use_curve: None,
    });

    let mut counts = ApproximationCounts::default();
    counts.boundary_pcurves(&model);
    let notes = counts.take_notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code,
        SldprtLossCode::GeometryCarrierApproximated.kind()
    );
    assert_eq!(
        notes[0].message,
        "1 boundary pcurve(s) use approximate carriers; largest fit tolerance 0.05 mm."
    );
}

#[test]
fn an_intersection_support_pcurve_measures_its_departure_from_the_chart() {
    use cadmpeg_ir::document::Topology;
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
        SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, SurfaceId};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_parasolid::xt::emitted::fit::FIT_TOLERANCE_MM;

    let mut model = Topology::default();
    let surface_id = SurfaceId::mint("sldprt:brep:surf#1").unwrap();
    let procedural_id = ProceduralCurveId::mint("sldprt:brep:proc#1").unwrap();
    let curve_id = CurveId::mint("sldprt:brep:crv#1").unwrap();
    model.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    let lane = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.5), Point2::new(1.0, 0.5)],
        None,
        false,
    )
    .unwrap();
    model.procedural_curves.push(ProceduralCurve::new(
        procedural_id.clone(),
        ProceduralCurveDefinition::Intersection {
            context: IntcurveSupportContext::try_new(
                [
                    IntcurveSupportSide {
                        surface: Some(surface_id),
                        pcurve: Some(SupportPcurve::new(
                            PcurveGeometry::Nurbs { nurbs: lane },
                            None,
                        )),
                    },
                    IntcurveSupportSide {
                        surface: None,
                        pcurve: None,
                    },
                ],
                [0.0, 1.0],
                [Vec::new(), Vec::new(), Vec::new()],
            )
            .unwrap(),
            asm: None,
            cache: Some(LegacyCache::try_new(FIT_TOLERANCE_MM).unwrap()),
        },
    ));
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = test_curve() else {
        panic!("test curve");
    };
    model.curves.push(Curve {
        id: curve_id,
        source_object: None,
        geometry: CurveGeometry::Procedural {
            construction: procedural_id,
            cache: Some(SolvedCurveGeometry::Nurbs(nurbs)),
        },
        parameter_range: None,
    });

    let mut counts = ApproximationCounts::default();
    counts.intersection_side_pcurves(&model).unwrap();
    let notes = counts.take_notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code,
        SldprtLossCode::GeometryCarrierApproximated.kind()
    );
    assert_eq!(
        notes[0].message,
        "1 intersection support pcurve(s) depart from the model-space curve between chart \
         parameters by more than the stated fit tolerance; largest sampled departure 0.5 mm; the \
         stored support surfaces and lanes are retained."
    );
}
