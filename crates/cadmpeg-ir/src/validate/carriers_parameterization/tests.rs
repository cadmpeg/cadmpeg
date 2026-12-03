// SPDX-License-Identifier: Apache-2.0

use super::parameter_in_domain;
use crate::examples::unit_cube;
use crate::geometry::{pcurve::PcurveGeometry, CurveGeometry, SolvedCurveGeometry};
use crate::ids::{CurveId, UnknownId};
use crate::math::{Point3, Vector3};
use crate::report::check::Check;
use crate::test_support::make_first_face_surface_unknown;
use crate::unknown::NativeUnknownRecord;
use crate::validate::validate_neutral;
use cadmpeg_core::serde_erase::json;

#[test]
fn parameter_domain_accepts_serialization_rounding_at_a_boundary() {
    let lower = 0.1_f64;
    let upper = std::f64::consts::TAU;
    let one_ulp_below_lower = f64::from_bits(lower.to_bits() - 1);
    let one_ulp_above_upper = f64::from_bits(upper.to_bits() + 1);

    assert!(parameter_in_domain(one_ulp_below_lower, [lower, upper]));
    assert!(parameter_in_domain(one_ulp_above_upper, [lower, upper]));
    assert!(!parameter_in_domain(lower - 1.0e-8, [lower, upper]));
    assert!(!parameter_in_domain(upper + 1.0e-8, [lower, upper]));
}

#[test]
fn face_on_unknown_surface_validates_clean() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    // Preserve a raw record and point the unknown surface at it.
    let rec = UnknownId::mint("synthetic:cube:unknown#0").expect("valid identity");
    ir.set_native_unknowns(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        "synthetic",
        &[NativeUnknownRecord {
            id: rec.clone(),
            links: Vec::new(),
        }],
    )
    .unwrap();
    make_first_face_surface_unknown(&mut ir, Some(rec));

    crate::examples::add_document_root(&mut ir);
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert!(
        report.is_ok(),
        "a face on an unknown surface is legal, got: {:?}",
        report.findings
    );
    // The face and its topology stay in the graph.
    assert_eq!(ir.geometry.faces.len(), 6);
    // The situation is surfaced as a count.
    assert_eq!(
        report.entity_counts.get("surfaces_unknown_geometry"),
        Some(&1)
    );
}

#[test]
fn unknown_surface_without_record_is_legal() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    make_first_face_surface_unknown(&mut ir, None);
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert!(
        report.is_ok(),
        "an unknown surface need not preserve bytes, got: {:?}",
        report.findings
    );
    assert_eq!(
        report.entity_counts.get("surfaces_unknown_geometry"),
        Some(&1)
    );
}

#[test]
fn unknown_surface_dangling_record_is_flagged() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    // Link a record id that is not in the unknowns arena.
    make_first_face_surface_unknown(
        &mut ir,
        Some(UnknownId::mint("test:model:entity#missing").expect("valid identity")),
    );
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert!(report.findings.iter().any(|finding| {
        finding.check == Check::ReferentialIntegrity
            && finding
                .message
                .contains("missing unknown record `test:model:entity#missing`")
    }));
}

#[test]
fn orphan_carrier_is_flagged() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let mut orphan = ir.geometry.curves[0].clone();
    orphan.id = CurveId::mint("test:model:entity#zz:orphan").expect("valid identity");
    ir.geometry.curves.push(orphan);
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::CarrierReachability));
}

