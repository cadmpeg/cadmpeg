// SPDX-License-Identifier: Apache-2.0

use super::*;

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use cadmpeg_parasolid::xt::emitted::fit::FIT_TOLERANCE_MM;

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
fn approximation_losses_count_no_cache_within_the_linear_resolution() {
    let mut counts = ApproximationCounts::default();
    counts.record(chart(Some(LINEAR_RESOLUTION_MM)));
    counts.record(ApproximationEvent::SurfaceCurve(FIT_TOLERANCE_MM));
    counts.record(ApproximationEvent::Blend(FIT_TOLERANCE_MM));
    counts.record(ApproximationEvent::TiltedCircleLine(LINEAR_RESOLUTION_MM));
    counts.surface_curve(LINEAR_RESOLUTION_MM);
    counts.blend(LINEAR_RESOLUTION_MM);
    assert!(counts.take_notes().is_empty());
}

#[test]
fn approximation_losses_count_a_cache_coarser_than_the_linear_resolution() {
    let coarse = 2.0 * LINEAR_RESOLUTION_MM;
    let mut counts = ApproximationCounts::default();
    counts.record(chart(Some(coarse)));
    counts.record(ApproximationEvent::Blend(coarse));
    assert_eq!(
        counts
            .take_notes()
            .into_iter()
            .map(|note| note.message)
            .collect::<Vec<_>>(),
        [
            format!(
                "1 intersection chart curve(s) use approximate carriers; largest fit tolerance \
                 {coarse} mm."
            ),
            format!("1 fitted blend surface(s) use approximate carriers; largest fit tolerance {coarse} mm."),
        ]
    );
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

fn chart_line() -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        },
        false,
    )
    .unwrap()
}

fn test_curve() -> cadmpeg_ir::geometry::CurveGeometry {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart_line()))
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

/// The two plane supports at `z = 0` that a measured model carries, in the
/// order of the model's surface arena.
const PLANE_SUPPORTS: [&str; 2] = ["sldprt:brep:surf#1", "sldprt:brep:surf#2"];

/// A support surface that a measured model gains when a test needs one with no
/// solved carrier.
const UNSOLVED_SUPPORT: &str = "sldprt:brep:surf#unsolved";

/// A model with two plane supports at `z = 0` and one charted intersection
/// curve over the solved interval `[0, 1]`.
///
/// The curve's two support sides are `sides`, and its construction states the
/// fit tolerance `tolerance`, or none.
fn measured_model(
    chart: cadmpeg_ir::geometry::nurbs::NurbsCurve,
    sides: [(Option<SurfaceId>, Option<SupportPcurve>); 2],
    tolerance: Option<f64>,
) -> Topology {
    let mut model = Topology::default();
    for id in PLANE_SUPPORTS {
        model.surfaces.push(Surface {
            id: SurfaceId::mint(id).unwrap(),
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
    }
    let procedural_id = ProceduralCurveId::mint("sldprt:brep:proc#1").unwrap();
    let [first, second] = sides;
    model.procedural_curves.push(ProceduralCurve::new(
        procedural_id.clone(),
        ProceduralCurveDefinition::Intersection {
            context: IntcurveSupportContext::try_new(
                [
                    IntcurveSupportSide {
                        surface: first.0,
                        pcurve: first.1,
                    },
                    IntcurveSupportSide {
                        surface: second.0,
                        pcurve: second.1,
                    },
                ],
                [0.0, 1.0],
                [Vec::new(), Vec::new(), Vec::new()],
            )
            .unwrap(),
            asm: None,
            cache: tolerance.map(|tolerance| LegacyCache::try_new(tolerance).unwrap()),
        },
    ));
    model.curves.push(Curve {
        id: CurveId::mint("sldprt:brep:crv#1").unwrap(),
        source_object: None,
        geometry: CurveGeometry::Procedural {
            construction: procedural_id,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        },
        parameter_range: None,
    });
    model
}

/// The support lane `(t, offset)` on the plane support over the unit interval,
/// which spans the chord between the chart's two ends when the chart lies in
/// the plane.
fn chord_lane(offset: f64) -> SupportPcurve {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    let nurbs = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, offset), Point2::new(1.0, offset)],
        None,
        false,
    )
    .unwrap();
    SupportPcurve::new(PcurveGeometry::Nurbs { nurbs }, None)
}

