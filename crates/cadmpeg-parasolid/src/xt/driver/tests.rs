// SPDX-License-Identifier: Apache-2.0
//! Host-contract tests of the shared XT decode driver.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};
use cadmpeg_ir::math::{Point2, Point3};

use super::{XtLossFacts, XtStats};
use crate::xt::carrier::intersection::chart_samples::ChartSamples;

fn surface_curve_fixture() -> (
    cadmpeg_ir::CadIr,
    crate::xt::graph::StreamView<'static>,
    BTreeMap<u32, cadmpeg_ir::ids::PcurveId>,
) {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{FinitePoint2, NonzeroPoint2};

    let pcurve_id = cadmpeg_ir::ids::PcurveId::mint("xt:s0:pcurve#544").expect("a pcurve id");
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Line(LinePcurve::new(
            FinitePoint2::new(Point2::new(0.25, 0.5)).expect("a finite origin"),
            NonzeroPoint2::U_AXIS,
        )),
        metadata: PcurveMetadata::default(),
    });
    let state = serde_json::from_str(
        r#"{"surface_xmt":226,"pcurve_xmt":544,"original_curve_xmt":1,"tolerance_to_original":0.0}"#,
    )
    .expect("a surface-curve state");
    let view = crate::xt::graph::StreamView {
        source: &[],
        primary: None,
        graph: std::rc::Rc::new(crate::xt::topology::Graph::default()),
        offset_surfaces: Vec::new(),
        blend_surfaces: Vec::new(),
        swept_surfaces: Vec::new(),
        spun_surfaces: Vec::new(),
        trimmed_curves: Vec::new(),
        surface_curves: vec![crate::xt::topology::SurfaceCurve {
            xmt: 538,
            state,
            pos: 0,
        }],
        intersections: crate::xt::carrier::intersection::CurveScan::default(),
    };
    (ir, view, BTreeMap::from([(544, pcurve_id)]))
}

#[derive(Default)]
struct BindingMaps {
    surfaces: BTreeMap<u32, cadmpeg_ir::ids::SurfaceId>,
    curves: BTreeMap<u32, cadmpeg_ir::ids::CurveId>,
    pcurves: BTreeMap<u32, cadmpeg_ir::ids::PcurveId>,
    supports: BTreeMap<u32, cadmpeg_ir::ids::SurfaceId>,
    trim_ranges: BTreeMap<u32, [f64; 2]>,
    normalized: BTreeSet<cadmpeg_ir::ids::PcurveId>,
    invalid: BTreeSet<cadmpeg_ir::ids::PcurveId>,
}

impl BindingMaps {
    fn bind(
        &mut self,
        ir: &mut cadmpeg_ir::CadIr,
        view: &crate::xt::graph::StreamView<'_>,
        pass: super::SupportPass,
    ) {
        super::bind_trims_and_surface_curves(
            ir,
            view,
            &mut super::CarrierBindings {
                surfaces: &self.surfaces,
                curves: &mut self.curves,
                pcurves: &mut self.pcurves,
                pcurve_supports: &mut self.supports,
                trim_ranges: &mut self.trim_ranges,
                normalized_pcurves: &mut self.normalized,
                invalid_pcurves: &mut self.invalid,
            },
            pass,
        );
    }
}

#[test]
fn a_surface_curve_waits_for_a_support_that_a_later_pass_resolves() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    let (mut ir, view, pcurves) = surface_curve_fixture();
    let mut maps = BindingMaps {
        pcurves,
        ..BindingMaps::default()
    };
    maps.bind(&mut ir, &view, super::SupportPass::Defer);
    assert!(
        !maps.pcurves.contains_key(&538),
        "the support has no carrier yet"
    );
    assert!(maps.invalid.is_empty(), "a deferred pcurve stays valid");

    let surface_id = cadmpeg_ir::ids::SurfaceId::mint("xt:s0:surface#226").expect("a surface id");
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("a unit-axis plane"),
        )),
    ));
    maps.surfaces.insert(226, surface_id.clone());
    maps.bind(&mut ir, &view, super::SupportPass::Final);
    assert_eq!(maps.pcurves.get(&538), maps.pcurves.get(&544));
    assert_eq!(maps.supports.get(&538), Some(&surface_id));
    let PcurveGeometry::Line(line) = &ir.geometry.pcurves[0].geometry else {
        panic!("the pcurve stays a line");
    };
    assert_eq!(
        line.origin().as_raw(),
        &cadmpeg_ir::math::Point2::new(250.0, 500.0),
        "planar parameters convert from metres"
    );
}

#[test]
fn a_surface_curve_whose_support_never_resolves_drops_its_pcurve() {
    let (mut ir, view, pcurves) = surface_curve_fixture();
    let mut maps = BindingMaps {
        pcurves,
        ..BindingMaps::default()
    };
    maps.bind(&mut ir, &view, super::SupportPass::Final);
    assert!(!maps.pcurves.contains_key(&544));
    assert_eq!(maps.invalid.len(), 1);
}

#[test]
fn a_trim_before_its_surface_curve_binds_while_other_curves_lose_their_pcurves() {
    use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};

    let (mut ir, mut view, mut pcurves) = surface_curve_fixture();
    let pcurve = ir.geometry.pcurves[0].clone();
    for (curve, named) in [(539, 545), (540, 546)] {
        let id =
            cadmpeg_ir::ids::PcurveId::mint(format!("xt:s0:pcurve#{named}")).expect("a pcurve id");
        ir.geometry
            .pcurves
            .push(cadmpeg_ir::geometry::pcurve::Pcurve {
                id: id.clone(),
                ..pcurve.clone()
            });
        pcurves.insert(named, id);
        let state = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "surface_xmt": 900, "pcurve_xmt": named, "tolerance_to_original": 0.0,
            "original_curve_xmt": 1,
        }))
        .expect("a surface-curve state");
        view.surface_curves.push(crate::xt::topology::SurfaceCurve {
            xmt: curve,
            state,
            pos: 0,
        });
    }
    view.trimmed_curves.push(crate::xt::topology::TrimmedCurve {
        xmt: 537,
        state: cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "basis_xmt": 538, "points": [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], "parameters": [0.0, 1.0],
        }))
        .expect("a trim state"),
        pos: 0,
    });
    let surface = cadmpeg_ir::ids::SurfaceId::mint("xt:s0:surface#226").expect("a surface id");
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(cadmpeg_test_support::model::xy_plane()),
    ));
    let mut maps = BindingMaps {
        pcurves,
        surfaces: BTreeMap::from([(226, surface.clone())]),
        ..BindingMaps::default()
    };
    maps.bind(&mut ir, &view, super::SupportPass::Final);
    assert_eq!(maps.invalid.len(), 2);
    assert_eq!(maps.pcurves.get(&537), maps.pcurves.get(&538));
    assert_eq!(maps.supports.get(&537), Some(&surface));
    assert!(maps.trim_ranges.contains_key(&537));
}

