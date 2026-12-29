// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::test_support::edit;

use super::{check_pcurve_surface_consistency, check_procedural_support_consistency};
use crate::validate::validate_neutral;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::intersection_curves::{
    IntcurveSupportContext, IntcurveSupportSide, TolerantIntersectionConstruction,
};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::revision_forms::RevisionCacheForm;
use cadmpeg_ir::geometry::surface_curves::ParametricSurfaceCurveFlags;
use cadmpeg_ir::geometry::surface_curves::{
    SurfaceCurveCacheFirst, SurfaceCurveFamily, SurfaceCurveTail,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::PositiveI64;
use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, PcurveUse, Sense, Vertex};

fn support_checks(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    check_procedural_support_consistency(
        ctx,
        &cadmpeg_ir::index::ModelIndex::new_model_only(ir),
        &cadmpeg_ir::eval::admission::ModelEvaluationPass::new(),
        findings,
    )
}

#[track_caller]
fn check_support(ir: &CadIr, findings: &mut Vec<Finding>) {
    support_checks(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        ir,
        findings,
    )
    .expect("check that the procedural support is consistent");
}

#[track_caller]
fn check_pcurves(ir: &CadIr, findings: &mut Vec<Finding>) {
    check_pcurve_surface_consistency(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &cadmpeg_ir::index::ModelIndex::new_model_only(ir),
        &cadmpeg_ir::eval::admission::ModelEvaluationPass::new(),
        findings,
        None,
    )
    .expect("check that the pcurve is consistent with the surface");
}

fn plane_surface(id: SurfaceId, normal: Vector3) -> Surface {
    Surface::new(
        id,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    )
}

fn add_charted_intersection(
    ir: &mut CadIr,
    construction: TolerantIntersectionConstruction,
    pcurve: PcurveGeometry,
    range: [f64; 2],
) {
    let curve = CurveId::mint("test:model:curve#intersection").expect("valid identity");
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    ir.geometry
        .add_procedural_curve(
            &curve,
            cadmpeg_ir::geometry::ProceduralCurve::new(
                ProceduralCurveId::mint("test:model:procedural#intersection")
                    .expect("valid identity"),
                ProceduralCurveDefinition::TolerantIntersection {
                    construction,
                    parameterization: Some(
                        cadmpeg_ir::geometry::intersection_curves::TolerantIntersectionParameterization::try_new(
                            [pcurve.clone(), pcurve],
                            range,
                        )
                        .unwrap(),
                    ),
                    cache: None,
                },
            ),
        )
        .unwrap();
}

#[track_caller]
fn assert_bottom_pcurve_misses_by_nan(geometry: PcurveGeometry) {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let id =
        cadmpeg_ir::ids::PcurveId::mint("synthetic:cube:pcurve#overflow").expect("valid identity");
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry,
        metadata: PcurveMetadata::default(),
    });
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| {
            coedge.id.as_str().contains("bottom") && coedge.edge.as_str() == "synthetic:cube:edge#0"
        })
        .expect("bottom face uses edge #0");
    coedge.pcurves = vec![PcurveUse::new(id)];
    let coedge_id = coedge.id.as_str().to_owned();
    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    assert!(
        findings.iter().any(|finding| {
            finding.entity.as_deref() == Some(coedge_id.as_str())
                && finding.message
                    == "pcurve mapped through the face surface misses the edge's vertex positions \
                        by NaN"
        }),
        "{findings:?}"
    );
}

macro_rules! procedural_surface {
    (
            id: $id:expr,
            definition: $definition:expr,
        cache_fit_tolerance: $cache_fit_tolerance:expr,
        record_bounds: $record_bounds:expr $(,)?
    ) => {{
        let mut definition = $definition;
        definition
            .set_legacy_cache($cache_fit_tolerance.map(|value: f64| {
                cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(value)
                    .expect("admissible fit tolerance fixture")
            }))
            .expect("valid procedural surface cache fixture");
        ProceduralSurface::new($id, definition, $record_bounds)
    }};
}

macro_rules! procedural_curve {
    (
            id: $id:expr,
            definition: $definition:expr,
        cache_fit_tolerance: $cache_fit_tolerance:expr $(,)?
    ) => {{
        let mut definition = $definition;
        let cache_fit_tolerance: Option<f64> = $cache_fit_tolerance;
        match cache_fit_tolerance {
            Some(value) => definition
                .set_legacy_cache(
                    cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(value)
                        .expect("admissible fit tolerance fixture"),
                )
                .expect("valid procedural curve cache fixture"),
            None => definition.clear_legacy_cache(),
        }
        ProceduralCurve::new($id, definition)
    }};
}