/// A chart that is the constant point `(0.5, 0, 0)` at every parameter except
/// `1 / 32`, where its two weights cancel and the evaluation has no value.
fn cancelling_chart() -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, WeightedPole3};
    use cadmpeg_ir::scalar::NonZeroReal;
    let pole = Point3::new(0.5, 0.0, 0.0);
    NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Rational {
            points: vec![
                WeightedPole3 {
                    point: pole,
                    weight: NonZeroReal::new(1.0).unwrap(),
                },
                WeightedPole3 {
                    point: pole,
                    weight: NonZeroReal::new(-31.0).unwrap(),
                },
            ],
        },
        false,
    )
    .unwrap()
}

/// The support lane `(0.5, t)`, whose image leaves the chart point by `t` at
/// every parameter the chart evaluates.
fn rising_lane() -> SupportPcurve {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    let nurbs = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.5, 0.0), Point2::new(0.5, 1.0)],
        None,
        false,
    )
    .unwrap();
    SupportPcurve::new(PcurveGeometry::Nurbs { nurbs }, None)
}

/// A chart of one plane segment whose middle pole stands `height` above the
/// chord between its ends, with its parameter over `[0, 1]`.
///
/// The chart point at parameter `t` is `(t, 2·height·t·(1 − t), 0)`, so its
/// distance from the chord peaks at `height / 2` at `t = 0.5`.
fn domed_chart(height: f64) -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    NurbsCurve::new(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.5, height, 0.0),
                Point3::new(1.0, 0.0, 0.0),
            ],
        },
        false,
    )
    .unwrap()
}

/// The departure of a chart whose middle pole stands `0.5` above the chord
/// from a lane that spans that chord: the sampled maximum at parameter `0.5`.
const DOMED_DEPARTURE: f64 = 0.25;

/// The departure of the rising lane at its last interior sample.
fn rising_departure() -> f64 {
    f64::from(SIDE_PCURVE_STEPS - 1) / f64::from(SIDE_PCURVE_STEPS)
}

/// The note that states `count` departed support lanes, `above_stated` of them
/// above the fit tolerance their construction states and the rest above the
/// linear resolution alone, the largest of them `largest` mm from the
/// model-space curve.
fn departure_note(count: usize, above_stated: usize, largest: f64) -> String {
    let resolution_alone = count - above_stated;
    format!(
        "{count} intersection support pcurve(s) depart from the model-space curve between chart \
         parameters above the bound they carry: {above_stated} above the fit tolerance that \
         their construction states, {resolution_alone} above the {LINEAR_RESOLUTION_MM} mm linear \
         resolution alone; largest sampled departure {largest} mm; the support surfaces and lanes \
         are retained."
    )
}

/// The note that states `count` support lanes whose sampling is incomplete.
fn unresolved_note(count: usize) -> String {
    format!(
        "{count} intersection support pcurve(s) have unresolved samples; their complete departure \
         from the model-space curve is not measured."
    )
}

fn one_measured_side() -> [(Option<SurfaceId>, Option<SupportPcurve>); 2] {
    [
        (
            Some(SurfaceId::mint(PLANE_SUPPORTS[0]).unwrap()),
            Some(chord_lane(0.0)),
        ),
        (None, None),
    ]
}

fn measured_messages(model: &Topology) -> Vec<String> {
    messages_after(|counts| {
        counts.intersection_side_pcurves(model, None).unwrap();
    })
}

fn messages_after(record: impl FnOnce(&mut ApproximationCounts)) -> Vec<String> {
    let mut counts = ApproximationCounts::default();
    record(&mut counts);
    counts
        .take_notes()
        .into_iter()
        .map(|note| note.message)
        .collect()
}

#[test]
fn an_intersection_support_pcurve_measures_its_departure_from_the_chart() {
    let model = measured_model(
        chart_line(),
        [
            (
                Some(SurfaceId::mint(PLANE_SUPPORTS[0]).unwrap()),
                Some(chord_lane(0.5)),
            ),
            (None, None),
        ],
        Some(FIT_TOLERANCE_MM),
    );
    assert_eq!(measured_messages(&model), [departure_note(1, 0, 0.5)]);
}

