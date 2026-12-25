// SPDX-License-Identifier: Apache-2.0
//! Host-contract tests of the shared XT decode driver.

use crate::test_support::with_decode_context;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::{BodyId, CurveId, ProceduralCurveId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::AnnotationBuilder;

use super::{decode, XtHost, XtHostHooks, XtLossFacts, XtSelection, XtStats};
use crate::xt::carrier::intersection::chart_samples::ChartSamples;
use crate::xt::graph::ParsedStreams;
use crate::xt::issue::XtLoss;
use crate::xt::layout::{ChartLayout, NurbsLayout};
use crate::xt::record::FixedLayout;
use crate::xt::{XtKind, XtOrigin, XtStream};
use crate::Carrier;

/// A fixed-record profile that names no record.
struct FixtureLayout;

impl FixedLayout for FixtureLayout {
    fn kind(&self, _tag: u8) -> Option<u16> {
        None
    }

    fn fixed_len(&self, _kind: u16) -> Option<usize> {
        None
    }

    fn payload_shift(
        &self,
        _bytes: &[u8],
        _at: usize,
        _kind: u16,
        _header_shift: usize,
    ) -> Option<usize> {
        None
    }

    fn record_base(&self, _kind: u16) -> Option<usize> {
        None
    }

    fn analytic_base(&self) -> usize {
        0
    }

    fn nurbs(&self) -> NurbsLayout {
        NurbsLayout::default()
    }

    fn chart(&self) -> ChartLayout {
        ChartLayout::default()
    }
}

/// A host that selects nothing and refuses every phase after selection.
#[derive(Default)]
struct EmptyHost {
    admitted_entities: u64,
}

impl XtHostHooks for EmptyHost {
    fn select_streams(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _parsed: &ParsedStreams<'_>,
        _body_node_ids: &BTreeMap<BodyId, BTreeSet<u32>>,
    ) -> Result<Option<XtSelection>, CodecError> {
        Ok(None)
    }

    fn source_meta(&mut self, _parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError> {
        Err(unexpected("source_meta"))
    }

    fn admitted_entities(&mut self) -> (&mut u64, &'static str) {
        (&mut self.admitted_entities, "admit fixture entities")
    }

    fn extract_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _parsed: &mut ParsedStreams<'_>,
    ) -> Result<(), CodecError> {
        Err(unexpected("extract_native"))
    }

    fn apply_body_selection(&mut self, _ir: &mut cadmpeg_ir::CadIr) -> Result<(), CodecError> {
        Err(unexpected("apply_body_selection"))
    }

    fn attach_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _ir: &mut cadmpeg_ir::CadIr,
        _annotations: &mut AnnotationBuilder,
        _unknowns: &mut Vec<UnknownRecord>,
    ) -> Result<(), CodecError> {
        Err(unexpected("attach_native"))
    }

    fn retained_stream_classes(&self) -> &'static [cadmpeg_core::decode::ArenaClass] {
        &[cadmpeg_core::decode::ArenaClass::Model]
    }

    fn retain_stream_data(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _stream_index: usize,
        _stream: &XtStream<'_>,
        _unknown: &mut UnknownRecord,
    ) -> Result<(), CodecError> {
        Err(unexpected("retain_stream_data"))
    }
}

fn unexpected(phase: &str) -> CodecError {
    CodecError::malformed(format_args!(
        "host hook {phase} ran without an emitted carrier"
    ))
}

fn empty_stream() -> XtStream<'static> {
    XtStream {
        mesh_file: None,
        bytes: &[],
        origin: XtOrigin {
            carrier: Carrier::new("test:container#0".to_owned()),
            offset: 0,
            compressed: false,
        },
        kind: XtKind::Plain,
        schema: None,
    }
}

#[test]
fn selection_carries_only_the_retained_stream_ordinals() {
    let selection = XtSelection {
        streams: BTreeSet::from([0usize, 3]),
    };
    assert!(selection.streams.contains(&3));
    assert!(!selection.streams.contains(&1));
    assert_eq!(XtSelection::default().streams, BTreeSet::new());
}

#[test]
fn a_full_revolution_spun_surface_charges_no_assumption() {
    use crate::xt::topology::SpunSurface;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::units::SumSquaresUnitVector3;
    let mut spun = SpunSurface {
        xmt: 1,
        profile: 2,
        base: [0.0; 3],
        axis: SumSquaresUnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("unit axis"),
        full_revolution: true,
        pos: 7,
    };
    assert!(super::spun_frame_assumption(&spun, 0).is_none());
    spun.full_revolution = false;
    assert!(matches!(
        super::spun_frame_assumption(&spun, 0),
        Some(XtLoss::CarrierSpunFrameAssumed {
            stream: 0,
            offset: 7,
            full_revolution: false
        })
    ));
}