#[test]
fn a_trim_that_an_earlier_pass_bound_releases_a_pcurve_that_becomes_invalid() {
    let (mut ir, mut view, pcurves) = surface_curve_fixture();
    view.trimmed_curves.push(crate::xt::topology::TrimmedCurve {
        xmt: 537,
        state: cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "basis_xmt": 544, "points": [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], "parameters": [0.0, 1.0],
        }))
        .expect("a trim state"),
        pos: 0,
    });
    let mut maps = BindingMaps {
        pcurves,
        ..BindingMaps::default()
    };
    maps.bind(&mut ir, &view, super::SupportPass::Defer);
    assert_eq!(maps.pcurves.get(&537), maps.pcurves.get(&544));
    assert!(maps.trim_ranges.contains_key(&537));
    maps.bind(&mut ir, &view, super::SupportPass::Final);
    assert_eq!(maps.invalid.len(), 1);
    assert!(maps.pcurves.is_empty());
    assert!(maps.trim_ranges.is_empty());
}

#[test]
fn a_record_comes_after_the_records_that_it_names_and_a_cycle_comes_last() {
    let records = [(10_u32, 11), (11, 12), (20, 21), (21, 20), (12, 1)];
    let order = super::referenced_first(records.iter().map(|&(xmt, _)| xmt), |index| {
        [Some(records[index].1)]
    });
    assert_eq!(order, [4, 1, 0, 2, 3]);
}

#[test]
fn a_late_procedural_support_other_than_a_linear_sweep_drops_its_pcurve() {
    use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};
    let (mut ir, view, pcurves) = surface_curve_fixture();
    let mut maps = BindingMaps {
        pcurves,
        ..BindingMaps::default()
    };
    maps.bind(&mut ir, &view, super::SupportPass::Defer);
    let surface_id = cadmpeg_ir::ids::SurfaceId::mint("xt:s0:surface#226").expect("a surface id");
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Procedural {
            construction: cadmpeg_ir::ids::ProceduralSurfaceId::mint("xt:s0:offset#226")
                .expect("a construction id"),
            cache: None,
        },
    ));
    maps.surfaces.insert(226, surface_id);
    maps.bind(&mut ir, &view, super::SupportPass::Final);
    assert!(!maps.pcurves.contains_key(&538));
    assert_eq!(maps.invalid.len(), 1);
}

#[test]
fn a_late_spun_support_binds_its_pcurve_as_the_angle_then_the_profile_parameter() {
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, Curve, CurveGeometry, ProceduralSurface,
        SolvedCurveGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    let (mut ir, view, pcurves) = surface_curve_fixture();
    let mut maps = BindingMaps {
        pcurves,
        ..BindingMaps::default()
    };
    maps.bind(&mut ir, &view, super::SupportPass::Defer);
    let profile = cadmpeg_ir::ids::CurveId::mint("xt:s0:curve#227").expect("a curve id");
    ir.geometry.curves.push(Curve::new(
        profile.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    ));
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("xt:s0:spun#226").expect("a construction id");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                profile,
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("a unit axis"),
        ),
        None,
    ));
    let surface_id = cadmpeg_ir::ids::SurfaceId::mint("xt:s0:surface#226").expect("a surface id");
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
    ));
    maps.surfaces.insert(226, surface_id.clone());
    maps.bind(&mut ir, &view, super::SupportPass::Final);
    assert_eq!(maps.pcurves.get(&538), maps.pcurves.get(&544));
    assert_eq!(maps.supports.get(&538), Some(&surface_id));
    assert!(maps.invalid.is_empty());
    let PcurveGeometry::Line(line) = &ir.geometry.pcurves[0].geometry else {
        panic!("the pcurve stays a line");
    };
    assert_eq!(line.origin().as_raw(), &Point2::new(0.5, 0.25));
    assert_eq!(line.direction().as_raw(), &Point2::new(0.0, 1.0));
}

fn blend_boundary_fixture(boundary: u16) -> Vec<u8> {
    use crate::test_support::sequence::{sequence_of, F};

    sequence_of(&[(
        59,
        3,
        vec![
            F::I(0),
            F::P(1),
            F::P(1),
            F::P(1),
            F::P(1),
            F::P(1),
            F::C(b'+'),
            F::S(boundary),
            F::P(4),
        ],
    )])
    .0
}