#[test]
fn a_surface_curve_that_states_both_fit_homes_is_a_geometric_finding() {
    let mut ir = mapped_surface_curve([0.0, 1.0]);
    let untouched = ir.clone();
    ir.geometry.procedural_curves[0].edit_definition(|definition| {
        let ProceduralCurveDefinition::SurfaceCurve {
            family,
            fit_tolerance,
        } = definition
        else {
            panic!("surface curve");
        };
        let SurfaceCurveFamily::Parametric { tail, .. } = family else {
            panic!("parametric surface curve");
        };
        *fit_tolerance = Some(FitTolerance::try_new(0.1).expect("admissible fit tolerance"));
        *tail = Some(SurfaceCurveCacheFirst {
            form: SurfaceCurveTail::try_new(
                0,
                PositiveI64::new(1).expect("positive revision"),
                RevisionCacheForm::SolvedCache {
                    fit_tolerance: FitTolerance::try_new(0.1).expect("admissible fit tolerance"),
                },
                [[None; 4]; 2],
                [None, None],
            )
            .expect("finite surface curve tail"),
            flags: ParametricSurfaceCurveFlags::new(false),
        });
    });
    let mut findings = Vec::new();
    super::check_surface_curve_fit_home(&ir, &mut findings);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].check, Check::GeometricConsistency);
    assert_eq!(
        findings[0].message,
        "a surface curve states a fit tolerance and a cache-first tail"
    );
    let mut none = Vec::new();
    super::check_surface_curve_fit_home(&untouched, &mut none);
    assert!(none.is_empty());
}

fn mapped_surface_curve(mapping: [f64; 2]) -> CadIr {
    mapped_surface_curve_with_pcurve(
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
            )
            .unwrap(),
        ),
        mapping,
    )
}

fn mapped_surface_curve_with_pcurve(pcurve: PcurveGeometry, mapping: [f64; 2]) -> CadIr {
    let mut ir = CadIr::empty();
    let curve = CurveId::mint("test:model:curve#curve".to_string()).expect("valid identity");
    let surface =
        SurfaceId::mint("test:model:surface#surface".to_string()).expect("valid identity");
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    let construction = procedural_curve! {
       id: ProceduralCurveId::mint("test:model:entity#surface-curve".to_string()).expect("valid identity"),
       definition: ProceduralCurveDefinition::SurfaceCurve {
           family: SurfaceCurveFamily::Parametric {
               context: IntcurveSupportContext::try_new([
                   IntcurveSupportSide { surface: Some(surface), pcurve: Some(SupportPcurve::new(
                           pcurve,
                           Some(DirectedParameterRange::new(mapping).unwrap()),
                       )), ..IntcurveSupportSide::new() },
                   IntcurveSupportSide::new(),
               ], [0.0, 1.0], std::array::from_fn(|_| Vec::new())).unwrap(),
               tail: None,
           },

           fit_tolerance: None,},
       cache_fit_tolerance: None,
    };
    ir.geometry
        .add_procedural_curve(&curve, construction)
        .unwrap();
    ir
}