#[test]
fn a_support_lane_inside_the_stated_tolerance_adds_no_departure() {
    let model = measured_model(
        domed_chart(0.5),
        one_measured_side(),
        Some(DOMED_DEPARTURE + 1.0e-6),
    );
    assert!(measured_messages(&model).is_empty());
}

#[test]
fn a_support_lane_above_the_stated_tolerance_states_the_departure_of_the_curved_chart() {
    let model = measured_model(
        domed_chart(0.5),
        one_measured_side(),
        Some(DOMED_DEPARTURE - 1.0e-6),
    );
    assert_eq!(
        measured_messages(&model),
        [departure_note(1, 1, DOMED_DEPARTURE)]
    );
}

#[test]
fn a_chart_without_a_stated_tolerance_states_the_departure_against_the_linear_resolution() {
    let model = measured_model(domed_chart(0.5), one_measured_side(), None);
    assert_eq!(
        measured_messages(&model),
        [departure_note(1, 0, DOMED_DEPARTURE)]
    );
}

#[test]
fn a_departure_under_the_linear_resolution_adds_no_note_without_a_stated_tolerance() {
    let model = measured_model(domed_chart(LINEAR_RESOLUTION_MM), one_measured_side(), None);
    assert!(measured_messages(&model).is_empty());
}

#[test]
fn a_refused_sample_keeps_the_departure_of_the_samples_that_evaluated() {
    let model = measured_model(
        cancelling_chart(),
        [
            (
                Some(SurfaceId::mint(PLANE_SUPPORTS[0]).unwrap()),
                Some(rising_lane()),
            ),
            (None, None),
        ],
        Some(FIT_TOLERANCE_MM),
    );
    assert_eq!(
        measured_messages(&model),
        [departure_note(1, 0, rising_departure()), unresolved_note(1)]
    );
}

#[test]
fn a_side_whose_support_surface_has_no_value_keeps_its_lane_unresolved() {
    let mut model = measured_model(
        chart_line(),
        [
            (
                Some(SurfaceId::mint(UNSOLVED_SUPPORT).unwrap()),
                Some(chord_lane(0.5)),
            ),
            (None, None),
        ],
        Some(FIT_TOLERANCE_MM),
    );
    model.surfaces.push(Surface {
        id: SurfaceId::mint(UNSOLVED_SUPPORT).unwrap(),
        geometry: SurfaceGeometry::Procedural {
            construction: ProceduralSurfaceId::mint("sldprt:brep:procsurf#1").unwrap(),
            cache: None,
        },
        source_object: None,
    });
    assert_eq!(measured_messages(&model), [unresolved_note(1)]);
}

#[test]
fn a_side_without_a_support_pcurve_adds_no_departure() {
    let model = measured_model(
        domed_chart(0.5),
        [
            (
                Some(SurfaceId::mint(PLANE_SUPPORTS[0]).unwrap()),
                Some(chord_lane(0.0)),
            ),
            (Some(SurfaceId::mint(PLANE_SUPPORTS[1]).unwrap()), None),
        ],
        Some(FIT_TOLERANCE_MM),
    );
    assert_eq!(
        measured_messages(&model),
        [departure_note(1, 0, DOMED_DEPARTURE)]
    );
}

#[test]
fn two_curve_records_of_one_construction_count_their_lane_once() {
    let mut model = measured_model(
        domed_chart(0.5),
        one_measured_side(),
        Some(DOMED_DEPARTURE - 1.0e-6),
    );
    let mut second = model.curves[0].clone();
    second.id = CurveId::mint("sldprt:brep:crv#2").unwrap();
    model.curves.push(second);
    assert_eq!(
        measured_messages(&model),
        [departure_note(1, 1, DOMED_DEPARTURE)]
    );
}

/// A chart of one line at `height` above the plane supports, over `[0, 1]`.
fn levelled_chart(height: f64) -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![Point3::new(0.0, 0.0, height), Point3::new(1.0, 0.0, height)],
        },
        false,
    )
    .unwrap()
}