#[test]
fn malformed_unknown_does_not_erase_another_records_carrier_link() {
    let mut ir = unit_cube().unwrap();
    let mut carrier = ir.geometry.curves[0].clone();
    carrier.id = CurveId::mint("test:model:curve#native-only").unwrap();
    let carrier_id = carrier.id.as_str().to_owned();
    ir.geometry.curves.push(carrier);
    ir.finalize();
    let mut wire = json::to_value(&ir).unwrap();
    wire["native"] = cadmpeg_core::json!({"test": {"unknowns": [
        {"id": "test:source:unknown#good", "links": [carrier_id]},
        {"id": "test:source:unknown#malformed", "links": [null]}
    ]}});
    let parsed = crate::CadIr::from_json(&wire.to_string()).unwrap();
    let findings = validate_neutral(&parsed, Vec::new())
        .expect("validate the neutral model")
        .findings;
    assert!(findings
        .iter()
        .any(|finding| finding.check == Check::NativeLinks
            && finding.entity.as_deref() == Some("test:source:unknown#malformed")));
    assert!(
        !findings
            .iter()
            .any(|finding| finding.check == Check::CarrierReachability
                && finding.entity.as_deref() == Some(carrier_id.as_str())),
        "{findings:?}"
    );

    wire["native"]["test"]["unknowns"][0]["links"] = cadmpeg_core::json!([]);
    let orphan = crate::CadIr::from_json(&wire.to_string()).unwrap();
    assert!(validate_neutral(&orphan, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::CarrierReachability
            && finding.entity.as_deref() == Some(carrier_id.as_str())));
}

#[test]
fn periodic_curve_parameter_domain_is_checked() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let curve_id = ir.geometry.edges[0].curve().cloned().unwrap();
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        crate::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    ));
    ir.geometry.edges[0].carrier =
        crate::topology::EdgeCarrier::new(ir.geometry.edges[0].curve().cloned(), Some([0.0, 7.0]))
            .unwrap();
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ParameterDomain));

    ir.geometry.edges[0].carrier = crate::topology::EdgeCarrier::new(
        ir.geometry.edges[0].curve().cloned(),
        Some([-std::f64::consts::PI, std::f64::consts::PI]),
    )
    .unwrap();
    assert!(!validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ParameterDomain));
}

#[test]
fn periodic_nurbs_rejects_an_edge_wider_than_its_large_finite_period() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let curve_id = ir.geometry.edges[0].curve().cloned().unwrap();
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        crate::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, f64::MAX, f64::MAX],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            true,
        )
        .unwrap(),
    ));
    ir.geometry.edges[0].carrier =
        crate::topology::EdgeCarrier::new(Some(curve_id), Some([-f64::MAX, f64::MAX])).unwrap();
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ParameterDomain));
}

fn nurbs_pcurve_leaf() -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: crate::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                crate::math::Point2::new(0.0, 0.0),
                crate::math::Point2::new(1.0, 1.0),
            ],
            None,
            false,
        )
        .unwrap(),
    }
}

fn placed_pcurve(placements: usize) -> Result<PcurveGeometry, &'static str> {
    let mut geometry = nurbs_pcurve_leaf();
    for _ in 0..placements {
        geometry = PcurveGeometry::Transformed(crate::geometry::pcurve::PlacedPcurve::try_new(
            Box::new(geometry),
            crate::transform::Transform2::identity(),
        )?);
    }
    Ok(geometry)
}

#[test]
fn pcurve_bounded_domain_requirement_stops_at_the_admitted_nesting_depth() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_recursion_depth =
        cadmpeg_core::decode::u64_from_index(crate::geometry::MAX_GEOMETRY_NESTING + 1);
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let accepted = placed_pcurve(crate::geometry::MAX_GEOMETRY_NESTING).expect("admitted nesting");
    assert!(super::pcurve_requires_bounded_domain(&ctx, &accepted).unwrap());

    // Constructor admission also rejects a carrier beyond the inline bound.
    assert_eq!(
        placed_pcurve(crate::geometry::MAX_GEOMETRY_NESTING + 1),
        Err("PlacedPcurve.basis nests past the admitted inline basis depth")
    );
}

fn trimmed_over_the_nurbs_leaf() -> PcurveGeometry {
    PcurveGeometry::Trimmed(
        crate::geometry::pcurve::TrimmedPcurve::try_new(
            [0.25, 0.75],
            true,
            Box::new(nurbs_pcurve_leaf()),
        )
        .unwrap(),
    )
}