fn mapped_surface_offset() -> CadIr {
    let mut ir = mapped_surface_curve([2.0, 3.0]);
    let base = CurveId::mint("test:model:entity#base".to_string()).expect("valid identity");
    *ir.geometry.curves[0]
        .geometry
        .solved_cache_mut()
        .expect("mapped curve has a solved cache") = SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(2.0, 0.0, 25.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    );
    ir.geometry.curves.push(Curve::new(
        base.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    let ProceduralCurveDefinition::SurfaceCurve { family, .. } =
        ir.geometry.procedural_curves[0].definition()
    else {
        panic!("unexpected branch");
    };
    let context = family.context().clone();
    ir.geometry.procedural_curves[0].replace_definition(ProceduralCurveDefinition::SurfaceOffset(
        cadmpeg_ir::geometry::curve_payloads::SurfaceOffsetCurveConstruction::try_new(
            context,
            false,
            [[0.0, 1.0], [0.0, 1.0]],
            (base, [2.0, 3.0], [Some(2.0), Some(3.0)]),
            None,
            25.0,
            [0.0, 1.0],
        )
        .unwrap(),
    ));
    ir
}

fn untrimmed_surface_curve() -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.points.extend([
        cadmpeg_ir::topology::Point::new(
            "test:model:point#point-start"
                .try_into()
                .expect("valid identity"),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 1.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
        cadmpeg_ir::topology::Point::new(
            "test:model:point#point-end"
                .try_into()
                .expect("valid identity"),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(-1.0, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
    ]);
    ir.geometry.vertices.extend([
        Vertex::new(
            "test:model:vertex#vertex-start"
                .try_into()
                .expect("valid identity"),
            "test:model:point#point-start"
                .try_into()
                .expect("valid identity"),
        ),
        Vertex::new(
            "test:model:vertex#vertex-end"
                .try_into()
                .expect("valid identity"),
            "test:model:point#point-end"
                .try_into()
                .expect("valid identity"),
        ),
    ]);
    ir.geometry.curves.push(Curve::new(
        "test:model:curve#curve".try_into().expect("valid identity"),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        )),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            "test:model:vertex#vertex-start"
                .try_into()
                .expect("valid identity"),
            "test:model:vertex#vertex-end"
                .try_into()
                .expect("valid identity"),
        )),
        ..Edge::new(
            "test:model:edge#edge".try_into().expect("valid identity"),
            cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(
                "test:model:curve#curve".try_into().expect("valid identity"),
            )),
        )
    });
    ir.geometry.surfaces.push(Surface::new(
        "test:model:surface#surface"
            .try_into()
            .expect("valid identity"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    ir.geometry.pcurves.push(Pcurve {
        id: "test:model:pcurve#pcurve"
            .try_into()
            .expect("valid identity"),
        geometry: PcurveGeometry::Circle(
            cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                1.0,
            )
            .unwrap(),
        ),
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges.push(Coedge {
        pcurves: vec![PcurveUse::new(
            "test:model:pcurve#pcurve"
                .try_into()
                .expect("valid identity"),
        )],
        ..Coedge::new(
            "test:model:coedge#coedge"
                .try_into()
                .expect("valid identity"),
            "test:model:loop#loop".try_into().expect("valid identity"),
            "test:model:edge#edge".try_into().expect("valid identity"),
            "test:model:coedge#coedge"
                .try_into()
                .expect("valid identity"),
            Sense::Forward,
        )
    });
    ir.geometry.loops.push(Loop {
        id: "test:model:loop#loop".try_into().expect("valid identity"),
        face: "test:model:face#face".try_into().expect("valid identity"),
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(
                vec!["test:model:coedge#coedge"
                    .try_into()
                    .expect("valid identity")],
                Vec::new(),
            )
            .expect("valid loop ring"),
        ),
    });
    ir.geometry.faces.push(Face::new(
        "test:model:face#face".try_into().expect("valid identity"),
        "test:model:shell#shell".try_into().expect("valid identity"),
        "test:model:surface#surface"
            .try_into()
            .expect("valid identity"),
        Sense::Forward,
        cadmpeg_ir::topology::FaceLoops::unspecified(vec!["test:model:loop#loop"
            .try_into()
            .expect("valid identity")]),
    ));
    ir
}

#[test]
fn procedural_support_endpoints_honor_the_per_side_parameter_mapping() {
    let mut findings = Vec::new();
    check_support(&mapped_surface_curve([2.0, 3.0]), &mut findings);
    assert!(findings.is_empty());

    check_support(&mapped_surface_curve([3.0, 2.0]), &mut findings);
    assert_eq!(findings.len(), 1);
    assert_eq!(
        findings[0].rule.as_str(),
        "geometry_consistency.procedural-support-side-misses-endpoint-distance"
    );
}

#[test]
fn a_check_started_under_a_decided_run_keeps_its_procedural_findings() {
    use crate::validate::topology::nested::{check_with_schedule, NestRules};
    use crate::validate::{superseded, Running};

    let ir = mapped_surface_curve([3.0, 2.0]);
    let serial = cadmpeg_core::parallelism::Schedule {
        workers: 1,
        ..cadmpeg_core::parallelism::Schedule::default()
    };
    let check = || {
        let nested = check_with_schedule(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            cadmpeg_ir::document::native_view::NativeView::new(&ir, None),
            ir.geometry.clone(),
            None,
            NestRules::All { caches: true },
            Some(serial),
        )
        .expect("the nested check fits the service policy");
        let whole = validate_neutral(&ir).expect("the validation fits its policy");
        [nested, whole.findings]
    };
    let alone = check();
    for findings in &alone {
        assert!(findings.iter().any(|finding| finding.rule.as_str()
            == "geometry_consistency.procedural-support-side-misses-endpoint-distance"));
    }
    let decided = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let _outer = Running::enter(Some((decided, 1)));
    assert!(superseded());
    assert_eq!(check(), alone);
    assert!(superseded());
}

#[test]
fn surface_offset_support_constrains_the_embedded_base_curve() {
    let mut findings = Vec::new();
    check_support(&mapped_surface_offset(), &mut findings);
    assert!(findings.is_empty());

    let mut context_first = mapped_surface_offset();
    context_first.geometry.procedural_curves[0].edit_definition(|definition| {
        let ProceduralCurveDefinition::SurfaceOffset(definition_payload) = definition else {
            panic!("unexpected branch");
        };
        let restored_cache = definition_payload.legacy_cache();
        *definition_payload =
            cadmpeg_ir::geometry::curve_payloads::SurfaceOffsetCurveConstruction::try_new(
                definition_payload.context().clone(),
                *definition_payload.discontinuity_flag(),
                [
                    definition_payload.base_u_range().endpoints(),
                    definition_payload.base_v_range().endpoints(),
                ],
                (
                    definition_payload.base().clone(),
                    definition_payload.base_range().endpoints(),
                    [None, None],
                ),
                cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(
                    definition_payload
                        .cache_first()
                        .map(cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm::to_raw),
                ),
                definition_payload.distance().get(),
                [
                    definition_payload.shift().get(),
                    definition_payload.scale().get(),
                ],
            )
            .unwrap();
        match restored_cache {
            Some(cache) => definition
                .set_legacy_cache(cache)
                .expect("a context-first surface offset states a legacy cache slot"),
            None => definition.clear_legacy_cache(),
        }
    });
    check_support(&context_first, &mut findings);
    assert!(findings.is_empty());

    let mut ir = mapped_surface_offset();
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) =
        &mut ir.geometry.curves[1].geometry
    else {
        panic!("unexpected branch");
    };
    let direction = line_curve.direction();
    let mut origin = line_curve.origin().get();
    origin.y = 2.0;
    let origin = cadmpeg_ir::scalar::FinitePoint3::new(origin).unwrap();
    *line_curve = cadmpeg_ir::geometry::analytic::LineCurve::new(origin, direction);
    check_support(&ir, &mut findings);
    assert_eq!(findings.len(), 2);
    assert!(findings.iter().any(|finding| finding.rule.as_str()
        == "geometry_consistency.surface-offset-solved-curve-misses-base"));
    assert!(findings.iter().any(|finding| finding.rule.as_str()
        == "geometry_consistency.procedural-support-side-misses-endpoint-distance"));
}

#[test]
fn untrimmed_pcurve_uses_a_vertex_derived_parameter_interval() {
    let ir = untrimmed_surface_curve();
    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    assert!(findings.is_empty(), "{findings:#?}");

    let mut mismatched = ir;
    let PcurveGeometry::Circle(circle_pcurve) = &mut mismatched.geometry.pcurves[0].geometry else {
        panic!("unexpected branch");
    };
    let center = circle_pcurve.center();
    let x_axis = circle_pcurve.x_axis();
    let y_axis = circle_pcurve.y_axis();
    *circle_pcurve = cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
        center.get(),
        x_axis.get(),
        y_axis.get(),
        2.0,
    )
    .unwrap();
    check_pcurves(&mismatched, &mut findings);
    assert_eq!(findings.len(), 1);
    assert_eq!(
        findings[0].rule.as_str(),
        "geometry_consistency.pcurve-mapped-through-face-surface-misses"
    );
}