#[test]
fn blend_boundaries_extract_both_exact_rational_cache_rows() {
    use crate::test_support::with_decode_context;
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;

    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![2.0, 2.0, 3.0, 5.0, 5.0], true),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::from_lanes(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 2.0)],
                vec![Point3::new(3.0, 0.0, 0.0), Point3::new(3.0, 1.0, 2.0)],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 2.0)],
            ],
            Some(vec![vec![1.0, 2.0], vec![3.0, 4.0], vec![1.0, 2.0]]),
        )
        .unwrap(),
        false,
    )
    .unwrap();
    for boundary in [0, 1] {
        let bytes = blend_boundary_fixture(boundary);
        let primary = crate::records::PrimaryRecords::read(&bytes)
            .unwrap()
            .unwrap();
        let bound = primary.nodes().find(|n| n.kind() == 59).unwrap();
        assert_eq!(bound.pointer("blend"), Some(4));
        let geometry = SurfaceGeometry::Procedural {
            construction: cadmpeg_ir::ids::ProceduralSurfaceId::mint("xt:s0:blend#4").unwrap(),
            cache: Some(SolvedSurfaceGeometry::Nurbs(surface.clone())),
        };
        let boundary_index = bound.short("boundary").unwrap();
        let curve = super::blend_boundary_curve(&geometry, boundary_index).unwrap();
        assert_eq!(curve.degree(), 1);
        assert_eq!(curve.knots().as_slice(), &[2.0, 2.0, 3.0, 5.0, 5.0]);
        assert!(curve.periodic());
        let v = usize::from(boundary);
        assert_eq!(
            curve.control_points(),
            vec![
                surface.pole(0, v).unwrap(),
                surface.pole(1, v).unwrap(),
                surface.pole(2, v).unwrap(),
            ]
        );
        assert_eq!(
            curve.weights().unwrap(),
            vec![
                surface.weight(0, v).unwrap(),
                surface.weight(1, v).unwrap(),
                surface.weight(2, v).unwrap(),
            ]
        );
        assert!(super::blend_boundary_curve(&geometry, 2).is_none());
        let mut owner_only = blend_boundary_decode(geometry.clone(), boundary);
        with_decode_context(|ctx| super::complete_blend_boundaries(ctx, &mut owner_only)).unwrap();
        assert!(owner_only.ir.geometry.curves.is_empty());
        assert_eq!(owner_only.stats.counts.nurbs_curves, 0);
        let mut carrier_only = blend_boundary_decode(geometry.clone(), boundary);
        add_blend_boundary_consumer(&mut carrier_only);
        carrier_only.ir.geometry.edges.clear();
        carrier_only.ir.geometry.curves.remove(0);
        let original = carrier_only.ir.geometry.curves.clone();
        with_decode_context(|ctx| super::complete_blend_boundaries(ctx, &mut carrier_only))
            .unwrap();
        assert_eq!(carrier_only.ir.geometry.curves, original);
        assert_eq!(carrier_only.stats.counts.nurbs_curves, 0);
        let mut decoded = blend_boundary_decode(geometry, boundary);
        add_blend_boundary_consumer(&mut decoded);
        with_decode_context(|ctx| super::complete_blend_boundaries(ctx, &mut decoded)).unwrap();
        assert_eq!(decoded.ir.geometry.curves.len(), 2);
        assert_eq!(
            decoded.ir.geometry.curves[1].geometry.solved(),
            Some(&cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(curve))
        );
        assert_eq!(decoded.stats.counts.nurbs_curves, 1);
        let report = cadmpeg_check::validate::validate_neutral(&decoded.ir).unwrap();
        assert!(!report.findings.iter().any(|finding| {
            finding.rule.as_str() == "carriers_parameterization.orphan-carrier"
                && matches!(
                    finding.entity.as_deref(),
                    Some("xt:s0:curve#unknown-3" | "xt:s0:consumer#1")
                )
        }));
    }
}

fn blend_boundary_decode(
    geometry: cadmpeg_ir::geometry::SurfaceGeometry,
    boundary: u16,
) -> super::XtDecode {
    use cadmpeg_ir::geometry::Surface;
    use cadmpeg_ir::ids::{CurveId, SurfaceId, UnknownId};

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let surface = SurfaceId::mint("xt:s0:surface#4").unwrap();
    ir.geometry
        .surfaces
        .push(Surface::new(surface.clone(), geometry));
    super::XtDecode {
        ir,
        annotations: cadmpeg_ir::Annotations::default(),
        unknowns: Vec::new(),
        remainder: Vec::new(),
        projection_issues: Vec::new(),
        losses: XtLossFacts::default(),
        stats: XtStats::default(),
        given_up: Vec::new(),
        parts: None,
        chart_edges: BTreeMap::new(),
        bounded_charts: BTreeMap::new(),
        completed_rail_orders: crate::xt::carrier::blend::CompletedRailOrders::default(),
        blend_boundaries: super::BlendBoundaries(vec![super::PendingBlendBoundary {
            surface: Some(surface),
            curve: CurveId::mint("xt:s0:curve#unknown-3").unwrap(),
            boundary: Some(boundary),
            source: cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!(
                "test:boundary"
            )),
            offset: 0,
            retained_stream: UnknownId::mint("xt:s0:stream#0").unwrap(),
        }]),
    }
}

fn add_blend_boundary_consumer(decoded: &mut super::XtDecode) {
    use cadmpeg_ir::geometry::{CompositeCurveSegment, CompositeCurveTransition, Curve};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let consumer = CurveId::mint("xt:s0:consumer#1").unwrap();
    decoded.ir.geometry.edges.push(Edge::new(
        EdgeId::mint("xt:s0:edge#1").unwrap(),
        EdgeCarrier::unbounded(Some(consumer.clone())),
    ));
    decoded.ir.geometry.curves.push(Curve::new(
        CurveId::mint("xt:s0:curve#unknown-3").unwrap(),
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    ));
    decoded.ir.geometry.curves.insert(
        0,
        Curve::new(
            consumer,
            CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments: vec![CompositeCurveSegment {
                    curve: CurveId::mint("xt:s0:curve#unknown-3").unwrap(),
                    same_sense: true,
                    transition: CompositeCurveTransition::Discontinuous,
                }]
                .try_into()
                .unwrap(),
                self_intersect: None,
            }),
        ),
    );
}

#[test]
fn spun_profile_bounds_are_local_to_the_surface() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut ir = cadmpeg_ir::CadIr::empty();
    let profile = CurveId::mint("test:model:curve#profile").unwrap();
    let bounded = CurveId::mint("test:model:curve#bounded").unwrap();
    ir.geometry.curves.push(Curve::new(
        profile.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        )),
    ));
    let range = [0.0, std::f64::consts::PI];
    super::bound_spun_profile(&mut ir, &profile, Some(&bounded), range).unwrap();
    assert_eq!(ir.geometry.curves[1].id, bounded);
    assert_eq!(ir.geometry.curves[0].parameter_range, None);
    assert_eq!(
        ir.geometry.curves[1].parameter_range.unwrap().endpoints(),
        range
    );
    assert_eq!(
        ir.geometry.curves[0].geometry,
        ir.geometry.curves[1].geometry
    );
    let reverse_bounds = CurveId::mint("test:model:curve#reverse-bounds").unwrap();
    super::bound_spun_profile(
        &mut ir,
        &profile,
        Some(&reverse_bounds),
        [range[1], range[0]],
    )
    .unwrap();
    assert_eq!(
        ir.geometry.curves[2].parameter_range.unwrap().endpoints(),
        range
    );
    assert_eq!(
        ir.geometry.curves[0].geometry,
        ir.geometry.curves[2].geometry
    );
    super::bound_spun_profile(&mut ir, &profile, None, range).unwrap();
    assert_eq!(ir.geometry.curves.len(), 3);
    assert_eq!(
        ir.geometry.curves[0].parameter_range.unwrap().endpoints(),
        range
    );
}