fn offset_over_the_nurbs_leaf() -> PcurveGeometry {
    PcurveGeometry::Offset(
        crate::geometry::pcurve::OffsetPcurve::try_new(0.5, Box::new(nurbs_pcurve_leaf())).unwrap(),
    )
}

/// A unit cube whose bottom coedge uses one nested pcurve over `range`.
fn cube_with_one_coedge_pcurve(
    geometry: PcurveGeometry,
    range: [f64; 2],
) -> crate::document::CadIr {
    let id = crate::ids::PcurveId::mint("synthetic:cube:pcurve#nested").expect("valid identity");
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.geometry.pcurves.push(crate::geometry::pcurve::Pcurve {
        id: id.clone(),
        geometry,
        metadata: crate::geometry::pcurve::PcurveMetadata::default(),
    });
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| {
            coedge.id.as_str().contains("bottom") && coedge.edge.as_str() == "synthetic:cube:edge#0"
        })
        .expect("bottom face uses edge #0");
    coedge.pcurves = vec![crate::topology::PcurveUse {
        pcurve: id,
        isoparametric: None,
        parameter_range: Some(
            crate::geometry::procedural_curves::DirectedParameterRange::new(range).unwrap(),
        ),
    }];
    ir
}

fn coedge_pcurve_range_reported(ir: &crate::document::CadIr) -> bool {
    validate_neutral(ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| {
            finding.check == Check::ParameterDomain
                && finding.message.contains("coedge pcurve range")
        })
}

#[test]
fn a_coedge_range_outside_a_trimmed_pcurve_interval_is_out_of_domain() {
    assert!(!coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
        trimmed_over_the_nurbs_leaf(),
        [0.25, 0.75]
    )));
    assert!(coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
        trimmed_over_the_nurbs_leaf(),
        [0.0, 1.0]
    )));
}

#[test]
fn a_coedge_range_outside_an_offset_pcurve_basis_domain_is_out_of_domain() {
    assert!(!coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
        offset_over_the_nurbs_leaf(),
        [0.0, 1.0]
    )));
    assert!(coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
        offset_over_the_nurbs_leaf(),
        [0.0, 2.0]
    )));
}

#[test]
fn non_boundary_pcurve_uses_keep_carrier_domain_checks() {
    use crate::topology::{FaceEdgeUse, FaceWireUse, NonBoundaryRole, UseOrientation};

    for (geometry, range, expected) in [
        (trimmed_over_the_nurbs_leaf(), [0.25, 0.75], false),
        (trimmed_over_the_nurbs_leaf(), [0.0, 1.0], true),
        (offset_over_the_nurbs_leaf(), [0.0, 1.0], false),
        (offset_over_the_nurbs_leaf(), [0.0, 2.0], true),
        (undomained_nurbs_pcurve_leaf(), [0.0, 1.0], true),
    ] {
        let mut ir = cube_with_one_coedge_pcurve(geometry, range);
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| !coedge.pcurves.is_empty())
            .unwrap();
        let owner_loop = coedge.owner_loop.clone();
        let edge = coedge.edge.clone();
        let pcurves = std::mem::take(&mut coedge.pcurves);
        let face_id = ir
            .geometry
            .loops
            .iter()
            .find(|loop_| loop_.id == owner_loop)
            .unwrap()
            .face
            .clone();
        let face = ir
            .geometry
            .faces
            .iter_mut()
            .find(|face| face.id == face_id)
            .unwrap();
        face.non_boundary_wires.push(FaceWireUse {
            source_order: 1,
            orientation: UseOrientation::Internal,
            boundary_loop: None,
            edges: vec![FaceEdgeUse {
                edge,
                role: NonBoundaryRole::Internal,
                orientation: UseOrientation::Forward,
                source_order: 0,
                pcurves,
            }],
        });
        let report = validate_neutral(&ir, Vec::new()).unwrap();
        let reported = report.findings.iter().any(|finding| {
            finding.check == Check::ParameterDomain
                && finding.message.contains("face edge-use pcurve range")
        });
        assert_eq!(reported, expected, "range {range:?}");
    }
}