#[test]
fn trimmed_surface_pcurve_uses_the_local_parameterization_for_validation() {
    let mut ir = untrimmed_surface_curve();
    let base_id = SurfaceId::mint("test:model:entity#base-surface").expect("valid identity");
    let base_geometry = ir.geometry.surfaces[0].geometry.clone();
    ir.geometry.surfaces[0].id = base_id.clone();
    ir.geometry.surfaces.push(Surface::new(
        "test:model:surface#surface"
            .try_into()
            .expect("valid identity"),
        base_geometry,
    ));
    let construction = procedural_surface! {
        id: ProceduralSurfaceId::mint("test:model:entity#trimmed-surface").expect("valid identity"),
        definition: ProceduralSurfaceDefinition::Subset(cadmpeg_ir::geometry::surface_payloads::SubsetSurfaceConstruction::try_new(base_id, [[2.0, 0.0], [0.0, 2.0]], Some(false), Some(true), None).unwrap()),
        cache_fit_tolerance: None,
        record_bounds: None,
    };
    ir.geometry
        .add_procedural_surface(
            &SurfaceId::mint("test:model:surface#surface").expect("valid identity"),
            construction,
        )
        .unwrap();
    ir.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 2.0, 0.0))
            .expect("a finite position is a point"),
    );
    ir.geometry.points[1].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(2.0, 1.0, 0.0))
            .expect("a finite position is a point"),
    );
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(1.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    ));
    ir.geometry.pcurves[0].geometry = PcurveGeometry::Circle(
        cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
            Point2::new(1.0, 1.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            1.0,
        )
        .unwrap(),
    );
    let PcurveMetadata::General { form: metadata } = &mut ir.geometry.pcurves[0].metadata else {
        panic!("fixture uses general pcurve metadata")
    };
    {
        let replacement = Some([0.0, std::f64::consts::PI]);
        edit::replace(metadata, |previous| {
            cadmpeg_ir::geometry::pcurve::PcurveGeneralForm::try_new(
                previous.wrapper_reversed,
                replacement,
                previous
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
            )
        })
    }
    .unwrap();

    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn untrimmed_nurbs_pcurve_uses_its_own_endpoint_parameters() {
    let mut ir = untrimmed_surface_curve();
    ir.geometry.pcurves[0].geometry = PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(0.0, 1.0),
                Point2::new(-1.0, 1.0),
                Point2::new(-1.0, 0.0),
            ],
            Some(vec![1.0, 2.0_f64.sqrt() / 2.0, 1.0]),
            false,
        )
        .unwrap(),
    };
    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn stale_trimmed_pcurve_range_can_use_a_vertex_derived_interval() {
    let mut ir = untrimmed_surface_curve();
    ir.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.25, 0.0, 0.0))
            .expect("a finite position is a point"),
    );
    ir.geometry.points[1].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
            .expect("a finite position is a point"),
    );
    ir.geometry.pcurves[0].geometry = PcurveGeometry::Trimmed(
        cadmpeg_ir::geometry::pcurve::TrimmedPcurve::try_new(
            [0.0, 1.0],
            true,
            Box::new(PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                )
                .unwrap(),
            )),
        )
        .unwrap(),
    );
    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn a_pcurve_past_its_edge_is_found_across_a_step_to_an_equal_distance() {
    let mut ir = untrimmed_surface_curve();
    for (point, x) in ir.geometry.points.iter_mut().zip([0.0, 2.0]) {
        point.set_position(
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, 0.0, 0.0))
                .expect("a finite position is a point"),
        );
    }
    ir.geometry.pcurves[0].geometry = PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 4.0, 4.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(4.0, 0.0),
                Point2::new(4.0, 3.0),
            ],
            None,
            false,
        )
        .unwrap(),
    };
    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn collapsed_trimmed_pcurve_falls_back_to_its_basis_domain() {
    let geometry = PcurveGeometry::Trimmed(
        cadmpeg_ir::geometry::pcurve::TrimmedPcurve::try_new(
            [1.0, 1.0],
            true,
            Box::new(PcurveGeometry::Nurbs {
                nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
                    None,
                    true,
                )
                .unwrap(),
            }),
        )
        .unwrap(),
    );
    assert_eq!(
        geometry
            .parameter_domain(&cadmpeg_core::decode::test_support::service_decode_context())
            .unwrap()
            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints),
        Some([0.0, 1.0])
    );
}