/// A straight chart of three points with the accumulated chords `0, 1, 3` as
/// parameters, a support pcurve on its first side and its pending rows.
fn chart_with_lane() -> (Curve, ProceduralCurve, ChartSamples) {
    let knots = cadmpeg_ir::geometry::nurbs::linear_knots([0.0, 1.0, 3.0]);
    let points = [0.0, 1.0, 3.0].map(|x| Point3::new(1000.0 * x, 0.0, 0.0));
    let chart =
        NurbsCurve::from_lanes(1, knots.clone(), points.to_vec(), None, false).expect("a polyline");
    let lane = PcurveNurbs::new(
        1,
        knots,
        PcurveNurbsPoles::Polynomial {
            points: vec![Point2::new(0.0, 0.0); 3],
        },
        false,
    )
    .expect("a lane");
    let side = |pcurve: Option<SupportPcurve>| IntcurveSupportSide {
        pcurve,
        ..IntcurveSupportSide::new()
    };
    let context = IntcurveSupportContext::without_discontinuities(
        [
            side(Some(SupportPcurve {
                geometry: PcurveGeometry::Nurbs { nurbs: lane },
                parameter_range: None,
            })),
            side(None),
        ],
        [0.0, 3.0],
    )
    .expect("a context");
    let construction = ProceduralCurveId::mint("test:chart:construction#1").expect("an identity");
    (
        Curve::new(
            CurveId::mint("test:chart:curve#1").expect("an identity"),
            CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: Some(SolvedCurveGeometry::Nurbs(chart)),
            },
        ),
        ProceduralCurve::new(
            construction,
            ProceduralCurveDefinition::Intersection {
                context,
                asm: None,
                cache: None,
            },
        ),
        ChartSamples::from_test_values(points.to_vec(), vec![0.0, 1.0, 3.0]).expect("samples"),
    )
}

/// The curve, its support pcurve, its interval and its pending rows take the
/// same parameters, or none of them does.
#[test]
fn all_that_reads_a_chart_takes_its_native_parameters() {
    let (mut curve, mut construction, mut samples) = chart_with_lane();
    let before = (curve.clone(), construction.clone(), samples.clone());
    let mut restate = |parameters: &[f64]| {
        let stated = super::restate_chart(
            Some(&mut curve),
            Some(&mut construction),
            Some(&mut samples),
            parameters,
        );
        (stated, curve.clone(), construction.clone(), samples.clone())
    };
    let (stated, curve, construction, samples) = restate(&[0.0, 1.0, 2.0, 3.0]);
    assert!(stated.is_none());
    assert_eq!((curve, construction, samples), before);

    let native = [0.0, 1.0, 2.5];
    let knots = cadmpeg_ir::geometry::nurbs::linear_knots(native.iter().copied());
    let (stated, curve, mut construction, samples) = restate(&native);
    assert!(stated.is_some());
    let Some(SolvedCurveGeometry::Nurbs(chart)) = curve.geometry.solved() else {
        panic!("a spline");
    };
    assert_eq!(chart.knots().as_slice(), knots);
    let context = construction.intersection_context_mut().expect("a context");
    let Some(PcurveGeometry::Nurbs { nurbs }) = context.sides()[0]
        .pcurve
        .as_ref()
        .map(|lane| &lane.geometry)
    else {
        panic!("a support lane");
    };
    assert_eq!(nurbs.knots().as_slice(), knots);
    assert_eq!(context.parameter_range().endpoints(), [0.0, 2.5]);
    assert_eq!(samples.parameters(), native);
}

/// The charts share one work limit, so those whose parameters a trimmed curve
/// or a blend spine reads take of it first. A chart of two points takes none.
#[test]
fn the_charts_that_something_reads_are_searched_first() {
    let chart = |name: &str, points: i32| super::StreamPointChart {
        curve: CurveId::mint(format!("test:chart:curve#{name}")).expect("an identity"),
        construction: ProceduralCurveId::mint(format!("test:chart:construction#{name}"))
            .expect("an identity"),
        supports: [None, None],
        chart: super::PointChart::new(
            (0..points)
                .map(|x| Point3::new(f64::from(x), 0.0, 0.0))
                .map(|point| cadmpeg_ir::scalar::FinitePoint3::new(point).expect("a point"))
                .collect(),
            0.0,
            1.0,
        ),
    };
    let charts = vec![
        chart("unread", 3),
        chart("line", 2),
        chart("trimmed", 3),
        chart("other", 4),
        chart("spine", 3),
    ];
    let read = BTreeSet::from([charts[2].curve.clone(), charts[4].curve.clone()]);
    let searched = super::in_search_order(charts, &read);
    let names = searched.iter().map(|chart| chart.curve.as_str());
    let names = names.map(|name| name.rsplit('#').next().expect("a name"));
    assert_eq!(
        names.collect::<Vec<_>>(),
        ["trimmed", "spine", "unread", "other"]
    );
}

/// A trimmed curve states native parameters. A turned chart that keeps its
/// chords as parameters does not hold them, so the curve is cut at its points.
#[test]
fn a_trimmed_curve_on_a_turned_chart_with_chord_parameters_is_its_own_curve() {
    use cadmpeg_ir::geometry::legacy_cache::LegacyCache;

    let corners = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 10.0],
        [0.0, 10.0],
        [0.0, 0.0],
    ]
    .map(|[x, y]| Point3::new(x, y, 0.0));
    let knots = vec![0.0, 0.0, 0.01, 0.02, 0.03, 0.04, 0.04];
    let chart = NurbsCurve::from_lanes(1, knots, corners.to_vec(), None, false).expect("a chart");
    let basis = CurveId::mint("xt:s0:curve#7").expect("a curve id");
    let construction = ProceduralCurveId::mint("xt:s0:intersection#7").expect("a construction id");
    let state = serde_json::from_str(
        r#"{"basis_xmt":7,"points":[[5.0,0.0,0.0],[10.0,5.0,0.0]],"parameters":[0.00502,0.01502]}"#,
    )
    .expect("a trim state");
    let (_, mut view, _) = surface_curve_fixture();
    view.trimmed_curves = vec![crate::xt::topology::TrimmedCurve {
        xmt: 8,
        state,
        pos: 0,
    }];
    let bounded = |turned: BTreeSet<CurveId>| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.geometry.curves.push(Curve::new(
            basis.clone(),
            CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: Some(SolvedCurveGeometry::Nurbs(chart.clone())),
            },
        ));
        let side = || IntcurveSupportSide::new();
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            construction.clone(),
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::without_discontinuities(
                    [side(), side()],
                    [0.0, 0.04],
                )
                .expect("a context"),
                asm: None,
                cache: Some(LegacyCache::try_new(0.1).expect("a fit tolerance")),
            },
        ));
        let mut curves = BTreeMap::from([(7, basis.clone()), (8, basis.clone())]);
        super::bound_chart_trims(
            &mut ir,
            &view,
            &mut curves,
            &mut BTreeMap::new(),
            &turned,
            |xmt| Ok(CurveId::mint(format!("xt:s0:curve#{xmt}")).expect("a curve id")),
        )
        .expect("a bounded chart")
        .len()
    };
    assert_eq!(bounded(BTreeSet::new()), 0);
    assert_eq!(bounded(BTreeSet::from([basis.clone()])), 1);
}