/// A NURBS pcurve whose knot vector states no evaluable interval: the
/// degree-th knot and the pole-count-th knot are equal, so
/// `nurbs_pcurve_parameter_domain` answers `None`.
fn undomained_nurbs_pcurve_leaf() -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: crate::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 0.0, 0.0],
            vec![
                crate::math::Point2::new(0.0, 0.0),
                crate::math::Point2::new(1.0, 1.0),
            ],
            None,
            false,
        )
        .unwrap(),
    }
}

fn line_pcurve_leaf() -> PcurveGeometry {
    PcurveGeometry::Line(
        crate::geometry::pcurve::LinePcurve::try_new(
            crate::math::Point2::new(0.0, 0.0),
            crate::math::Point2::new(1.0, 1.0),
        )
        .unwrap(),
    )
}

fn degenerate_trim_over(basis: PcurveGeometry) -> PcurveGeometry {
    PcurveGeometry::Trimmed(
        crate::geometry::pcurve::TrimmedPcurve::try_new([0.5, 0.5], true, Box::new(basis)).unwrap(),
    )
}

fn offset_over(basis: PcurveGeometry) -> PcurveGeometry {
    PcurveGeometry::Offset(
        crate::geometry::pcurve::OffsetPcurve::try_new(0.5, Box::new(basis)).unwrap(),
    )
}

#[test]
fn a_bare_nurbs_pcurve_with_no_domain_requires_one() {
    assert!(coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
        undomained_nurbs_pcurve_leaf(),
        [0.0, 1.0]
    )));
}

#[test]
fn a_trim_and_an_offset_inherit_the_basis_bounded_domain_requirement() {
    // The basis states no domain and must: the same NURBS reported bare is
    // reported under a degenerate trim and under an offset.
    assert!(coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
        degenerate_trim_over(undomained_nurbs_pcurve_leaf()),
        [0.0, 1.0]
    )));
    assert!(coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
        offset_over(undomained_nurbs_pcurve_leaf()),
        [0.0, 1.0]
    )));

    // A line states no domain and needs none, so neither wrapper over it
    // requires one.
    assert!(!coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
        degenerate_trim_over(line_pcurve_leaf()),
        [0.0, 1.0]
    )));
    assert!(!coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
        offset_over(line_pcurve_leaf()),
        [0.0, 1.0]
    )));
}

#[test]
fn numerical_audit_parameter_domain_roundoff_is_relative_to_width() {
    for d in [1., 1e-16] {
        assert!(super::parameter_in_domain(0., [0., d]));
        assert!(super::parameter_in_domain(d, [0., d]));
        assert!(!super::parameter_in_domain(2. * d, [0., d]));
    }
}

#[test]
fn pcurve_requires_bounded_domain_preserves_session_depth_refusals() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    let geometry = placed_pcurve(2).unwrap();
    for (cap, held_frame) in [(0, false), (2, false), (2, true)] {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = cap;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let guard = held_frame.then(|| ctx.enter_nested_limit("caller frame").unwrap());
        let limit = super::pcurve_requires_bounded_domain(&ctx, &geometry).unwrap_err();
        assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
        assert_eq!(limit.limit, cap);
        assert_eq!(limit.used, cap);
        assert_eq!(limit.additional, 1);
        assert_eq!(limit.operation, "pcurve bounded domain nesting");
        drop(guard);
        assert!(
            matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(original)) if original == limit)
        );
    }
}