#[test]
fn edge_endpoint_mismatch_is_flagged() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(
        !report
            .findings
            .iter()
            .any(|f| f.check == Check::GeometricConsistency),
        "worked cube must be geometrically consistent, got: {:?}",
        report.findings
    );

    let mut source_tolerant = unit_cube().expect("valid unit cube fixture");
    let moved = source_tolerant.geometry.points[0].position().get();
    source_tolerant.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 0.015,
        ))
        .expect("a finite position is a point"),
    );
    source_tolerant.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(0.02).expect("positive finite tolerance");
    let report = validate_neutral(&source_tolerant).expect("validate the neutral model");
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.check == Check::GeometricConsistency),
        "document tolerance must qualify a small endpoint mismatch: {:?}",
        report.findings
    );

    let moved = ir.geometry.points[0].position().get();
    ir.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.check == Check::GeometricConsistency
                && f.severity == Severity::Error
                && f.entity.as_deref().is_some_and(|e| e.contains("edge"))),
        "displaced vertex must fail edge endpoint consistency, got: {:?}",
        report.findings
    );

    let curve = ir.geometry.edges[0]
        .curve()
        .cloned()
        .expect("cube edge curve");
    let procedural = procedural_curve! {
        id: ProceduralCurveId::mint("synthetic:cube:curve-cache#0").expect("valid identity"),
        definition: ProceduralCurveDefinition::Intersection {
            context: cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(std::array::from_fn(|_| cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide::new()), ir.geometry.edges[0].param_range().expect("cube edge range").get(), std::array::from_fn(|_| Vec::new())).unwrap(),
            asm: None,
            cache: None,
        },
        cache_fit_tolerance: Some(0.99),
    };
    ir.geometry
        .add_procedural_curve(&curve, procedural)
        .unwrap();
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.check == Check::GeometricConsistency
                && f.entity.as_deref() == Some("synthetic:cube:edge#0")),
        "cache tolerance below the endpoint mismatch must still fail"
    );

    ir.geometry.procedural_curves[0]
        .set_cache_fit_tolerance(Some(1.0))
        .unwrap();
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(
        !report
            .findings
            .iter()
            .any(|f| f.check == Check::GeometricConsistency
                && f.entity.as_deref() == Some("synthetic:cube:edge#0")),
        "curve mismatch within its cache fit tolerance must validate, got: {:?}",
        report.findings
    );
}