#[test]
fn torus_parameter_frame_reversed_separates_support_uv_validation_memo_key() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector, OrthonormalFrame3};
    use cadmpeg_ir::scalar::{NonZeroLength, PositiveLength};

    use super::super::carrier::geometry_work::GeometryWorkBudget;
    use super::super::carrier::intersection::{IntersectionCurve, SupportUvLane};
    use super::super::carrier::support_uv::{
        validate_serialized_support_uv_with_index, SerializedSupportUvFit,
    };
    use crate::xmt::NonNullXmt;

    let torus_surface = |parameter_frame_reversed: bool| {
        SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            OrthonormalFrame3::new(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0))
                .unwrap(),
            PositiveLength::new(10.0).unwrap(),
            NonZeroLength::from(PositiveLength::new(2.0).unwrap()),
            parameter_frame_reversed,
        ))
    };

    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let support_id = SurfaceId::mint("test:suv_torus:s#2").unwrap();
    let surfaces_by_xmt = BTreeMap::from([(2_u32, support_id.clone())]);
    let points = vec![
        Point3::new(12.0, 0.0, 0.0),
        Point3::new(12.0 * 0.25_f64.cos(), 12.0 * 0.25_f64.sin(), 0.0),
        Point3::new(12.0 * 0.5_f64.cos(), 12.0 * 0.5_f64.sin(), 0.0),
    ];
    let lane = SupportUvLane::from_checked(
        vec![
            FiniteVector::new([0.0, 0.0]).unwrap(),
            FiniteVector::new([0.25, 0.0]).unwrap(),
            FiniteVector::new([0.5, 0.0]).unwrap(),
        ],
        3,
    )
    .unwrap();
    let charted = IntersectionCurve {
        references: [None; 6],
        xmt: 10,
        primary_support: NonNullXmt::try_from(2).unwrap(),
        secondary_support: None,
        pos: 0,
        samples: ChartSamples::from_test_values(points.clone(), vec![0.0, 0.25, 0.5]).unwrap(),
        point_chart: None,
        fit_tolerance: Some(FitTolerance::try_new(1.0e-3).unwrap()),
        support_uv: [Some(lane), None],
        ext_support_uv: [None, None],
        terminator_extended: [false, false],
        limit_absent: false,
        rows_after_chart: false,
        base_scale_assumed: false,
    };
    let build_ir = |reversed: bool| {
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface::new(
            support_id.clone(),
            SurfaceGeometry::Solved(torus_surface(reversed)),
        ));
        ir
    };
    let pos_ir = build_ir(false);
    let neg_ir = build_ir(true);
    let pos_index = ModelIndex::new_model_only(&pos_ir);
    let neg_index = ModelIndex::new_model_only(&neg_ir);

    let key_pos = super::support_uv_validation_memo_key(
        &pos_index,
        &surfaces_by_xmt,
        &charted,
        1.0e-3,
        pos_ir.tolerances.linear.get(),
    )
    .expect("pos key");
    let key_neg = super::support_uv_validation_memo_key(
        &neg_index,
        &surfaces_by_xmt,
        &charted,
        1.0e-3,
        neg_ir.tolerances.linear.get(),
    )
    .expect("neg key");
    assert_ne!(
        key_pos, key_neg,
        "support_uv_validation_memo_key must distinguish positive and reversed-frame tori"
    );

    let validate = |index: &ModelIndex<'_>| {
        let budget = GeometryWorkBudget::from_context(&ctx, 1024);
        validate_serialized_support_uv_with_index(
            index,
            &SerializedSupportUvFit {
                surfaces_by_xmt: &surfaces_by_xmt,
                supports: [Some(charted.primary_support), None],
                points: &points,
                fit_tolerance: 1.0e-3,
                lanes: &charted.support_uv,
            },
            &budget,
        )
        .unwrap()
    };
    assert!(
        validate(&pos_index)[0].is_some(),
        "positive torus validates serialized UV lane"
    );
    assert!(
        validate(&neg_index)[0].is_none(),
        "reversed-frame torus rejects serialized UV lane"
    );
}

