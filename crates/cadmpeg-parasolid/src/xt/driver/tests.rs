// SPDX-License-Identifier: Apache-2.0
//! Host-contract tests of the shared XT decode driver.

use std::collections::{BTreeMap, BTreeSet};

use super::{XtLossFacts, XtStats};

fn surface_curve_fixture() -> (
    cadmpeg_ir::CadIr,
    crate::xt::graph::StreamView<'static>,
    BTreeMap<u32, cadmpeg_ir::ids::PcurveId>,
) {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::{FinitePoint2, NonzeroPoint2};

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
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("a unit-axis plane"),
        )),
        source_object: None,
    });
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
fn a_late_procedural_support_other_than_a_linear_sweep_drops_its_pcurve() {
    use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};
    let (mut ir, view, pcurves) = surface_curve_fixture();
    let mut maps = BindingMaps {
        pcurves,
        ..BindingMaps::default()
    };
    maps.bind(&mut ir, &view, super::SupportPass::Defer);
    let surface_id = cadmpeg_ir::ids::SurfaceId::mint("xt:s0:surface#226").expect("a surface id");
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: cadmpeg_ir::ids::ProceduralSurfaceId::mint("xt:s0:offset#226")
                .expect("a construction id"),
            cache: None,
        },
        source_object: None,
    });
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
    ir.geometry.curves.push(Curve {
        id: profile.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        parameter_range: None,
        source_object: None,
    });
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
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });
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
        let report = cadmpeg_ir::validate::validate_neutral(&decoded.ir).unwrap();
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
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry,
        source_object: None,
    });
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
    decoded.ir.geometry.edges.push(Edge {
        id: EdgeId::mint("xt:s0:edge#1").unwrap(),
        carrier: EdgeCarrier::unbounded(Some(consumer.clone())),
        ends: None,
        tolerance: None,
    });
    decoded.ir.geometry.curves.push(Curve {
        id: CurveId::mint("xt:s0:curve#unknown-3").unwrap(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        parameter_range: None,
        source_object: None,
    });
    decoded.ir.geometry.curves.insert(
        0,
        Curve {
            id: consumer,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments: vec![CompositeCurveSegment {
                    curve: CurveId::mint("xt:s0:curve#unknown-3").unwrap(),
                    same_sense: true,
                    transition: CompositeCurveTransition::Discontinuous,
                }]
                .try_into()
                .unwrap(),
                self_intersect: None,
            }),
            parameter_range: None,
            source_object: None,
        },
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
    ir.geometry.curves.push(Curve {
        id: profile.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    let range = [0.0, std::f64::consts::PI];
    assert_eq!(
        super::bound_spun_profile(&mut ir, &profile, bounded.clone(), range).unwrap(),
        bounded
    );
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
    super::bound_spun_profile(&mut ir, &profile, reverse_bounds, [range[1], range[0]]).unwrap();
    assert_eq!(
        ir.geometry.curves[2].parameter_range.unwrap().endpoints(),
        range
    );
    assert_eq!(
        ir.geometry.curves[0].geometry,
        ir.geometry.curves[2].geometry
    );
}