#[test]
fn an_edge_end_within_the_sum_of_tolerance_and_cache_fit_agrees() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let moved = ir.geometry.points[0].position().get();
    ir.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 0.025,
        ))
        .expect("a finite position is a point"),
    );
    ir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(0.02).expect("positive finite tolerance");
    let curve = ir.geometry.edges[0]
        .curve()
        .cloned()
        .expect("cube edge curve");
    let procedural = procedural_curve! {
        id: ProceduralCurveId::mint("synthetic:cube:curve-cache#0").expect("valid identity"),
        definition: ProceduralCurveDefinition::Intersection {
            context: cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(std::array::from_fn(|_| cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide::new()), ir.geometry.edges[0].param_range().expect("cube edge range").get(), std::array::from_fn(|_| Vec::new())).unwrap(),
            asm: None,
            cache: None,
        },
        cache_fit_tolerance: Some(0.01),
    };
    ir.geometry
        .add_procedural_curve(&curve, procedural)
        .unwrap();
    let edge_finding = |ir: &CadIr| {
        validate_neutral(ir)
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .any(|f| {
                f.check == Check::GeometricConsistency
                    && f.entity.as_deref() == Some("synthetic:cube:edge#0")
            })
    };
    assert!(!edge_finding(&ir));
    ir.geometry.procedural_curves[0]
        .set_cache_fit_tolerance(Some(0.004))
        .unwrap();
    assert!(edge_finding(&ir));
}