#[test]
fn store_intersection_support_uv_defers_publication_until_commit_fork() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, WorkBudget};
    use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::scalar::FiniteVector;
    use cadmpeg_ir::SourceMeta;

    struct TestHooks {
        solves: ReplaySolves,
        admitted: u64,
    }

    impl XtHostHooks for TestHooks {
        fn source_meta(
            &mut self,
            _parsed: &super::super::graph::ParsedStreams<'_>,
        ) -> Result<SourceMeta, cadmpeg_core::CodecError> {
            Err(cadmpeg_core::CodecError::malformed(
                "the test hooks have no source metadata",
            ))
        }

        fn admitted_entities(&mut self) -> (&mut u64, &'static str) {
            (&mut self.admitted, "test entities")
        }

        fn extract_native(
            &mut self,
            _ctx: &DecodeContext<'_>,
            _parsed: &mut super::super::graph::ParsedStreams<'_>,
        ) -> Result<(), cadmpeg_core::CodecError> {
            Ok(())
        }

        fn apply_body_selection(
            &mut self,
            _ir: &mut CadIr,
        ) -> Result<(), cadmpeg_core::CodecError> {
            Ok(())
        }

        fn attach_native(
            &mut self,
            _ctx: &DecodeContext<'_>,
            _ir: &mut CadIr,
            _annotations: &mut AnnotationBuilder,
            _unknowns: &mut Vec<cadmpeg_ir::native::unknown::UnknownRecord>,
        ) -> Result<(), cadmpeg_core::CodecError> {
            Ok(())
        }

        fn retain_stream_data(
            &mut self,
            _ctx: &DecodeContext<'_>,
            _stream_index: usize,
            _stream: &XtStream<'_>,
            _unknown: &mut cadmpeg_ir::native::unknown::UnknownRecord,
        ) -> Result<(), cadmpeg_core::CodecError> {
            Ok(())
        }

        fn fit_workers(
            &self,
            requested: usize,
        ) -> Option<cadmpeg_core::parallelism::WorkerLease<'_>> {
            Some(self.solves.fit_workers(requested))
        }

        fn replay_solves(&self) -> Option<&ReplaySolves> {
            Some(&self.solves)
        }
    }

    use super::super::carrier::geometry_work::GeometryWorkBudget;
    use super::super::carrier::intersection::{CurveScan, IntersectionCurve, SupportUvLane};
    use super::super::carrier::support_uv::{
        validate_serialized_support_uv_with_index, SerializedSupportUvFit,
    };
    use super::super::emitted::replay_solves::ReplaySolves;
    use super::super::graph::StreamView;
    use super::super::identity::{
        ParasolidAnnotationProfile, ParasolidIdentityProfile, XtIdScope, XtProfiles,
    };
    use super::super::issue::GeometryWorkLimits;
    use super::super::layout_profile::ParasolidFixedLayout;
    use super::super::policy::ParasolidProjectionPolicy;
    use super::super::topology::{CompositeCurve, Graph};
    use super::super::{XtKind, XtOrigin, XtStream};
    use super::{
        scan_intersections, support_uv_validation_memo_key, BlendBoundaries, CompletionLedger,
        DecodeBudgets, DecodeState, PendingParts, StreamCarriers, StreamPass, XtCarrierCensus,
        XtHost, XtHostHooks, XtProjectionHost,
    };
    use crate::xmt::NonNullXmt;

    let plane_chart = |xmt: u32, y_offset: f64| -> (CompositeCurve, IntersectionCurve) {
        let points = vec![
            Point3::new(0.0, y_offset, 0.0),
            Point3::new(1.0, y_offset, 0.0),
            Point3::new(2.0, y_offset, 0.0),
        ];
        let samples = ChartSamples::from_test_values(points, vec![0.0, 1.0, 2.0]).unwrap();
        let lane = SupportUvLane::from_checked(
            vec![
                FiniteVector::new([0.0, y_offset]).unwrap(),
                FiniteVector::new([1.0, y_offset]).unwrap(),
                FiniteVector::new([2.0, y_offset]).unwrap(),
            ],
            3,
        )
        .unwrap();
        let composite = CompositeCurve {
            xmt,
            header_references: [None; 5],
            sense: false,
            references: [None; 6],
            pos: 0,
            end: 0,
        };
        let curve = IntersectionCurve {
            references: [None; 6],
            xmt,
            primary_support: NonNullXmt::try_from(2).unwrap(),
            secondary_support: None,
            pos: 0,
            samples,
            point_chart: None,
            fit_tolerance: Some(FitTolerance::try_new(1.0e-3).unwrap()),
            support_uv: [Some(lane), None],
            ext_support_uv: [None, None],
            terminator_extended: [false, false],
            limit_absent: false,
            rows_after_chart: false,
            base_scale_assumed: false,
        };
        (composite, curve)
    };

    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);

    let mut ir = CadIr::empty();
    let plane_id = SurfaceId::mint("test:suv_batch:plane#2").unwrap();
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 20.0, 20.0], false);
    let corner = |x, y| Point3::new(x, y, 0.0);
    let nurbs = NurbsSurface::new(
        axis(),
        axis(),
        NurbsPoleGrid::Polynomial {
            rows: vec![
                vec![corner(0.0, 0.0), corner(0.0, 20.0)],
                vec![corner(20.0, 0.0), corner(20.0, 20.0)],
            ],
        },
        false,
    )
    .unwrap();
    ir.geometry.surfaces.push(Surface::new(
        plane_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
    ));
    let surfaces_by_xmt = BTreeMap::from([(2_u32, plane_id)]);

    let mut composites = Vec::new();
    let mut curves = Vec::new();
    for i in 0..18_u32 {
        let (comp, curve) = plane_chart(100 + i, f64::from(i));
        composites.push(comp);
        curves.push(curve);
    }

    let single_work = {
        let index = ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(&ctx, 10_000);
        let points = curves[0].samples.points();
        let _ = validate_serialized_support_uv_with_index(
            &index,
            &SerializedSupportUvFit {
                surfaces_by_xmt: &surfaces_by_xmt,
                supports: [Some(curves[0].primary_support), None],
                points: &points,
                fit_tolerance: 1.0e-3,
                lanes: &curves[0].support_uv,
            },
            &budget,
        )
        .unwrap();
        budget.consumed()
    };
    assert!(single_work > 0);
    // Enough for exactly 2 constructions; forks 2..17 succeed inside eval_one
    // and then fail commit_fork / charge_by.
    let tight_total = 2 * single_work + single_work / 2;

    let solves = ReplaySolves::default();
    let mut hooks = TestHooks {
        solves: solves.clone(),
        admitted: 0,
    };
    let identity = ParasolidIdentityProfile::new("test");
    let annotation = ParasolidAnnotationProfile;
    let profiles = XtProfiles::new(&identity, &annotation);
    let projection = ParasolidProjectionPolicy::new(profiles);
    let container_stream = StreamHandle::new(cadmpeg_ir::stream_name!("test:container"));
    let layout = ParasolidFixedLayout;
    let host = XtHost {
        profiles,
        stream_base: 0,
        container_stream: container_stream.clone(),
        codec_format: cadmpeg_ir::design::names::CodecId::new("test").unwrap(),
        part_codec: "test",
        profile: &layout,
        hooks: &mut hooks,
    };
    let projection_host = XtProjectionHost {
        profiles,
        projection: &projection,
        container_stream,
        chart_edge_tolerance: false,
        ring_partners: super::RingPartners::Optional,
        unpaired_fin_link: super::super::topology::UnpairedFinLink::Refused,
        dummy_fin_end: super::super::topology::DummyFinEnd::Unread,
        derive_intersection_lanes: true,
        stored_ownership: false,
        chain_cut_loops: crate::xt::project::ChainCutLoops::Drop,
    };
    let stream = XtStream {
        bytes: &[],
        origin: XtOrigin {
            carrier: crate::Carrier::new("test:xt".to_owned()),
            offset: 0,
            compressed: false,
        },
        kind: XtKind::Partition,
        schema: None,
        mesh_file: None,
    };
    let view = StreamView {
        source: &[],
        primary: None,
        graph: std::rc::Rc::new(Graph::default()),
        offset_surfaces: Vec::new(),
        blend_surfaces: Vec::new(),
        swept_surfaces: Vec::new(),
        spun_surfaces: Vec::new(),
        trimmed_curves: Vec::new(),
        surface_curves: Vec::new(),
        intersections: CurveScan {
            source_constructions: composites.clone(),
            curves: curves.clone(),
            constructions: composites,
            rejected: crate::xt::carrier::intersection::RejectionCounts::default(),
            uncharted: Vec::new(),
            duplicates: Vec::new(),
            unread: Vec::new(),
        },
    };
    let pass = StreamPass {
        host: &host,
        projection: &projection,
        projection_host: &projection_host,
        container_scope: &XtIdScope::new("test", "c").unwrap(),
        si: 0,
        ordinal: 0,
        scope: XtIdScope::new("test", "s0").unwrap(),
        stream: &stream,
        view: &view,
        source_stream: StreamHandle::new(cadmpeg_ir::stream_name!("test:xt")),
    };
    let carriers = StreamCarriers {
        surfaces_by_xmt: surfaces_by_xmt.clone(),
        ..StreamCarriers::default()
    };
    let mut state = DecodeState {
        ir: ir.clone(),
        annotations: AnnotationBuilder::new(),
        unknowns: Vec::new(),
        stream_unknowns: Vec::new(),
        counts: XtCarrierCensus::default(),
        native_facts: Vec::new(),
        projection_issues: Vec::new(),
        given_up: Vec::new(),
        parts: PendingParts::new("test"),
        stored_resolutions: BTreeMap::new(),
        stream_tolerances: BTreeMap::new(),
        derived_bodies: Vec::new(),
        completion_streams: Vec::new(),
        model_endpoint_witnesses: BTreeMap::new(),
        support_uv_lane_geometry_exhausted: false,
        chart_edges: BTreeMap::new(),
        bounded_trims: Vec::new(),
        completed_rail_orders: crate::xt::carrier::blend::CompletedRailOrders::default(),
        blend_boundaries: BlendBoundaries::default(),
        record_provenance: false,
    };
    let budgets = DecodeBudgets {
        transfer_limit: 0,
        support_uv_limit: 0,
        geometry_limits: GeometryWorkLimits::default(),
        exact_transfer_budget: WorkBudget::new(0),
        transfer_budget: WorkBudget::new(0),
        support_uv_validation_budget: WorkBudget::new(0),
        support_budget: WorkBudget::new(0),
        coupled_support_budget: WorkBudget::new(0),
        adaptive_geometry_budget: GeometryWorkBudget::from_context(&ctx, 0),
        point_chart_geometry_budget: GeometryWorkBudget::from_context(&ctx, 0),
        completion_geometry_budget: GeometryWorkBudget::from_context(&ctx, 0),
        attachment_geometry_budget: GeometryWorkBudget::from_context(&ctx, 0),
        fin_pcurve_check_budget: GeometryWorkBudget::from_context(&ctx, 0),
        support_uv_geometry_budget: GeometryWorkBudget::from_context(&ctx, 0),
        coupled_support_uv_geometry_budget: GeometryWorkBudget::from_context(&ctx, 0),
        serialized_support_uv_geometry_budget: GeometryWorkBudget::from_context(&ctx, tight_total),
        completion_ledger: CompletionLedger::default(),
    };

    let _ = scan_intersections(&mut state, &pass, &carriers, &budgets).unwrap();
    assert!(
        budgets.serialized_support_uv_geometry_budget.remaining() < single_work,
        "tight budget must reject later forks and fall through to serial retry"
    );

    let index = ModelIndex::new_model_only(&ir);
    let published: Vec<usize> = curves
        .iter()
        .enumerate()
        .filter_map(|(idx, curve)| {
            let key = support_uv_validation_memo_key(
                &index,
                &surfaces_by_xmt,
                curve,
                1.0e-3,
                ir.tolerances.linear.get(),
            )?;
            solves
                .lookup_intersection_support_uv(&ctx, &key, |_| true)
                .map(|_| idx)
        })
        .collect();
    assert!(
        published.iter().all(|&idx| idx < 2),
        "only committed constructions (0, 1) may be published; got {published:?}"
    );
    assert!(
        published.contains(&0) && published.contains(&1),
        "committed constructions (0, 1) should be published; got {published:?}"
    );
}