/// One support surface and no support pcurve, so that only the sampled
/// support-surface distance of its curve is measured.
fn one_surface_side() -> [(Option<SurfaceId>, Option<SupportPcurve>); 2] {
    [
        (Some(SurfaceId::mint(PLANE_SUPPORTS[0]).unwrap()), None),
        (None, None),
    ]
}

/// The support-surface distances the model states.
fn support_messages(model: &Topology) -> Vec<String> {
    messages_after(|counts| {
        counts.intersection_supports(model, None).unwrap();
    })
}

/// The note that states `count` curves whose chart stands `largest` mm from a
/// support surface, `above_stated` of them above the fit tolerance their
/// construction states and the rest above the linear resolution alone.
fn support_note(count: usize, above_stated: usize, largest: f64) -> String {
    let resolution_alone = count - above_stated;
    format!(
        "{count} intersection chart curve(s) have sampled support projection distances above the \
         bound they carry: {above_stated} above the fit tolerance that their construction states, \
         {resolution_alone} above the {LINEAR_RESOLUTION_MM} mm linear resolution alone; largest \
         sampled deviation {largest} mm; the stored support surfaces are retained."
    )
}

/// The height of a chart above the plane supports that the tests measure.
const LEVELLED_HEIGHT: f64 = 0.25;

#[test]
fn a_support_surface_distance_inside_the_stated_tolerance_adds_no_note() {
    let model = measured_model(
        levelled_chart(LEVELLED_HEIGHT),
        one_surface_side(),
        Some(2.0 * LEVELLED_HEIGHT),
    );
    assert!(support_messages(&model).is_empty());
}

#[test]
fn a_support_surface_distance_over_a_stated_tolerance_states_it_as_the_bound() {
    let model = measured_model(
        levelled_chart(LEVELLED_HEIGHT),
        one_surface_side(),
        Some(LEVELLED_HEIGHT / 2.0),
    );
    assert_eq!(
        support_messages(&model),
        [support_note(1, 1, LEVELLED_HEIGHT)]
    );
}

#[test]
fn a_support_surface_distance_over_the_linear_resolution_states_the_deviation() {
    let model = measured_model(levelled_chart(LEVELLED_HEIGHT), one_surface_side(), None);
    assert_eq!(
        support_messages(&model),
        [support_note(1, 0, LEVELLED_HEIGHT)]
    );
}

#[test]
fn intersection_side_pcurves_match_across_serial_and_parallel_worker_counts() {
    let mut model = Topology::default();
    let surface_id = SurfaceId::mint(PLANE_SUPPORTS[0]).unwrap();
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
    for index in 0..24 {
        let proc_id = ProceduralCurveId::mint(format!("sldprt:brep:proc#{index}")).unwrap();
        let curve_id = CurveId::mint(format!("sldprt:brep:crv#{index}")).unwrap();
        let offset = if index % 3 == 0 {
            0.05 + 0.01 * f64::from(index)
        } else {
            0.0
        };
        let pcurve = if index % 5 == 0 {
            cancelling_chart()
        } else {
            domed_chart(0.5)
        };
        model.procedural_curves.push(ProceduralCurve::new(
            proc_id.clone(),
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::try_new(
                    [
                        IntcurveSupportSide {
                            surface: Some(surface_id.clone()),
                            pcurve: Some(chord_lane(offset)),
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
        model.curves.push(Curve {
            id: curve_id,
            source_object: None,
            geometry: CurveGeometry::Procedural {
                construction: proc_id,
                cache: Some(SolvedCurveGeometry::Nurbs(pcurve)),
            },
            parameter_range: None,
        });
    }
    let measure = |workers| {
        let solves = ReplaySolves::default();
        let mut counts = ApproximationCounts::default();
        counts
            .intersection_side_pcurves_with_workers(&model, Some(&solves), workers)
            .unwrap();
        counts
            .take_notes()
            .into_iter()
            .map(|note| (note.code, note.message))
            .collect::<Vec<_>>()
    };
    let serial = measure(1);
    assert!(!serial.is_empty());
    for workers in [2, 4, 8] {
        assert_eq!(measure(workers), serial, "workers={workers}");
    }
}