#[test]
fn pcurve_surface_mismatch_is_flagged() {
    let checked = |u_end: f64, v_end: f64, fit_tolerance: Option<f64>| {
        let mut ir = unit_cube().expect("valid unit cube fixture");
        ir.geometry
            .pcurves
            .push(cadmpeg_ir::geometry::pcurve::Pcurve {
                id: cadmpeg_ir::ids::PcurveId::mint("synthetic:cube:pcurve#0")
                    .expect("valid identity"),
                geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
                    nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        vec![
                            cadmpeg_ir::math::Point2::new(0.0, 0.0),
                            cadmpeg_ir::math::Point2::new(u_end, v_end),
                        ],
                        None,
                        false,
                    )
                    .unwrap(),
                },
                metadata: PcurveMetadata::general(
                    None,
                    None,
                    fit_tolerance.map(|value| {
                        cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(value).unwrap()
                    }),
                ),
            });
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| {
                coedge.id.as_str().contains("bottom")
                    && coedge.edge.as_str() == "synthetic:cube:edge#0"
            })
            .expect("bottom face uses edge #0");
        coedge.pcurves = vec![cadmpeg_ir::topology::PcurveUse::new(
            cadmpeg_ir::ids::PcurveId::mint("synthetic:cube:pcurve#0").expect("valid identity"),
        )];
        validate_neutral(&ir).expect("validate the neutral model")
    };

    let consistent = checked(10.0, 0.0, None);
    assert!(
        !consistent
            .findings
            .iter()
            .any(|f| f.check == Check::GeometricConsistency),
        "matching pcurve must validate, got: {:?}",
        consistent.findings
    );

    let inconsistent = checked(10.0, 5.0, Some(4.99));
    assert!(
        inconsistent
            .findings
            .iter()
            .any(|f| f.check == Check::GeometricConsistency
                && f.entity.as_deref().is_some_and(|e| e.contains("coedge"))),
        "off-surface-image pcurve must be flagged, got: {:?}",
        inconsistent.findings
    );
    let tolerance_qualified = checked(10.0, 5.0, Some(5.0));
    assert!(
        !tolerance_qualified
            .findings
            .iter()
            .any(|f| f.check == Check::GeometricConsistency),
        "pcurve mismatch within its fit tolerance must validate, got: {:?}",
        tolerance_qualified.findings
    );

    let mut procedural = unit_cube().expect("valid unit cube fixture");
    procedural
        .geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: cadmpeg_ir::ids::PcurveId::mint("synthetic:cube:pcurve#procedural")
                .expect("valid identity"),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
                nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![
                        cadmpeg_ir::math::Point2::new(0.0, 0.0),
                        cadmpeg_ir::math::Point2::new(10.0, 5.0),
                    ],
                    None,
                    false,
                )
                .unwrap(),
            },
            metadata: PcurveMetadata::default(),
        });
    let coedge = procedural
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| {
            coedge.id.as_str().contains("bottom") && coedge.edge.as_str() == "synthetic:cube:edge#0"
        })
        .expect("bottom face uses edge #0");
    coedge.pcurves = vec![cadmpeg_ir::topology::PcurveUse::new(
        cadmpeg_ir::ids::PcurveId::mint("synthetic:cube:pcurve#procedural")
            .expect("valid identity"),
    )];
    let owner_loop = coedge.owner_loop.clone();
    let surface = procedural
        .geometry
        .loops
        .iter()
        .find(|lp| lp.id == owner_loop)
        .and_then(|lp| {
            procedural
                .geometry
                .faces
                .iter()
                .find(|face| face.id == lp.face)
                .map(|face| face.surface.clone())
        })
        .expect("coedge owner face");
    let construction = procedural_surface! {
    id: ProceduralSurfaceId::mint("synthetic:cube:procedural-surface#0").expect("valid identity"),
    definition: ProceduralSurfaceDefinition::Revolution(cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(procedural.geometry.curves[0].id.clone(), (cadmpeg_ir::scalar::FinitePoint3::ZERO, cadmpeg_ir::scalar::UnitVector3::Z_AXIS), [0.0, std::f64::consts::TAU], None, Some([0.0, 1.0]), false, None).unwrap()),
        cache_fit_tolerance: Some(0.01),
        record_bounds: None,
    };
    procedural
        .geometry
        .add_procedural_surface(&surface, construction)
        .unwrap();
    let procedural_report = validate_neutral(&procedural).expect("validate the neutral model");
    assert!(
        !procedural_report
            .findings
            .iter()
            .any(|finding| finding.check == Check::GeometricConsistency),
        "procedural UVs must not be evaluated on the solved cache, got: {:?}",
        procedural_report.findings
    );
    procedural.geometry.procedural_surfaces[0].edit_definition(|definition| {
        *definition = ProceduralSurfaceDefinition::Exact(
            cadmpeg_ir::geometry::surface_payloads::ExactSurfacePayload::try_new(
                Some([[0.0, 1.0], [0.0, 1.0]]),
                None,
            )
            .unwrap(),
        );
    });
    let exact_report = validate_neutral(&procedural).expect("validate the neutral model");
    assert!(
        !exact_report
            .findings
            .iter()
            .any(|finding| finding.check == Check::GeometricConsistency),
        "exact procedural UVs must not be evaluated on the solved cache, got: {:?}",
        exact_report.findings
    );

    let mut negative_parameterization = unit_cube().expect("valid unit cube fixture");
    negative_parameterization
        .geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: cadmpeg_ir::ids::PcurveId::mint("synthetic:cube:pcurve#negative")
                .expect("valid identity"),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
                nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    1,
                    vec![-10.0, -10.0, 0.0, 0.0],
                    vec![
                        cadmpeg_ir::math::Point2::new(10.0, 0.0),
                        cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    ],
                    None,
                    false,
                )
                .unwrap(),
            },
            metadata: PcurveMetadata::default(),
        });
    let coedge = negative_parameterization
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| {
            coedge.id.as_str().contains("bottom") && coedge.edge.as_str() == "synthetic:cube:edge#0"
        })
        .expect("bottom face uses edge #0");
    coedge.pcurves = vec![cadmpeg_ir::topology::PcurveUse {
        parameter_range: Some(
            cadmpeg_ir::scalar::DirectedParameterRange::new([-10.0, 0.0]).unwrap(),
        ),
        ..cadmpeg_ir::topology::PcurveUse::new(
            cadmpeg_ir::ids::PcurveId::mint("synthetic:cube:pcurve#negative")
                .expect("valid identity"),
        )
    }];
    let ranged_coedge_id = coedge.id.clone();
    let negative =
        validate_neutral(&negative_parameterization).expect("validate the neutral model");
    assert!(
        !negative
            .findings
            .iter()
            .any(|finding| finding.check == Check::GeometricConsistency),
        "opposite-sign pcurve parameterization must validate, got: {:?}",
        negative.findings
    );

    let pcurve_use = &mut negative_parameterization
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| coedge.id == ranged_coedge_id)
        .expect("ranged coedge")
        .pcurves[0];
    pcurve_use.parameter_range =
        Some(cadmpeg_ir::scalar::DirectedParameterRange::new([-11.0, 0.0]).unwrap());
    let invalid_range =
        validate_neutral(&negative_parameterization).expect("validate the neutral model");
    assert!(invalid_range.findings.iter().any(|finding| {
        finding.check == Check::ParameterDomain
            && finding.rule.as_str()
                == "carriers_parameterization.coedge-pcurve-range-outside-carrier-domain"
    }));
}