#[test]
fn unresolved_intersection_unknown_id_uses_stream_ordinal() {
    use super::super::carrier::intersection::CurveScan;
    use super::super::graph::StreamView;
    use super::super::identity::{
        ParasolidAnnotationProfile, ParasolidIdentityProfile, XtIdScope, XtIdentityKind, XtProfiles,
    };
    use super::super::layout_profile::ParasolidFixedLayout;
    use super::super::policy::ParasolidProjectionPolicy;
    use super::super::topology::{CompositeCurve, Graph};
    use super::super::{XtKind, XtOrigin, XtStream};
    use super::{
        emit_intersections, BlendBoundaries, DecodeState, PendingParts, StreamCarriers,
        StreamIntersections, StreamPass, XtCarrierCensus, XtHost, XtHostHooks, XtProjectionHost,
    };
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::SourceMeta;

    struct NoopHooks {
        admitted: u64,
    }
    impl XtHostHooks for NoopHooks {
        fn source_meta(
            &mut self,
            _parsed: &super::super::graph::ParsedStreams<'_>,
        ) -> Result<SourceMeta, cadmpeg_core::CodecError> {
            Err(cadmpeg_core::CodecError::malformed("no source metadata"))
        }

        fn admitted_entities(&mut self) -> (&mut u64, &'static str) {
            (&mut self.admitted, "test entities")
        }

        fn extract_native(
            &mut self,
            _ctx: &DecodeContext<'_>,
            _parsed: &mut super::super::graph::ParsedStreams<'_>,
        ) -> Result<(), cadmpeg_core::CodecError> {
            Ok(())
        }

        fn apply_body_selection(
            &mut self,
            _ir: &mut CadIr,
        ) -> Result<(), cadmpeg_core::CodecError> {
            Ok(())
        }

        fn attach_native(
            &mut self,
            _ctx: &DecodeContext<'_>,
            _ir: &mut CadIr,
            _annotations: &mut AnnotationBuilder,
            _unknowns: &mut Vec<cadmpeg_ir::native::unknown::UnknownRecord>,
        ) -> Result<(), cadmpeg_core::CodecError> {
            Ok(())
        }

        fn retain_stream_data(
            &mut self,
            _ctx: &DecodeContext<'_>,
            _stream_index: usize,
            _stream: &XtStream<'_>,
            _unknown: &mut cadmpeg_ir::native::unknown::UnknownRecord,
        ) -> Result<(), cadmpeg_core::CodecError> {
            Ok(())
        }
    }

    let mut hooks = NoopHooks { admitted: 0 };
    let identity = ParasolidIdentityProfile::new("test");
    let annotation = ParasolidAnnotationProfile;
    let profiles = XtProfiles::new(&identity, &annotation);
    let projection = ParasolidProjectionPolicy::new(profiles);
    let container_scope = XtIdScope::new("test", "c").unwrap();
    let container_stream = StreamHandle::new(cadmpeg_ir::stream_name!("test:container"));
    let layout = ParasolidFixedLayout;
    let host = XtHost {
        profiles,
        stream_base: 5,
        container_stream: container_stream.clone(),
        codec_format: cadmpeg_ir::design::names::CodecId::new("test").unwrap(),
        part_codec: "test",
        profile: &layout,
        hooks: &mut hooks,
    };
    let projection_host = XtProjectionHost {
        profiles,
        projection: &projection,
        container_stream,
        chart_edge_tolerance: false,
        ring_partners: super::RingPartners::Optional,
        unpaired_fin_link: super::super::topology::UnpairedFinLink::Refused,
        dummy_fin_end: super::super::topology::DummyFinEnd::Unread,
        derive_intersection_lanes: true,
        stored_ownership: false,
        chain_cut_loops: crate::xt::project::ChainCutLoops::Drop,
    };
    let stream = XtStream {
        bytes: &[],
        origin: XtOrigin {
            carrier: crate::Carrier::new("test:xt".to_owned()),
            offset: 0,
            compressed: false,
        },
        kind: XtKind::Partition,
        schema: None,
        mesh_file: None,
    };
    let view = StreamView {
        source: &[],
        primary: None,
        graph: std::rc::Rc::new(Graph::default()),
        offset_surfaces: Vec::new(),
        blend_surfaces: Vec::new(),
        swept_surfaces: Vec::new(),
        spun_surfaces: Vec::new(),
        trimmed_curves: Vec::new(),
        surface_curves: Vec::new(),
        intersections: CurveScan::default(),
    };
    let pass = StreamPass {
        host: &host,
        projection: &projection,
        projection_host: &projection_host,
        container_scope: &container_scope,
        si: 0,
        ordinal: 5,
        scope: XtIdScope::new("test", "s5").unwrap(),
        stream: &stream,
        view: &view,
        source_stream: StreamHandle::new(cadmpeg_ir::stream_name!("test:xt")),
    };
    let mut state = DecodeState {
        ir: CadIr::empty(),
        annotations: AnnotationBuilder::new(),
        unknowns: Vec::new(),
        stream_unknowns: Vec::new(),
        counts: XtCarrierCensus::default(),
        native_facts: Vec::new(),
        projection_issues: Vec::new(),
        given_up: Vec::new(),
        parts: PendingParts::new("test"),
        stored_resolutions: BTreeMap::new(),
        stream_tolerances: BTreeMap::new(),
        derived_bodies: Vec::new(),
        completion_streams: Vec::new(),
        model_endpoint_witnesses: BTreeMap::new(),
        support_uv_lane_geometry_exhausted: false,
        chart_edges: BTreeMap::new(),
        bounded_trims: Vec::new(),
        completed_rail_orders: crate::xt::carrier::blend::CompletedRailOrders::default(),
        blend_boundaries: BlendBoundaries::default(),
        record_provenance: false,
    };
    let mut carriers = StreamCarriers::default();
    let mut procedural_admission = cadmpeg_ir::brep::procedural::ProceduralIndex::default();
    let intersections = StreamIntersections {
        constructions: vec![CompositeCurve {
            xmt: 42,
            header_references: [None; 5],
            sense: true,
            references: [None; 6],
            pos: 0,
            end: 0,
        }],
        charted: BTreeMap::new(),
        uncharted: BTreeMap::new(),
        support_uv: BTreeMap::new(),
    };
    emit_intersections(
        &mut state,
        &pass,
        &mut carriers,
        &mut procedural_admission,
        intersections,
    )
    .unwrap();
    let expected: cadmpeg_ir::ids::UnknownId = container_scope
        .id_from_display_kind(profiles.identity.kind(XtIdentityKind::RetainedStream), 5)
        .unwrap();
    let actual = state
        .ir
        .geometry
        .curves
        .iter()
        .find_map(|curve| match curve.geometry.solved() {
            Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Unknown { record }) => record.clone(),
            _ => None,
        })
        .expect("emitted unresolved intersection curve unknown record");
    assert_eq!(actual, expected);
    let procedural_actual = state
        .ir
        .geometry
        .procedural_curves
        .iter()
        .find_map(|curve| match curve.definition() {
            ProceduralCurveDefinition::Unknown { record, .. } => record.clone(),
            _ => None,
        })
        .expect("emitted procedural intersection unknown record");
    assert_eq!(procedural_actual, expected);
}