#[test]
fn loss_facts_keep_their_channel_order() {
    let mut facts = XtLossFacts::default();
    facts.primary.push(XtLoss::PrimaryFamilyUnread {
        stream: 1,
        kind: 9,
        count: 1,
    });
    facts.native.push(XtLoss::CarrierBlendSubtypeAssumed {
        stream: 2,
        offset: 11,
        subtype: b'E',
    });
    assert!(matches!(
        facts.primary.as_slice(),
        [XtLoss::PrimaryFamilyUnread {
            stream: 1,
            kind: 9,
            count: 1,
            ..
        }]
    ));
    assert!(matches!(
        facts.native.as_slice(),
        [XtLoss::CarrierBlendSubtypeAssumed {
            stream: 2,
            offset: 11,
            subtype: b'E'
        }]
    ));
    facts.primary.push(XtLoss::PrimaryFamilyUnread {
        stream: 1,
        kind: 9,
        count: 2,
    });
    assert_eq!(facts.primary.len(), 2);
}

#[test]
fn stats_start_empty() {
    let stats = XtStats::default();
    assert_eq!(stats.counts.points, 0);
    assert_eq!(stats.counts.surfaces(), 0);
    assert_eq!(stats.counts.curves(), 0);
    assert_eq!(stats.streams, crate::xt::issue::XtStreamCensus::default());
    assert_eq!(
        stats.completion,
        crate::xt::issue::CompletionBudgetStatus::default()
    );
    assert!(!stats.adaptive_geometry_exhausted);
}

/// The profiles a fixture host uses.
const TEST_PROFILES: crate::xt::identity::XtProfiles<'static> =
    crate::xt::identity::XtProfiles::new(
        &crate::xt::identity::ParasolidIdentityProfile::new("test"),
        &crate::xt::identity::ParasolidAnnotationProfile,
    );

#[test]
fn decode_returns_none_without_a_carrier() {
    with_decode_context(|ctx| {
        let streams = [empty_stream()];
        let mut hooks = EmptyHost::default();
        let mut host = XtHost {
            profiles: TEST_PROFILES,
            stream_base: 0,
            container_stream: cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!(
                "test:container"
            )),
            codec_format: cadmpeg_ir::codec_id!("parasolid"),
            part_codec: "parasolid",
            profile: &FixtureLayout,
            hooks: &mut hooks,
        };
        assert!(decode(ctx, &streams, &mut host)
            .expect("empty stream decode")
            .is_err());
    });
}

/// One `SP_CURVE` (xmt 538) on surface 226 whose pcurve is the B-curve 544, and
/// the IR that holds that pcurve as the line from `(0.25, 0.5)` along `u`.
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

/// The carrier maps that one stream's binding passes extend.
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

#[test]
fn blend_boundary_without_solved_cache_transfers_no_curve() {
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::ids::ProceduralSurfaceId;

    let geometry = SurfaceGeometry::Procedural {
        construction: ProceduralSurfaceId::mint("xt:s0:blend#4").unwrap(),
        cache: None,
    };
    assert!(super::blend_boundary_curve(&geometry, 0).is_none());
    let mut decoded = blend_boundary_decode(geometry, 0);
    add_blend_boundary_consumer(&mut decoded);
    with_decode_context(|ctx| super::complete_blend_boundaries(ctx, &mut decoded)).unwrap();
    assert_eq!(decoded.ir.geometry.curves.len(), 2);
    assert_eq!(decoded.stats.counts.nurbs_curves, 0);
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
        untyped: Vec::new(),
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

/// A straight chart of three points with the accumulated chords `0, 1, 3` as
/// parameters, a support pcurve on its first side and its pending rows.
fn chart_with_lane() -> (Curve, ProceduralCurve, ChartSamples) {
    let knots = super::linear_knots(&[0.0, 1.0, 3.0]);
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
        surface: None,
        pcurve,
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
        Curve {
            id: CurveId::mint("test:chart:curve#1").expect("an identity"),
            geometry: CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: Some(SolvedCurveGeometry::Nurbs(chart)),
            },
            parameter_range: None,
            source_object: None,
        },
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
    let knots = super::linear_knots(&native);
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
                .map(|point| cadmpeg_ir::units::FinitePoint3::new(point).expect("a point"))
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