mod edge_direction;
mod finding_admission;
mod index_admission;
mod overflowing_arms;

fn overflowing_plane() -> SurfaceGeometry {
    SurfaceGeometry::Solved(cadmpeg_ir::test_support::xy_plane_at(Point3::new(
        f64::MAX,
        0.0,
        0.0,
    )))
}

#[test]
fn a_support_side_whose_points_overflow_misses_its_contract_by_nan() {
    let mut ir = mapped_surface_curve([1.0e300, 2.0e300]);
    ir.geometry.surfaces[0].geometry = overflowing_plane();
    let mut findings = Vec::new();
    check_support(&ir, &mut findings);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(
        findings[0].message,
        "procedural support side 0 misses its endpoint distance contract by NaN"
    );
}

#[test]
fn a_coedge_pcurve_whose_mapped_points_overflow_misses_the_vertices_by_nan() {
    assert_bottom_pcurve_misses_by_nan(PcurveGeometry::Offset(
        cadmpeg_ir::geometry::pcurve::OffsetPcurve::try_new(
            -f64::MAX,
            Box::new(PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    Point2::new(f64::MAX, 0.0),
                    Point2::new(0.0, 1.0),
                )
                .unwrap(),
            )),
        )
        .unwrap(),
    ));
}

#[test]
fn unranged_nurbs_pcurve_on_unranged_edge_off_vertices_is_reported() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id.as_str() == "synthetic:cube:edge#0")
        .expect("edge #0");
    edge.set_param_range(None);
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: cadmpeg_ir::ids::PcurveId::mint("synthetic:cube:pcurve#off").unwrap(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point2::new(10.0, 10.0), Point2::new(20.0, 10.0)],
                    None,
                    false,
                )
                .unwrap(),
            },
            metadata: PcurveMetadata::default(),
        });
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| {
            coedge.id.as_str().contains("bottom") && coedge.edge.as_str() == "synthetic:cube:edge#0"
        })
        .expect("bottom face uses edge #0");
    let coedge_id = coedge.id.clone();
    coedge.pcurves = vec![cadmpeg_ir::topology::PcurveUse::new(
        cadmpeg_ir::ids::PcurveId::mint("synthetic:cube:pcurve#off").unwrap(),
    )];
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.check == Check::GeometricConsistency
                && f.entity.as_deref() == Some(coedge_id.as_str())),
        "unranged off-vertex NURBS pcurve must be flagged, got: {:?}",
        report.findings
    );
}

mod support_contract;
mod use_direction;