#[test]
fn swept_surface_zero_or_null_scale_is_unset_while_nonzero_scale_is_checked() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::math::Vector3;

    assert!(!super::swept_scale_is_stated(None));
    assert!(!super::swept_scale_is_stated(Some(0.0)));
    assert!(!super::swept_scale_is_stated(Some(-0.0)));
    assert!(super::swept_scale_is_stated(Some(1.0e-3)));
    assert!(super::swept_scale_is_stated(Some(-1.0e-3)));

    let curve_id = CurveId::mint("test:xt:curve#1").expect("valid curve id");
    let section = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .expect("circle"),
    );
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry
        .curves
        .push(Curve::new(curve_id.clone(), CurveGeometry::Solved(section)));
    let mut curves_by_xmt = BTreeMap::new();
    curves_by_xmt.insert(10, curve_id);
    let dir = cadmpeg_ir::scalar::SumSquaresUnitVector3::new(Vector3::new(0.0, 0.0, 1.0))
        .expect("direction");
    let swept = [
        crate::xt::topology::SweptSurface {
            xmt: 20,
            section: 10,
            direction: dir,
            scale: Some(0.0),
            pos: 0,
        },
        crate::xt::topology::SweptSurface {
            xmt: 21,
            section: 10,
            direction: dir,
            scale: Some(0.01),
            pos: 100,
        },
        crate::xt::topology::SweptSurface {
            xmt: 22,
            section: 10,
            direction: dir,
            scale: Some(0.02),
            pos: 200,
        },
    ];
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let ctx = cadmpeg_core::decode::DecodeContext::new(
        &arena,
        &policy,
        cadmpeg_core::decode::DecodeDepth::Design,
    );
    let matched = super::section_radius_scales(&ctx, &ir, &swept, &curves_by_xmt)
        .expect("scale check completes");
    assert!(
        matched.contains(&21),
        "matching circle radius must be accepted"
    );
    assert!(!matched.contains(&20), "zero scale is skipped");
    assert!(
        !matched.contains(&22),
        "mismatched nonzero scale is rejected"
    );
}