#[test]
fn carrier_law_walk_preserves_first_later_and_active_session_refusals() {
    use crate::geometry::laws::LawExpression;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    let expression: LawExpression = LawExpression::Algebraic {
        operator: "outer".into(),
        operands: vec![LawExpression::Algebraic {
            operator: "inner".into(),
            operands: vec![LawExpression::Null {}],
        }],
    };
    for (dimension, cap, active) in [
        (ResourceDimension::RecursionDepth, 0, false),
        (ResourceDimension::RecursionDepth, 2, false),
        (ResourceDimension::RecursionDepth, 2, true),
    ] {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        match dimension {
            ResourceDimension::RecursionDepth => policy.limits.max_recursion_depth = cap,
            _ => panic!("test dimension"),
        }
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut index = super::BorrowedIdentities::new();
        let caller = if active {
            Some(ctx.enter_nested("carrier law caller").unwrap())
        } else {
            None
        };
        let Err(CodecError::ResourceLimit(limit)) =
            super::collect_law_curves(&expression, &mut index, &ctx)
        else {
            panic!("law walk must refuse");
        };
        assert_eq!(limit.dimension, dimension);
        assert_eq!(
            limit.operation,
            if dimension == ResourceDimension::RecursionDepth {
                "carrier law nesting"
            } else {
                "carrier law visit"
            }
        );
        assert!(index.identities().next().is_none());
        drop(caller);
        drop(index);
        assert!(
            matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(original)) if original == limit)
        );
    }
}

#[test]
fn carrier_reachability_follows_composite_segments_through_cycles_and_repeats() {
    use crate::geometry::{CompositeCurveSegment, CompositeCurveTransition};
    let mut ir = unit_cube().unwrap();
    let root = ir.geometry.curves[0].id.clone();
    let mut first = ir.geometry.curves[0].clone();
    first.id = "test:model:curve#first".try_into().unwrap();
    first.source_object = None;
    let mut second = first.clone();
    second.id = "test:model:curve#second".try_into().unwrap();
    let segment = |curve| CompositeCurveSegment {
        curve,
        same_sense: true,
        transition: CompositeCurveTransition::Discontinuous,
    };
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Composite {
        segments: vec![
            segment(first.id.clone()),
            segment(first.id.clone()),
            segment(second.id.clone()),
        ]
        .try_into()
        .unwrap(),
        self_intersect: None,
    });
    first.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Composite {
        segments: vec![segment(root)].try_into().unwrap(),
        self_intersect: None,
    });
    second.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Composite {
        segments: vec![segment(first.id.clone())].try_into().unwrap(),
        self_intersect: None,
    });
    ir.geometry.curves.extend([first, second]);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut findings = Vec::new();
    super::check_carrier_reachability(
        &ctx,
        crate::native::view::NativeView::new(&ir, None),
        &ir.geometry,
        &mut findings,
    )
    .unwrap();
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn carrier_reachability_preserves_orphan_arena_order() {
    let mut ir = unit_cube().unwrap();
    let mut surface = ir.geometry.surfaces[0].clone();
    surface.id = "test:model:surface#orphan".try_into().unwrap();
    surface.source_object = None;
    ir.geometry.surfaces.push(surface);
    let mut curve = ir.geometry.curves[0].clone();
    curve.id = "test:model:curve#orphan".try_into().unwrap();
    curve.source_object = None;
    ir.geometry.curves.push(curve);
    ir.geometry.pcurves.push(crate::geometry::pcurve::Pcurve {
        id: "test:model:pcurve#orphan".try_into().unwrap(),
        geometry: line_pcurve_leaf(),
        metadata: crate::geometry::pcurve::PcurveMetadata::default(),
    });
    let mut point = ir.geometry.points[0].clone();
    point.id = "test:model:point#orphan".try_into().unwrap();
    point.source_object = None;
    ir.geometry.points.push(point);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut findings = Vec::new();
    super::check_carrier_reachability(
        &ctx,
        crate::native::view::NativeView::new(&ir, None),
        &ir.geometry,
        &mut findings,
    )
    .unwrap();
    assert_eq!(findings.len(), 4);
    for (finding, kind) in findings.iter().zip(["surface", "curve", "pcurve", "point"]) {
        assert_eq!(finding.check, Check::CarrierReachability);
        assert_eq!(finding.severity, crate::report::Severity::Error);
        assert_eq!(
            finding.entity.as_deref(),
            Some(format!("test:model:{kind}#orphan").as_str())
        );
        assert_eq!(finding.message, format!("orphan {kind} carrier"));
    }
}

/// The `ParameterDomain` messages on the first edge after it states `range`
/// on a subset of local span 1 whose carrier holds `cache`.
fn subset_edge_domain_findings(range: [f64; 2], cache: Option<SolvedCurveGeometry>) -> Vec<String> {
    use crate::geometry::analytic::LineCurve;
    use crate::geometry::curve_payloads::SubsetCurveConstruction;
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::{Curve, ProceduralCurve};
    use crate::ids::ProceduralCurveId;
    use crate::topology::ParameterInterval;

    let mut ir = unit_cube().unwrap();
    let root = CurveId::mint("test:model:curve#root").unwrap();
    ir.geometry.curves.push(Curve {
        id: root.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    let edge = ir.geometry.edges[0].clone();
    let curve = edge.curve().unwrap().clone();
    let construction = ProceduralCurveId::mint("test:model:construction#subset").unwrap();
    ir.geometry
        .curves
        .iter_mut()
        .find(|item| item.id == curve)
        .unwrap()
        .geometry = CurveGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::Subset(
                    SubsetCurveConstruction::try_new(root, [2.0, 3.0], true, None).unwrap(),
                ),
            ),
        )
        .unwrap();
    ir.geometry
        .curves
        .iter_mut()
        .find(|item| item.id == curve)
        .unwrap()
        .geometry = CurveGeometry::Procedural {
        construction,
        cache,
    };
    ir.geometry.edges[0].set_param_range(Some(ParameterInterval::new(range).unwrap()));
    let edge = ir.geometry.edges[0].id.clone();
    validate_neutral(&ir, Vec::new())
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::ParameterDomain
                && finding.entity.as_deref() == Some(edge.as_str())
        })
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn an_edge_on_a_subset_curve_stays_in_the_local_domain() {
    assert!(subset_edge_domain_findings([0.0, 1.0], None).is_empty());
    assert!(!subset_edge_domain_findings([2.0, 3.0], None).is_empty());
}

#[test]
fn a_subset_edge_past_its_local_domain_and_its_cache_has_one_finding() {
    assert!(subset_edge_domain_findings([0.0, 1.0], Some(unit_line_nurbs(false))).is_empty());
    let findings = subset_edge_domain_findings([0.0, 1.5], Some(unit_line_nurbs(false)));
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0].contains("outside the local domain [0, 1] of its subset curve"),
        "{findings:?}"
    );
}

#[test]
fn periodic_pcurve_ranges_accept_one_unwrapped_period_and_reject_longer_uses() {
    use crate::geometry::pcurve::{OffsetPcurve, PcurveNurbs, PlacedPcurve, TrimmedPcurve};
    use crate::math::Point2;
    for (period, range) in [
        (
            0.005_123_231_207_432_89,
            [0.002_564_023_778_11, 0.007_687_254_985_543],
        ),
        (
            0.005_118_414_858_650_36,
            [0.002_559_207_429_328, 0.007_677_622_287_978],
        ),
    ] {
        let geometry = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 0.5 * period, period, period],
                vec![
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                    Point2::new(0.0, 0.0),
                ],
                None,
                true,
            )
            .unwrap(),
        };
        let placed = PcurveGeometry::Transformed(
            PlacedPcurve::try_new(
                Box::new(geometry.clone()),
                crate::transform::Transform2::identity(),
            )
            .unwrap(),
        );
        let offset =
            PcurveGeometry::Offset(OffsetPcurve::try_new(0.1, Box::new(placed.clone())).unwrap());
        for carrier in [geometry.clone(), placed, offset] {
            assert!(!coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
                carrier.clone(),
                range
            )));
            assert!(!coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
                carrier.clone(),
                [range[1], range[0]]
            )));
            assert!(coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
                carrier,
                [range[0], range[0] + 1.01 * period]
            )));
        }
        let trimmed = PcurveGeometry::Trimmed(
            TrimmedPcurve::try_new([0.4 * period, 0.6 * period], true, Box::new(geometry)).unwrap(),
        );
        assert!(!coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
            trimmed.clone(),
            [0.4 * period, 0.6 * period]
        )));
        assert!(coedge_pcurve_range_reported(&cube_with_one_coedge_pcurve(
            trimmed, range
        )));
    }
}

#[test]
fn periodic_pcurve_range_span_comparison_handles_width_overflow() {
    let domain = [-f64::MAX, f64::MAX];
    assert!(super::periodic_pcurve_range_in_domain(
        domain[0], domain[1], domain
    ));
    assert!(super::periodic_pcurve_range_in_domain(
        domain[1], domain[0], domain
    ));
    assert!(!super::periodic_pcurve_range_in_domain(
        -f64::MAX,
        f64::MAX,
        [0.0, f64::MAX]
    ));
}

fn use_curve_on_a_line_nurbs(knot_end: f64, range: [f64; 2], periodic: bool) -> Vec<String> {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let curve_id = ir.geometry.edges[0].curve().cloned().unwrap();
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        crate::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, knot_end, knot_end],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            periodic,
        )
        .unwrap(),
    ));
    ir.geometry.coedges[0].use_curve = Some(crate::topology::CoedgeUseCurve {
        curve: curve_id,
        parameter_range: crate::topology::ParameterInterval::new(range).unwrap(),
    });
    validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::ParameterDomain && finding.message.contains("coedge use-curve")
        })
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn use_curve_range_admits_roundoff_relative_to_the_knot_domain() {
    assert!(use_curve_on_a_line_nurbs(1.0e3, [0.0, 1.0e3 + 1.0e-10], false).is_empty());
    assert!(use_curve_on_a_line_nurbs(1.0e3, [-1.0e-7, 1.0e3], false).is_empty());
    let findings = use_curve_on_a_line_nurbs(1.0e3, [0.0, 1.0e3 + 1.0e-3], false);
    assert_eq!(findings.len(), 1);
    assert!(findings[0].contains("is outside its carrier domain"));
}

#[test]
fn use_curve_on_a_periodic_carrier_may_cross_the_seam() {
    assert!(use_curve_on_a_line_nurbs(1.0e3, [900.0, 1.1e3], true).is_empty());
    assert_eq!(
        use_curve_on_a_line_nurbs(1.0e3, [0.0, 1.5e3], true).len(),
        1
    );
}

#[test]
fn use_curve_on_a_procedural_carrier_with_no_cache_has_no_domain_finding() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let curve_id = ir.geometry.edges[0].curve().cloned().unwrap();
    let construction =
        crate::ids::ProceduralCurveId::mint("test:model:construction#use-curve").unwrap();
    ir.geometry
        .procedural_curves
        .push(crate::geometry::ProceduralCurve::new(
            construction.clone(),
            crate::geometry::procedural_curves::ProceduralCurveDefinition::Exact { cache: None },
        ));
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry = CurveGeometry::Procedural {
        construction,
        cache: None,
    };
    ir.geometry.coedges[0].use_curve = Some(crate::topology::CoedgeUseCurve {
        curve: curve_id,
        parameter_range: crate::topology::ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    assert!(!validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.message.contains("coedge use-curve")));
}

/// The `ParameterDomain` messages on the first edge and the first coedge
/// after both state `range` on `geometry`.
fn range_domain_findings(geometry: CurveGeometry, range: [f64; 2]) -> Vec<String> {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let curve_id = ir.geometry.edges[0].curve().cloned().unwrap();
    if let Some(construction) = geometry.procedural_construction() {
        ir.geometry
            .procedural_curves
            .push(crate::geometry::ProceduralCurve::new(
                construction.clone(),
                crate::geometry::procedural_curves::ProceduralCurveDefinition::Exact {
                    cache: None,
                },
            ));
    }
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry = geometry;
    let interval = crate::topology::ParameterInterval::new(range).unwrap();
    ir.geometry.edges[0].set_param_range(Some(interval));
    ir.geometry.coedges[0].use_curve = Some(crate::topology::CoedgeUseCurve {
        curve: curve_id,
        parameter_range: interval,
    });
    let entities = [
        ir.geometry.edges[0].id.as_str().to_owned(),
        ir.geometry.coedges[0].id.as_str().to_owned(),
    ];
    validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::ParameterDomain
                && finding
                    .entity
                    .as_ref()
                    .is_some_and(|entity| entities.contains(entity))
        })
        .map(|finding| finding.message)
        .collect()
}

fn unit_line_nurbs(periodic: bool) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Nurbs(
        crate::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            periodic,
        )
        .unwrap(),
    )
}

fn cached(cache: SolvedCurveGeometry) -> CurveGeometry {
    CurveGeometry::Procedural {
        construction: crate::ids::ProceduralCurveId::mint("test:model:construction#cached")
            .unwrap(),
        cache: Some(cache),
    }
}

#[test]
fn a_range_past_a_procedural_carriers_nurbs_cache_is_out_of_domain() {
    assert!(range_domain_findings(cached(unit_line_nurbs(false)), [0.0, 1.0]).is_empty());
    let findings = range_domain_findings(cached(unit_line_nurbs(false)), [0.0, 2.0]);
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(findings
        .iter()
        .any(|message| message.contains("edge parameter range")));
    assert!(findings
        .iter()
        .any(|message| message.contains("coedge use-curve range [0, 2]")));
}

#[test]
fn a_range_on_a_periodic_cache_may_wrap_one_period() {
    assert!(range_domain_findings(cached(unit_line_nurbs(true)), [0.9, 1.1]).is_empty());
    assert_eq!(
        range_domain_findings(cached(unit_line_nurbs(true)), [0.0, 1.5]).len(),
        2
    );
}

#[test]
fn a_range_past_a_placed_curves_basis_domain_is_out_of_domain() {
    let placed = |basis| {
        CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
            crate::geometry::PlacedCurve::try_new(
                Box::new(basis),
                crate::transform::Transform::affine([
                    [1.0, 0.0, 0.0, 5.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .unwrap(),
            )
            .unwrap(),
        ))
    };
    assert!(range_domain_findings(placed(unit_line_nurbs(false)), [0.25, 0.75]).is_empty());
    assert_eq!(
        range_domain_findings(placed(unit_line_nurbs(false)), [-0.5, 0.75]).len(),
        2
    );
}

#[test]
fn a_range_past_a_polylines_sample_parameters_is_out_of_domain() {
    use crate::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
    let points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
    ];
    let indexed = || {
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(
            PolylineCurve::new(
                PolylineSamples::Unparameterized {
                    points: points.clone().try_into().unwrap(),
                },
                0.0,
            )
            .unwrap(),
        ))
    };
    let descending = || {
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(
            PolylineCurve::new(
                PolylineSamples::Parameterized {
                    vertices: points
                        .iter()
                        .zip([4.0, 2.0, 0.0])
                        .map(|(point, parameter)| PolylineVertex {
                            parameter,
                            point: *point,
                        })
                        .collect::<Vec<_>>()
                        .try_into()
                        .unwrap(),
                },
                0.0,
            )
            .unwrap(),
        ))
    };
    assert!(range_domain_findings(indexed(), [0.0, 2.0]).is_empty());
    assert_eq!(range_domain_findings(indexed(), [0.0, 3.0]).len(), 2);
    assert!(range_domain_findings(descending(), [0.0, 4.0]).is_empty());
    assert_eq!(range_domain_findings(descending(), [-1.0, 4.0]).len(), 2);
}
