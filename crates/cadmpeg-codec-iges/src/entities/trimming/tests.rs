// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_lookups::{coedge_by_id, face_by_id};
use crate::test_support::test_owned::owned_spec;
use crate::test_support::{
    assert_resolution_bracket, code_count, decode, mentions, reported_count, reports_text,
    source_tag,
};
use std::io::Cursor;

use cadmpeg_core::decode::DecodeArena;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::topology::Vertex;
use cadmpeg_ir::CadIr;

use super::cluster_boundary_positions;
use super::coordinate_quantum;
use super::linear_boundary_relationship_is_valid;
use super::linear_boundary_rings;
use super::pcurve_within_declared_bounds;
use super::BoundarySpace;
use super::BoundarySurfaceKind;
use super::BoundaryVertexClusterError;
use super::BoundaryVertexCreationError;
use super::FaceTolerancePolicy;
use super::LinearBoundaryGeometry;
use crate::loss::IgesLossCode;
use crate::test_support::test_cards::fixed_ascii_with_global;
use crate::test_support::test_curves_and_surfaces::closed_ring_linear_nurbs_parameters;
use crate::test_support::test_curves_and_surfaces::planar_nurbs_parameters;
use crate::test_support::test_drawing_and_trimming::explicit_cylinder_seam_file;
use crate::test_support::test_drawing_and_trimming::explicit_multi_pcurve_loop_file;
use crate::test_support::test_drawing_and_trimming::explicit_multi_pcurve_loop_file_with_first_pcurve;
use crate::test_support::test_drawing_and_trimming::independent_boundary_entities_file;
use crate::test_support::test_drawing_and_trimming::multi_pcurve_boundary_file;
use crate::test_support::test_drawing_and_trimming::multi_pcurve_boundary_file_with_first_pcurve;
use crate::test_support::test_drawing_and_trimming::parameter_domain_trimmed_surface_file;
use crate::test_support::test_drawing_and_trimming::subrange_nurbs_surface_boundary_file;
use crate::test_support::test_drawing_and_trimming::subrange_nurbs_surface_boundary_file_with_pcurve;
use crate::test_support::test_drawing_and_trimming::subrange_nurbs_surface_boundary_file_with_source_precision;
use crate::test_support::test_drawing_and_trimming::subrange_nurbs_surfaces_sharing_pcurve_file;
use crate::test_support::test_drawing_and_trimming::trimmed_plane_with_boundaries;
use crate::test_support::test_drawing_and_trimming::trimmed_plane_with_boundaries_and_inner;
use crate::test_support::test_drawing_and_trimming::trimmed_plane_with_inner_loop_and_outer_pcurve;
use crate::test_support::test_owned::owned_test_file;
use crate::test_support::test_owned::OwnedTestEntity;
use crate::test_support::test_solids_and_structure::parametrically_bounded_plane_file;
use crate::IgesCodec;

const EPS_BOUNDARY_ENDPOINT_MATCH: f64 = 1.0e-9;

#[test]
fn decode_skips_a_boundary_over_its_endpoint_cluster_limit() {
    let cluster_limit = 16;
    let segment_count = cluster_limit / 2 + 1;
    let mut entities = Vec::new();
    entities.push(OwnedTestEntity::new(
        108,
        0,
        "PLANE",
        "00010000",
        "108,0,0,1,0,0,0,0,0,0;",
    ));
    let last = u32::try_from(segment_count - 1).expect("segment count fits a directory pointer");
    for index in 0..last {
        entities.push(OwnedTestEntity::new(
            110,
            0,
            "EDGE",
            "00010000",
            format!("110,{index},0,0,{},0,0;", index + 1),
        ));
    }
    entities.push(OwnedTestEntity::new(
        110,
        0,
        "EDGE",
        "00010000",
        format!("110,{last},0,0,0,0,0;"),
    ));
    let mut boundary = format!("141,0,1,1,{segment_count}");
    for index in 0..segment_count {
        let sequence =
            3 + u32::try_from(index).expect("segment index fits a directory pointer") * 2;
        boundary.push(',');
        boundary.push_str(&sequence.to_string());
        boundary.push_str(",1,0");
    }
    boundary.push(';');
    let boundary_sequence = 3 + u32::try_from(segment_count).expect("count fits") * 2;
    entities.push(OwnedTestEntity::new(
        141, 0, "BOUNDARY", "00010000", boundary,
    ));
    entities.push(OwnedTestEntity::new(
        143,
        0,
        "BOUNDED",
        "00000000",
        format!("143,0,1,1,{boundary_sequence};"),
    ));

    let decoded = crate::reader::decode_with_test_limits(
        &owned_test_file(&entities),
        &DecodeOptions::default(),
        crate::reader::DecodeLimits::with_projection(crate::entities::geometry::ProjectionLimits {
            boundary_cluster_endpoints: cluster_limit,
            ..crate::entities::geometry::ProjectionLimits::DEFAULT
        }),
    )
    .unwrap();

    assert!(decoded.ir().geometry.faces.is_empty());
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss.message.contains(&format!(
                "endpoint clustering is limited to {cluster_limit}"
            ))
    }));
}

#[test]
fn decode_skips_a_trimmed_face_whose_linear_boundary_exceeds_the_pair_budget() {
    let entities = [
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            126,
            0,
            "RING",
            "00010000",
            closed_ring_linear_nurbs_parameters(9),
        ),
        OwnedTestEntity::new(142, 0, "ONSURF", "00010000", "142,0,1,0,3,2;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,5;"),
    ];

    let decoded = crate::reader::decode_with_test_limits(
        &owned_test_file(&entities),
        &DecodeOptions::default(),
        crate::reader::DecodeLimits::with_projection(crate::entities::geometry::ProjectionLimits {
            planar_point_pairs: 80,
            ..crate::entities::geometry::ProjectionLimits::DEFAULT
        }),
    )
    .unwrap();

    assert!(decoded.ir().geometry.faces.is_empty());
    assert!(
        decoded.report().losses.iter().any(|loss| {
            crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
                && loss.message.contains("linear boundary points")
                && loss.message.contains("MAX_PLANAR_POINT_PAIRS")
        }),
        "{:#?}",
        decoded.report().losses
    );
}

#[test]
fn decode_reports_a_pcurve_support_check_over_the_blend_limit() {
    let last = 255 + 1025 - 1;
    let pcurve = planar_nurbs_parameters(255, 1025, true, |index| {
        if index == 0 || index == last {
            [0.2, 0.2]
        } else {
            [0.1, 0.5]
        }
    });
    for (preference, face_kept) in [(2, true), (3, false)] {
        let result = decode(subrange_nurbs_surface_boundary_file_with_pcurve(
            preference, &pcurve,
        ));
        let losses = &result.report().losses;
        assert_eq!(
            result
                .ir()
                .geometry
                .faces
                .iter()
                .any(|face| face.id.as_str() == "iges:model:face#D9"),
            face_kept,
            "{losses:#?}"
        );
        assert!(
            losses.iter().any(|loss| {
                crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
                    && loss.message.contains("MAX_BEZIER_BLENDS")
            }),
            "{losses:#?}"
        );
        assert!(!losses.iter().any(|loss| crate::test_support::reports(
            loss,
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        )));
        if face_kept {
            let coedge = coedge_by_id(result.ir(), "iges:model:coedge#D9:0:0");
            assert!(coedge.pcurves.is_empty());
        }
    }
}

#[test]
fn decode_checks_a_pcurve_shared_by_many_faces_like_a_single_reference() {
    let last = 3 + 4 - 1;
    let pcurve = planar_nurbs_parameters(3, 4, true, |index| {
        if index == 0 || index == last {
            [0.2, 0.2]
        } else {
            [0.5, 0.5]
        }
    });
    let decode = |faces| {
        super::SUPPORT_BOUNDS_CHECKS.with(|checks| checks.set(0));
        let result = decode(subrange_nurbs_surfaces_sharing_pcurve_file(
            2, &pcurve, faces,
        ));
        (
            result,
            super::SUPPORT_BOUNDS_CHECKS.with(std::cell::Cell::get),
        )
    };
    let face_losses = |result: &cadmpeg_ir::codec::DecodeResult, sequence: usize| {
        let tag = format!("directory_entry:D{sequence}");
        let mut messages = result
            .report()
            .losses
            .iter()
            .filter(|loss| source_tag(loss) == Some(tag.as_str()))
            .map(|loss| format!("{:?} {}", loss.code, loss.message))
            .collect::<Vec<_>>();
        messages.sort();
        messages
    };
    let (single, single_checks) = decode(1);
    assert!(single_checks > 0);
    let expected = face_losses(&single, 9);
    assert!(
        single
            .ir()
            .geometry
            .faces
            .iter()
            .any(|face| face.id.as_str() == "iges:model:face#D9"),
        "{:#?}",
        single.report().losses
    );

    let faces = 3;
    let (shared, shared_checks) = decode(faces);
    assert_eq!(shared_checks, single_checks);
    for face in 0..faces {
        let sequence = 9 + 2 * face;
        assert!(
            shared
                .ir()
                .geometry
                .faces
                .iter()
                .any(|candidate| candidate.id.as_str() == format!("iges:model:face#D{sequence}")),
            "face D{sequence}: {:#?}",
            shared.report().losses
        );
        assert_eq!(face_losses(&shared, sequence), expected);
    }
}

fn nurbs_pcurve(degree: u32, knots: Vec<f64>, points: Vec<Point2>) -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(degree, knots, points, None, false)
            .expect("valid test pcurve"),
    }
}

#[test]
fn pcurve_bounds_keep_a_wide_finite_knot_span() {
    let geometry = nurbs_pcurve(
        1,
        vec![-f64::MAX, -f64::MAX, f64::MAX, f64::MAX],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)],
    );
    assert!(pcurve_within_declared_bounds(
        &geometry,
        [-f64::MAX, f64::MAX],
        Some([Some(0.0), Some(1.0), Some(0.0), Some(1.0)]),
        [false, false],
    ));
}

#[test]
fn pcurve_bounds_use_the_active_nurbs_subrange() {
    let geometry = nurbs_pcurve(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
    );
    let bounds = Some([Some(0.2), Some(0.8), None, None]);

    assert!(pcurve_within_declared_bounds(
        &geometry,
        [0.2, 0.8],
        bounds,
        [false, false]
    ));
    assert!(!pcurve_within_declared_bounds(
        &geometry,
        [0.0, 1.0],
        bounds,
        [false, false]
    ));
}

#[test]
fn pcurve_bounds_handle_a_full_multiplicity_internal_knot() {
    let geometry = nurbs_pcurve(
        2,
        vec![0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0],
        vec![
            Point2::new(2.0, 0.0),
            Point2::new(2.0, 0.0),
            Point2::new(2.0, 0.0),
            Point2::new(0.2, 0.0),
            Point2::new(0.3, 0.0),
            Point2::new(0.4, 0.0),
        ],
    );
    let bounds = Some([Some(0.0), Some(1.0), None, None]);

    assert!(pcurve_within_declared_bounds(
        &geometry,
        [0.5, 1.0],
        bounds,
        [false, false]
    ));
    assert!(!pcurve_within_declared_bounds(
        &geometry,
        [0.0, 0.5],
        bounds,
        [false, false]
    ));
}

#[test]
fn pcurve_bounds_keep_partial_domains_and_periodic_seams() {
    let geometry = nurbs_pcurve(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.5, 0.3), Point2::new(0.5, 2.0)],
    );

    assert!(pcurve_within_declared_bounds(
        &geometry,
        [0.0, 1.0],
        Some([Some(0.0), Some(1.0), None, None]),
        [false, false]
    ));
    assert!(pcurve_within_declared_bounds(
        &geometry,
        [0.0, 1.0],
        Some([Some(0.0), Some(1.0), Some(0.0), Some(1.0)]),
        [false, true]
    ));
    assert!(pcurve_within_declared_bounds(
        &geometry,
        [0.0, 1.0],
        None,
        [false, false]
    ));
}

#[test]
fn decode_reports_an_out_of_domain_alternate_for_model_preferred_type_142() {
    let result = decode(subrange_nurbs_surface_boundary_file(2));
    let _face = face_by_id(result.ir(), "iges:model:face#D9");
    assert!(
        code_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ) > 0
    );
    let coedge = coedge_by_id(result.ir(), "iges:model:coedge#D9:0:0");
    assert!(coedge.pcurves.is_empty());
}

#[test]
fn the_model_curve_on_the_support_replaces_an_out_of_domain_parameter_curve() {
    for preference in [0, 1, 3] {
        let result = decode(subrange_nurbs_surface_boundary_file(preference));
        assert_eq!(result.ir().geometry.faces.len(), 1);
        assert!(
            code_count(
                result.report(),
                IgesLossCode::BoundaryPcurveOutsideSupportDomain
            ) > 0
        );
        let coedge = coedge_by_id(result.ir(), "iges:model:coedge#D9:0:0");
        assert!(coedge.pcurves.is_empty());
        let validation =
            cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the model");
        assert!(validation.is_ok(), "{:#?}", validation.findings);
    }
}

#[test]
fn decode_admits_pcurve_whose_source_intervals_reach_support_bounds() {
    let result = decode(subrange_nurbs_surface_boundary_file_with_source_precision());
    let _face = face_by_id(result.ir(), "iges:model:face#D9");
    assert_eq!(
        code_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0
    );
    let coedge = coedge_by_id(result.ir(), "iges:model:coedge#D9:0:0");
    assert_eq!(coedge.pcurves.len(), 1);
}

#[test]
fn boundary_vertex_clustering_uses_canonical_representatives() {
    let points = [
        Point3::new(10.25, 0.0, 0.0),
        Point3::new(0.5, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(0.0, 0.0, 0.0),
    ];
    let clusters = cluster_boundary_positions(
        &points.map(|point| cadmpeg_ir::scalar::FinitePoint3::new(point).unwrap()),
        cadmpeg_ir::scalar::PositiveReal::new(1.0).unwrap(),
    )
    .unwrap();

    assert_eq!(
        clusters
            .iter()
            .map(|cluster| cluster.representative)
            .collect::<Vec<_>>(),
        vec![Point3::new(10.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)]
    );
}

#[test]
fn face_tolerance_policy_separates_declared_and_coordinate_bounds() {
    let global = crate::test_support::parse_global(
        &crate::card::scan(&fixed_ascii_with_global(
            b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,3,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;",
        ))
        .unwrap(),
    )
    .unwrap()
    .0
    .length_context()
    .unwrap();
    let points = [Point3::new(100.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)];
    let policy = FaceTolerancePolicy::from_global(&global, points.into_iter());

    assert!((global.minimum_resolution_mm() - 0.001).abs() <= f64::EPSILON * 64.0);
    assert!((coordinate_quantum(&global, points.into_iter()) - 1.0).abs() <= f64::EPSILON);
    assert!((policy.topology_sewing - 1.0).abs() <= f64::EPSILON);
}

#[test]
fn boundary_edge_selection_uses_the_unique_pcurve_endpoint_match() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let curve_id = CurveId::mint("test:model:curve#curve").expect("identity grammar");
    let surface_id = SurfaceId::mint("test:model:surface#surface").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    let candidates = [
        Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("test:model:vertex#wrong-start").expect("identity grammar"),
                VertexId::mint("test:model:vertex#wrong-end").expect("identity grammar"),
            )),
            ..Edge::new(
                EdgeId::mint("test:model:edge#wrong-occurrence").expect("identity grammar"),
                cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id.clone()), Some([1.0, 2.0]))
                    .unwrap(),
            )
        },
        Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("test:model:vertex#matching-start").expect("identity grammar"),
                VertexId::mint("test:model:vertex#matching-end").expect("identity grammar"),
            )),
            ..Edge::new(
                EdgeId::mint("test:model:edge#matching-occurrence").expect("identity grammar"),
                cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some([0.0, 2.0])).unwrap(),
            )
        },
    ];
    ir.geometry.points.extend([
        Point::new(
            PointId::mint("test:model:point#wrong-point-start").expect("identity grammar"),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(10.0, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
        Point::new(
            PointId::mint("test:model:point#wrong-point-end").expect("identity grammar"),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(11.0, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
        Point::new(
            PointId::mint("test:model:point#matching-point-start").expect("identity grammar"),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
        Point::new(
            PointId::mint("test:model:point#matching-point-end").expect("identity grammar"),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(2.0, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
    ]);
    ir.geometry.vertices.extend([
        Vertex::new(
            VertexId::mint("test:model:vertex#wrong-start").expect("identity grammar"),
            PointId::mint("test:model:point#wrong-point-start").expect("identity grammar"),
        ),
        Vertex::new(
            VertexId::mint("test:model:vertex#wrong-end").expect("identity grammar"),
            PointId::mint("test:model:point#wrong-point-end").expect("identity grammar"),
        ),
        Vertex::new(
            VertexId::mint("test:model:vertex#matching-start").expect("identity grammar"),
            PointId::mint("test:model:point#matching-point-start").expect("identity grammar"),
        ),
        Vertex::new(
            VertexId::mint("test:model:vertex#matching-end").expect("identity grammar"),
            PointId::mint("test:model:point#matching-point-end").expect("identity grammar"),
        ),
    ]);

    let pcurves = vec![(
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(2.0, 0.0),
            )
            .unwrap(),
        ),
        [0.0, 1.0],
    )];
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    assert!(!crate::test_support::with_service_context(
        &[],
        |ctx| super::edge_range_matches_curve(
            ctx,
            &candidates[0],
            &index,
            [Point3::new(10.0, 0.0, 0.0), Point3::new(11.0, 0.0, 0.0)],
            EPS_BOUNDARY_ENDPOINT_MATCH,
        )
    )
    .unwrap());
    assert!(
        crate::test_support::with_service_context(&[], |ctx| super::edge_range_matches_curve(
            ctx,
            &candidates[1],
            &index,
            [Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
            EPS_BOUNDARY_ENDPOINT_MATCH,
        ))
        .unwrap()
    );
    let (selected, start, end, pcurve_direction) = super::select_boundary_edge(
        &[&candidates[0], &candidates[1]],
        &index,
        super::BoundaryMatch {
            surface_id: &surface_id,
            pcurves: &pcurves,
            sense: Sense::Forward,
            tolerance: EPS_BOUNDARY_ENDPOINT_MATCH,
            pcurve_tolerance: EPS_BOUNDARY_ENDPOINT_MATCH,
            parameter_curves_authoritative: true,
            reversal: super::PairedSegmentReversal::None,
        },
        &ctx,
    )
    .expect("unique pcurve-compatible edge");
    assert_eq!(selected.id.as_str(), "test:model:edge#matching-occurrence");
    assert_eq!(start, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(end, Point3::new(2.0, 0.0, 0.0));
    assert_eq!(pcurve_direction, super::PcurveDirection::Traversal);

    let duplicate = |name: &str, range| Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("test:model:vertex#matching-start").expect("identity grammar"),
            VertexId::mint("test:model:vertex#matching-end").expect("identity grammar"),
        )),
        ..Edge::new(
            EdgeId::mint(format!("test:model:edge#{name}")).expect("identity grammar"),
            cadmpeg_ir::topology::EdgeCarrier::new(
                Some(CurveId::mint("test:model:curve#curve").expect("identity grammar")),
                Some(range),
            )
            .unwrap(),
        )
    };
    let select = |duplicate: &Edge| {
        super::select_boundary_edge(
            &[&candidates[0], &candidates[1], duplicate],
            &index,
            super::BoundaryMatch {
                surface_id: &surface_id,
                pcurves: &[],
                sense: Sense::Forward,
                tolerance: EPS_BOUNDARY_ENDPOINT_MATCH,
                pcurve_tolerance: EPS_BOUNDARY_ENDPOINT_MATCH,
                parameter_curves_authoritative: false,
                reversal: super::PairedSegmentReversal::None,
            },
            &ctx,
        )
        .map(|(selected, ..)| selected.id.clone())
    };
    assert_eq!(
        select(&duplicate("same-range", [0.0, 2.0])).expect("one range"),
        candidates[1].id
    );
    assert!(matches!(
        select(&duplicate(
            "other-range",
            [0.0, 2.0 + 0.5 * EPS_BOUNDARY_ENDPOINT_MATCH]
        )),
        Err(super::BoundaryEdgeSelectionError::Ambiguous)
    ));
}

#[test]
fn mapped_pcurve_ends_keep_the_resource_refusal_of_the_surface() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let surface_id = SurfaceId::mint("test:model:surface#placed").expect("identity grammar");
    let plane = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
            cadmpeg_ir::geometry::PlacedSurface::try_new(
                Box::new(SolvedSurfaceGeometry::Plane(plane)),
                cadmpeg_ir::transform::Transform::identity(),
            )
            .unwrap(),
        )),
    ));
    let line = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        )
        .unwrap(),
    );
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    assert!(matches!(
        super::mapped_pcurve_ends(&index, &surface_id, &(line, [0.0, 1.0]), 1.0e-3, &ctx),
        Err(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
    ));
}

#[test]
fn a_reversed_closed_boundary_takes_the_direction_of_its_pcurve() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let curve_id = CurveId::mint("test:model:curve#circle").expect("identity grammar");
    let surface_id = SurfaceId::mint("test:model:surface#plane").expect("identity grammar");
    let (normal, u_axis) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                u_axis,
            )
            .unwrap(),
        )),
    ));
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                u_axis,
                2.0,
            )
            .unwrap(),
        )),
    ));
    let vertex = VertexId::mint("test:model:vertex#seam").expect("identity grammar");
    let edge = Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
        ..Edge::new(
            EdgeId::mint("test:model:edge#circle").expect("identity grammar"),
            cadmpeg_ir::topology::EdgeCarrier::new(
                Some(curve_id),
                Some([0.0, std::f64::consts::TAU]),
            )
            .unwrap(),
        )
    };
    let seam = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(2.0, 0.0, 0.0)).unwrap();
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    for (v_axis, expected) in [
        (1.0, super::PcurveDirection::ModelCurve),
        (-1.0, super::PcurveDirection::Traversal),
    ] {
        let pcurve = PcurveGeometry::Circle(
            cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, v_axis),
                2.0,
            )
            .unwrap(),
        );
        let (_, _, _, direction) = super::select_boundary_edge_from_resolved(
            vec![(&edge, seam, seam)],
            &index,
            super::BoundaryMatch {
                surface_id: &surface_id,
                pcurves: &[(pcurve, [0.0, std::f64::consts::TAU])],
                sense: Sense::Reversed,
                tolerance: EPS_BOUNDARY_ENDPOINT_MATCH,
                pcurve_tolerance: EPS_BOUNDARY_ENDPOINT_MATCH,
                parameter_curves_authoritative: true,
                reversal: super::PairedSegmentReversal::None,
            },
            &ctx,
        )
        .expect("the closed edge agrees with its pcurve");
        assert_eq!(direction, expected, "v axis {v_axis}");
    }
}

#[test]
fn nearly_closed_open_edge_probes_the_interior_before_trusting_nearer_endpoints() {
    use std::f64::consts::TAU;

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut ir = CadIr::empty();
    let surface_id = SurfaceId::mint("test:model:surface#plane").expect("identity grammar");
    let (normal, u_axis) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                u_axis,
            )
            .unwrap(),
        )),
    ));
    let radius = 5.0_f64;
    let curve_id = CurveId::mint("test:model:curve#circle").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                u_axis,
                radius,
            )
            .unwrap(),
        )),
    ));
    let edge_range = [0.0, TAU - 1.0e-6 / radius];
    let v_start = VertexId::mint("test:model:vertex#start").expect("identity grammar");
    let v_end = VertexId::mint("test:model:vertex#end").expect("identity grammar");
    let edge = Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(v_start, v_end)),
        ..Edge::new(
            EdgeId::mint("test:model:edge#open").expect("identity grammar"),
            cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some(edge_range)).unwrap(),
        )
    };
    let start = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(radius, 0.0, 0.0)).unwrap();
    let end = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(
        radius * edge_range[1].cos(),
        radius * edge_range[1].sin(),
        0.0,
    ))
    .unwrap();
    let pcurve = PcurveGeometry::Circle(
        cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            radius,
        )
        .unwrap(),
    );
    let pcurve_range = [-0.9e-6 / radius, TAU + 0.1e-6 / radius];
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    let (_, _, _, direction) = super::select_boundary_edge_from_resolved(
        vec![(&edge, start, end)],
        &index,
        super::BoundaryMatch {
            surface_id: &surface_id,
            pcurves: &[(pcurve, pcurve_range)],
            sense: Sense::Reversed,
            tolerance: 1.0e-7,
            pcurve_tolerance: 1.0e-5,
            parameter_curves_authoritative: true,
            reversal: super::PairedSegmentReversal::None,
        },
        &ctx,
    )
    .expect("interior probe selects forward direction over nearer reversed endpoints");
    assert_eq!(direction, super::PcurveDirection::ModelCurve);
}

#[test]
fn decode_preserves_parameter_domain_as_implicit_outer_boundary() {
    for parameters in ["144,1,0,0,0;", "144,1,0,0,;", "144,1,0,0;"] {
        let result = decode(parameter_domain_trimmed_surface_file(parameters));
        let face = result
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id.as_str() == "iges:model:face#D3")
            .unwrap_or_else(|| {
                panic!(
                    "parameters={parameters} losses={:#?}",
                    result.report().losses
                )
            });
        assert!(face.loops.stated().next().is_none());
        assert!(matches!(
            face.loops,
            cadmpeg_ir::topology::FaceLoops::Unspecified { .. }
        ));
        assert!(
            result.report().losses.is_empty(),
            "parameters={parameters} losses={:#?}",
            result.report().losses
        );
        let validation = cadmpeg_check::validate::validate_neutral(result.ir())
            .expect("validate the neutral model");
        assert!(validation.is_ok(), "{:#?}", validation.findings);
    }
}

#[test]
fn a_trimmed_cylinder_with_no_boundary_is_a_partial_face_with_no_loop() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(116, 0, "ORIGIN", "00010000", "116,0,0,0,0;"),
        OwnedTestEntity::new(123, 0, "AXIS", "00010000", "123,0,0,1;"),
        OwnedTestEntity::new(192, 0, "CYLINDER", "00010000", "192,1,3,10;"),
        OwnedTestEntity::new(144, 0, "DOMAIN", "00000000", "144,5,0,0,0;"),
    ]);
    let result = decode(bytes);
    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "iges:model:face#D7")
        .unwrap_or_else(|| panic!("losses={:#?}", result.report().losses));
    assert_eq!(
        face.loops,
        cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops: Vec::new() }
    );
    let unstated: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::TopologyFaceBoundaryUnstated.kind())
        .collect();
    assert_eq!(unstated.len(), 1, "{:#?}", result.report().losses);
    assert!(unstated[0].message.contains("a cylinder"));
    assert!(unstated[0]
        .message
        .split_whitespace()
        .any(|word| word == face.id.as_str()));
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(
        !validation.findings.iter().any(|finding| finding
            .rule
            .to_string()
            .starts_with("topology.loopless-face")),
        "{:#?}",
        validation.findings
    );
}

#[test]
fn decode_rejects_a_nonzero_implicit_outer_boundary_pointer() {
    let result = decode(parameter_domain_trimmed_surface_file("144,1,0,0,3;"));
    assert!(mentions(
        result.report(),
        "outer-boundary pointer is neither zero nor omitted"
    ));
}

#[test]
fn decode_retains_inner_boundaries_after_an_omitted_outer_pointer() {
    let result = decode(trimmed_plane_with_boundaries(
        "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        "144,1,0,1,,13;",
    ));
    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "iges:model:face#D15")
        .unwrap_or_else(|| panic!("losses={:#?}", result.report().losses));
    assert_eq!(face.loops.stated().count(), 1);
    let loop_ = result
        .ir()
        .geometry
        .loops
        .iter()
        .find(|loop_| Some(&loop_.id) == face.loops.stated().next())
        .unwrap();
    assert_eq!(
        result
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id == loop_.face)
            .map(|face| face.loop_role(&loop_.id))
            .unwrap_or_default(),
        cadmpeg_ir::topology::LoopBoundaryRole::Unspecified
    );
    assert!(matches!(
        face.loops,
        cadmpeg_ir::topology::FaceLoops::Unspecified { .. }
    ));
    assert_eq!(
        face.surface.as_str(),
        "iges:model:surface#D15:implicit-outer"
    );
    let procedural = result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|surface| {
            result.ir().geometry.procedural_surface_owner(&surface.id) == Some(&face.surface)
        })
        .unwrap();
    match procedural.definition() {
        ProceduralSurfaceDefinition::CurveBounded {
            support,
            boundaries,
            boundary_pcurves,
            implicit_outer,
        } => {
            assert_eq!(support.as_str(), "iges:model:surface#D1");
            assert_eq!(
                boundaries,
                &[CurveId::mint("iges:model:curve#D9").expect("identity grammar")]
            );
            assert_eq!(
                boundary_pcurves,
                &[PcurveId::mint("iges:model:pcurve#D15:0:0:0").expect("identity grammar")]
            );
            assert!(*implicit_outer);
        }
        definition => panic!("unexpected implicit-domain definition: {definition:?}"),
    }
}

#[test]
fn linear_boundary_relationship_rejects_a_self_intersecting_outer_boundary() {
    let candidates = [Some(LinearBoundaryGeometry::Parameter(vec![
        [0.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
        [1.0, 0.0],
        [0.0, 0.0],
    ]))];
    let rings = linear_boundary_rings(&candidates, BoundarySpace::Parameter).unwrap();
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));

    assert_eq!(
        linear_boundary_relationship_is_valid(
            rings.as_deref(),
            BoundarySurfaceKind::Trimmed,
            true,
            &plane,
            None,
            [false, false],
        ),
        Some(false)
    );
}

#[test]
fn decode_rejects_a_linear_type_144_inner_boundary_outside_the_outer() {
    let result = decode(trimmed_plane_with_boundaries_and_inner(
        "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        "106,1,5,0,0.75,0.25,1.25,0.25,1.25,0.75,0.75,0.75,0.75,0.25;",
        "144,1,1,1,7,13;",
    ));

    assert!(!result
        .ir()
        .geometry
        .faces
        .iter()
        .any(|face| face.id.as_str() == "iges:model:face#D15"));
    assert!(reports_text(
        result.report(),
        IgesLossCode::GeometryNotProjected,
        "trimmed-surface boundary loops are not simple"
    ));
}

#[test]
fn decode_rejects_a_trimmed_surface_pointer_to_a_non_type_142_entity() {
    let result = decode(trimmed_plane_with_boundaries(
        "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        "144,1,1,1,5,13;",
    ));
    assert!(!result
        .ir()
        .geometry
        .faces
        .iter()
        .any(|face| face.id.as_str() == "iges:model:face#D15"));
    assert!(reported_count(result.report(), IgesLossCode::GeometryNotProjected) > 0);
}

#[test]
fn decode_rejects_a_bounded_surface_pointer_to_a_non_type_141_entity() {
    let source = String::from_utf8(parametrically_bounded_plane_file()).unwrap();
    let source = source.replace("143,1,1,1,7;", "143,1,1,1,5;");
    let result = decode(source.into_bytes());
    assert!(!result
        .ir()
        .geometry
        .faces
        .iter()
        .any(|face| face.id.as_str() == "iges:model:face#D9"));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)));
}

#[test]
fn decode_does_not_blame_a_boundary_for_its_owning_surface_failure() {
    let result = decode(independent_boundary_entities_file(true));
    assert_eq!(
        result.report().losses.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    crate::test_support::assert_given_up(&result.report().losses[0], ("entity", 13));
    assert!(crate::test_support::reports(
        &result.report().losses[0],
        IgesLossCode::GeometryNotProjected
    ));
    assert!(result.report().losses[0]
        .message
        .contains("IGES entity type 144 form 0"));
    assert!(result.report().losses[0]
        .message
        .contains("boundary definition names a different support surface"));
}

#[test]
fn decode_brackets_curve_on_surface_carrier_agreement_by_resolution_and_boundary_size() {
    for (shift, decoded, apart) in [
        ("0.000999", true, 0),
        ("0.001001", true, 1),
        ("0.01", false, 0),
    ] {
        let shifted_one = 1.0 + shift.parse::<f64>().unwrap();
        let shifted_outer =
            format!("106,1,5,0,{shift},0,{shifted_one},0,{shifted_one},1,{shift},1,{shift},0;");
        let result = decode(trimmed_plane_with_inner_loop_and_outer_pcurve(
            &shifted_outer,
        ));
        let holds_carrier = result
            .ir()
            .geometry
            .faces
            .iter()
            .any(|face| face.id.as_str() == "iges:model:face#D15");
        assert_resolution_bracket(
            &result,
            holds_carrier,
            "carriers disagree beyond the minimum resolution",
            decoded,
            shift,
        );
        assert_eq!(
            reported_count(result.report(), IgesLossCode::BoundaryCurvesApart),
            apart,
            "{shift}"
        );
    }
}

#[test]
fn decode_uses_model_curve_when_type_142_prefers_it() {
    let shifted_outer = "106,1,5,0,0.1,0,1.1,0,1.1,1,0.1,1,0.1,0;";
    let mut bytes = trimmed_plane_with_inner_loop_and_outer_pcurve(shifted_outer);
    let original = b"142,0,1,5,3,3;";
    let start = bytes
        .windows(original.len())
        .position(|window| window == original)
        .expect("outer Type 142 record");
    bytes[start + original.len() - 2] = b'2';
    let result = decode(bytes);

    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "iges:model:face#D15")
        .expect("model-preferred trimmed face");
    let outer_loop = result
        .ir()
        .geometry
        .loops
        .iter()
        .find(|loop_| Some(&loop_.id) == face.loops.stated().next())
        .expect("outer loop");
    assert!(outer_loop.coedges().iter().all(|id| result
        .ir()
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id == *id)
        .is_some_and(|coedge| coedge.pcurves.is_empty())));
    let losses = &result.report().losses;
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, IgesLossCode::BoundaryPcurveDisagrees.kind());
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_retains_agreeing_pcurves_when_type_141_prefers_model_curves() {
    let mut bytes = multi_pcurve_boundary_file();
    let original = b"141,1,3,";
    let start = bytes
        .windows(original.len())
        .position(|window| window == original)
        .expect("Type 141 record");
    bytes[start + 6] = b'1';
    let result = decode(bytes);

    let coedge = coedge_by_id(result.ir(), "iges:model:coedge#D11:0:0");
    assert_eq!(coedge.pcurves.len(), 2);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_brackets_type_141_pcurve_agreement_by_resolution_and_boundary_size() {
    for (shift, decoded, apart) in [
        ("0.000999", true, 0),
        ("0.001001", true, 1),
        ("0.01", false, 0),
    ] {
        let shifted = format!("126,1,1,1,0,1,0,0,0,1,1,1,1,{shift},0,0,1,1,0,0,1,0,0,1;");
        let result = decode(multi_pcurve_boundary_file_with_first_pcurve(&shifted));
        let holds_carrier = result
            .ir()
            .geometry
            .bodies
            .iter()
            .any(|body| body.id.as_str() == "iges:model:body#D11");
        assert_resolution_bracket(
            &result,
            holds_carrier,
            "curve-on-surface carriers disagree beyond the minimum resolution",
            decoded,
            shift,
        );
        assert_eq!(
            reported_count(result.report(), IgesLossCode::BoundaryCurvesApart),
            apart,
            "{shift}"
        );
    }
}

#[test]
fn decode_preserves_two_uses_and_periodic_images_of_a_cylinder_seam() {
    let result = decode(explicit_cylinder_seam_file());
    let loop_ = result
        .ir()
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id.as_str() == "iges:model:loop#D21:D17")
        .unwrap();
    assert_eq!(loop_.coedges().len(), 2);
    let coedges = loop_
        .coedges()
        .iter()
        .map(|id| {
            result
                .ir()
                .geometry
                .coedges
                .iter()
                .find(|coedge| coedge.id == *id)
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(coedges[0].edge, coedges[1].edge);
    assert_ne!(coedges[0].sense, coedges[1].sense);
    assert_eq!(coedges[0].radial_next, coedges[1].id);
    assert_eq!(coedges[1].radial_next, coedges[0].id);
    let seam_u = coedges
        .iter()
        .map(|coedge| {
            let pcurve = result
                .ir()
                .geometry
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == coedge.pcurves[0].pcurve)
                .unwrap();
            cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &pcurve.geometry,
                0.0,
            )
            .unwrap()
            .u
        })
        .collect::<Vec<_>>();
    assert!((seam_u[0] - 0.0).abs() < 1.0e-12);
    assert!((seam_u[1] - std::f64::consts::TAU).abs() < 1.0e-12);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_preserves_ordered_loop_pcurve_collection_and_isoparametric_flags() {
    let result = decode(explicit_multi_pcurve_loop_file());
    let coedge = coedge_by_id(result.ir(), "iges:model:coedge#D27:D23:0");
    assert_eq!(coedge.pcurves.len(), 2);
    assert_eq!(coedge.pcurves[0].isoparametric, Some(true));
    assert_eq!(coedge.pcurves[1].isoparametric, Some(false));
    assert!(coedge.pcurves[0].pcurve.as_str().ends_with(":0:0"));
    assert!(coedge.pcurves[1].pcurve.as_str().ends_with(":0:1"));
    let loop_ = result
        .ir()
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id.as_str() == "iges:model:loop#D27:D23")
        .unwrap();
    let [vertex_use] = loop_.anchored_vertex_uses() else {
        panic!("edge loop retains one anchored vertex use");
    };
    assert_eq!(vertex_use.vertex.as_str(), "iges:model:vertex#D27:D15:2");
    assert_eq!(vertex_use.after, coedge.id);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_brackets_explicit_loop_pcurve_agreement_at_the_global_resolution() {
    for (shift, decoded) in [("0.000999", true), ("0.001001", false)] {
        let shifted = format!("126,1,1,1,0,1,0,0,0,1,1,1,1,{shift},0,0,0.5,0,0,0,1,0,0,1;");
        let result = decode(explicit_multi_pcurve_loop_file_with_first_pcurve(&shifted));
        let holds_carrier = result
            .ir()
            .geometry
            .bodies
            .iter()
            .any(|body| body.id.as_str() == "iges:model:body#D27");
        assert_resolution_bracket(
            &result,
            holds_carrier,
            "loop edge-use pcurves disagree with the edge vertices",
            decoded,
            shift,
        );
    }
}

mod bounded_sheets;

mod boundary_direction;

mod boundary_sense;

#[test]
fn boundary_clustering_chain_uses_no_call_stack_depth() {
    let m = 256_u32;
    let points: Vec<_> = (0..=m)
        .map(|i| f64::from(i) * 1.5)
        .chain((0..m).rev().map(|i| f64::from(i) * 1.5 + 0.75))
        .map(|x| cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap())
        .collect();
    assert!(matches!(
        cluster_boundary_positions(&points, cadmpeg_ir::scalar::PositiveReal::new(1.0).unwrap()),
        Err(BoundaryVertexCreationError::Cluster(
            BoundaryVertexClusterError::NonTransitive
        ))
    ));
}

mod parameter_preference;

mod pcurve_admission;

#[test]
fn source_control_interval_fallback_projects_the_trimmed_face() {
    let bytes = crate::test_support::test_drawing_and_trimming::subrange_nurbs_surface_boundary_file_with_source_precision_outside_nominal();
    let result = IgesCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    assert!(result
        .ir()
        .geometry
        .faces
        .iter()
        .any(|face| face.id.as_str() == "iges:model:face#D9"));
}

#[test]
fn a_trimmed_face_on_a_surface_over_the_pole_limit_is_dropped_with_the_surface() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let boundary = "106,1,5,0,0.2,0.2,0.2,0.8,0.8,0.8,0.8,0.2,0.2,0.2;";
    let entity = |entity_type, form, label: &str, status, parameters: &str| {
        OwnedTestEntity::new(entity_type, form, label, status, parameters)
    };
    let bytes = owned_test_file(&[
        entity(
            128,
            0,
            "SURFACE",
            "00010000",
            "128,1000,1000,1,1,0,0,1,0,0;",
        ),
        entity(106, 63, "MODEL", "00010000", boundary),
        entity(106, 63, "PCURVE", "00010500", boundary),
        entity(142, 0, "ONSURF", "00010000", "142,0,1,5,3,3;"),
        entity(144, 0, "TRIMMED", "00000000", "144,1,1,0,7;"),
    ]);

    let result = decode(bytes);

    crate::test_support::assert_gives_up(result.report(), &[("entity", 1)]);
    let given_up = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
        .unwrap();
    assert!(
        given_up.message.contains("surface pole count exceeds"),
        "{}",
        given_up.message
    );
    let dropped = given_up
        .message
        .split("dropped=[")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .unwrap_or_default();
    assert_eq!(dropped, "iges:model:face#D9", "{}", given_up.message);
    assert!(result.ir().geometry.faces.is_empty());
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| cadmpeg_ir::unknown::part::needs(loss).is_some()));
}

mod lone_edge;
mod parallel;
mod sewing;

#[test]
fn boundary_vertex_clustering_rejects_non_transitive_tolerance_neighborhoods() {
    let points = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(0.75, 0.0, 0.0),
        Point3::new(1.5, 0.0, 0.0),
    ];

    assert!(matches!(
        cluster_boundary_positions(
            &points.map(|point| cadmpeg_ir::scalar::FinitePoint3::new(point).unwrap()),
            cadmpeg_ir::scalar::PositiveReal::new(1.0).unwrap(),
        ),
        Err(BoundaryVertexCreationError::Cluster(
            BoundaryVertexClusterError::NonTransitive
        ))
    ));
}

#[test]
fn a_boundary_that_crosses_itself_is_refused_with_a_joint_within_the_resolution() {
    for joint in ["1,1", "1.0005,1"] {
        let result = decode(owned_spec(&format!(
            "PLANE@00010000 108,0,0,1,0,0,0,0,0,0;
EDGE1@00010000 110,0,0,0,1,1,0;
EDGE2@00010000 110,{joint},0,1,0,0;
EDGE3@00010000 110,1,0,0,0,1,0;
EDGE4@00010000 110,0,1,0,0,0,0;
BOUNDARY@00010000 141,0,1,1,4,3,1,0,5,1,0,7,1,0,9,1,0;
BOUNDED 143,0,1,1,11;"
        )));
        assert!(result.ir().geometry.faces.is_empty(), "{joint}");
        assert!(
            reports_text(
                result.report(),
                IgesLossCode::GeometryNotProjected,
                "boundary loop is not a simple closed carrier"
            ),
            "{joint}: {:#?}",
            result.report().losses
        );
    }
}

#[test]
fn pcurve_coincidence_refines_spans_whose_endpoints_touch_beyond_the_bound() {
    use super::{pcurve_excess_is_coincident, DeclaredInterval, HullRefinement};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::index::ModelIndex;

    let surface_id = SurfaceId::mint("iges:model:surface#D1").expect("surface id");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 100.0, 0.0)],
                        vec![Point3::new(100.0, 0.0, 0.0), Point3::new(100.0, 100.0, 0.0)],
                    ],
                    None,
                ),
                false,
            )
            .expect("bilinear surface"),
        )),
    ));
    let bounds = Some([
        Some(DeclaredInterval::around(0.0, 0.0)),
        Some(DeclaredInterval::around(1.0, 0.0)),
        Some(DeclaredInterval::around(0.0, 0.0)),
        Some(DeclaredInterval::around(1.0, 0.0)),
    ]);

    // A cubic span whose endpoint grazes past v = 1.0 by 5e-8 (5e-6 mm on a
    // 100 mm patch) while its interior control poles bulge to 1.05.
    let grazing = nurbs_pcurve(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(0.2, 1.0 + 5.0e-8),
            Point2::new(0.3, 1.05),
            Point2::new(0.7, 1.05),
            Point2::new(0.8, 1.0),
        ],
    );
    // Its control polygon still bulges slightly above 1.0 near t = 0.0 because
    // the curve itself dips smoothly back below 1.0; verify RefineToDepth
    // shrinks the hull tightly around the endpoint rather than leaving 1.05.
    let PcurveGeometry::Nurbs { ref nurbs } = grazing else {
        panic!("expected NURBS pcurve");
    };
    let limits = [[0.0, 1.0], [0.0, 1.0]];
    let hull_stop =
        super::refined_pcurve_hull(nurbs, [0.0, 1.0], limits, HullRefinement::StopWhenOutside)
            .expect("stop hull");
    let hull_deep =
        super::refined_pcurve_hull(nurbs, [0.0, 1.0], limits, HullRefinement::RefineToDepth)
            .expect("deep hull");
    let max_stop = hull_stop
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max);
    let max_deep = hull_deep
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        max_stop > 1.04,
        "StopWhenOutside leaves unrefined pole: {max_stop}"
    );
    assert!(
        max_deep < max_stop,
        "RefineToDepth must tighten hull: {max_deep} vs {max_stop}"
    );

    // A cubic span whose interior knots or poles sit at 1.0 + 5e-8 (5e-6 mm on
    // a 100 mm patch) while coarse control poles bulge past 1.0.
    let peak_grazing = nurbs_pcurve(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(0.3, 1.0 - 0.02 + 5.0e-8),
            Point2::new(0.4, 1.0 + 0.02 / 3.0 + 5.0e-8),
            Point2::new(0.6, 1.0 + 0.02 / 3.0 + 5.0e-8),
            Point2::new(0.7, 1.0 - 0.02 + 5.0e-8),
        ],
    );
    let tangent = nurbs_pcurve(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(0.2, 1.0 + 5.0e-8),
            Point2::new(0.4, 1.0 - 0.02),
            Point2::new(0.6, 1.0 - 0.02),
            Point2::new(0.8, 1.0),
        ],
    );
    let index = ModelIndex::build(&ir);
    crate::test_support::with_service_context(&[], |ctx| {
        assert!(
            pcurve_excess_is_coincident(
                &index,
                &surface_id,
                (&peak_grazing, [0.0, 1.0]),
                (bounds, [false, false]),
                1.0e-4,
                ctx,
            )
            .expect("coincidence check"),
            "tangent curve with 5e-6 mm peak must be admitted at 1e-4 mm resolution"
        );
        assert!(
            !pcurve_excess_is_coincident(
                &index,
                &surface_id,
                (&tangent, [0.0, 1.0]),
                (bounds, [false, false]),
                1.0e-6,
                ctx,
            )
            .expect("coincidence check"),
            "endpoint 5e-6 mm outside must be rejected at 1e-6 mm resolution"
        );
        assert!(
            !pcurve_excess_is_coincident(
                &index,
                &surface_id,
                (&grazing, [0.0, 1.0]),
                (bounds, [false, false]),
                1.0e-4,
                ctx,
            )
            .expect("coincidence check"),
            "curve that genuinely leaves v=1.0 by more than 1e-4 mm must be rejected"
        );
    });
}

#[test]
fn pcurve_coincidence_does_not_starve_interior_span_on_outside_line() {
    use super::{pcurve_excess_is_coincident, DeclaredInterval};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::index::ModelIndex;

    let surface_id = SurfaceId::mint("iges:model:surface#D2").expect("surface id");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 100.0, 0.0)],
                        vec![Point3::new(100.0, 0.0, 0.0), Point3::new(100.0, 100.0, 0.0)],
                    ],
                    None,
                ),
                false,
            )
            .expect("bilinear surface"),
        )),
    ));
    let bounds = Some([
        Some(DeclaredInterval::around(0.0, 0.0)),
        Some(DeclaredInterval::around(1.0, 0.0)),
        Some(DeclaredInterval::around(0.0, 0.0)),
        Some(DeclaredInterval::around(1.0, 0.0)),
    ]);
    // Span 0: quadratic whose interior pole dips to u = -0.02 while its exact
    // curve stays inside [0, 1] (midpoint u = +0.005).
    // Span 1: vertical line wholly past u = 1.0 by 1e-7 (1e-5 mm < 1e-4 mm).
    // Without all_beyond_one_side in RefineToDepth, span 1 pops first and
    // spends the subdivision cap splitting a constant line, starving span 0.
    let two_span = nurbs_pcurve(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        vec![
            Point2::new(0.03, 0.2),
            Point2::new(-0.02, 0.5),
            Point2::new(1.0 + 1.0e-7, 0.2),
            Point2::new(1.0 + 1.0e-7, 0.5),
            Point2::new(1.0 + 1.0e-7, 0.8),
        ],
    );
    let index = ModelIndex::build(&ir);
    crate::test_support::with_service_context(&[], |ctx| {
        assert!(
            pcurve_excess_is_coincident(
                &index,
                &surface_id,
                (&two_span, [0.0, 2.0]),
                (bounds, [false, false]),
                1.0e-4,
                ctx,
            )
            .expect("coincidence check"),
            "wholly outside line span must not starve refinement of interior-bulging span"
        );
    });
}

fn build_revolution_arc_trimmed_file(
    arc_start_angle: f64,
    arc_sweep: f64,
    pcurve_u0: f64,
    pcurve_u1: f64,
    model_u0: f64,
    model_u1: f64,
) -> Vec<u8> {
    use crate::test_support::test_owned::{owned_test_file_with_global, OwnedTestEntity};

    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,308,15,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,1e-6,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let radius = 2.0_f64;
    let center_x = 10.0_f64;
    let center_y = 0.0_f64;
    let arc_end_angle = arc_start_angle + arc_sweep;
    let sx = center_x + radius * arc_start_angle.cos();
    let sy = center_y + radius * arc_start_angle.sin();
    let ex = center_x + radius * arc_end_angle.cos();
    let ey = center_y + radius * arc_end_angle.sin();
    let v0 = 0.0_f64;
    let v1 = std::f64::consts::FRAC_PI_2;
    let rev_point = |u_rel: f64, v: f64| -> [f64; 3] {
        let theta = arc_start_angle + u_rel;
        let x = center_x + radius * theta.cos();
        let y = center_y + radius * theta.sin();
        [x * v.cos(), y, -x * v.sin()]
    };
    let rational_arc_pd = |p0: [f64; 3], pm: [f64; 3], p2: [f64; 3], w: f64| -> String {
        format!(
            "126,2,2,0,0,0,0,0,0,0,1,1,1,1,{w:.15},1,{:.15},{:.15},{:.15},{:.15},{:.15},{:.15},{:.15},{:.15},{:.15},0,1,0,0,0;",
            p0[0], p0[1], p0[2], pm[0], pm[1], pm[2], p2[0], p2[1], p2[2]
        )
    };
    // Exact degree-2 rational Bezier arc along constant v or constant u on the revolution surface.
    let u_arc_pd = |ua: f64, ub: f64, v: f64| -> String {
        let half = 0.5 * (ub - ua);
        let w = half.cos();
        let mid_theta = arc_start_angle + 0.5 * (ua + ub);
        let mr = center_x + (radius / w) * mid_theta.cos();
        let my = center_y + (radius / w) * mid_theta.sin();
        let pm = [mr * v.cos(), my, -mr * v.sin()];
        rational_arc_pd(rev_point(ua, v), pm, rev_point(ub, v), w)
    };
    let v_arc_pd = |u_rel: f64, va: f64, vb: f64| -> String {
        let half = 0.5 * (vb - va);
        let w = half.cos();
        let theta = arc_start_angle + u_rel;
        let r = center_x + radius * theta.cos();
        let y = center_y + radius * theta.sin();
        let mid_v = 0.5 * (va + vb);
        let mr = r / w;
        let pm = [mr * mid_v.cos(), y, -mr * mid_v.sin()];
        rational_arc_pd(rev_point(u_rel, va), pm, rev_point(u_rel, vb), w)
    };
    let uv_line = |ua: f64, va: f64, ub: f64, vb: f64| -> String {
        format!("110,{ua:.15},{va:.15},0.0,{ub:.15},{vb:.15},0.0;")
    };
    owned_test_file_with_global(
        &[
            // D1: Revolution axis along Y
            OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,10,0;"),
            // D3: Type 100 circular arc generatrix in XY plane
            OwnedTestEntity::new(
                100,
                0,
                "GEN",
                "00010000",
                format!(
                    "100,0.0,{center_x:.15},{center_y:.15},{sx:.15},{sy:.15},{ex:.15},{ey:.15};"
                ),
            ),
            // D5: Type 120 revolution surface, v in [0, pi/2]
            OwnedTestEntity::new(
                120,
                0,
                "REV",
                "00010000",
                format!("120,1,3,{v0:.15},{v1:.15};"),
            ),
            // D7, D9, D11, D13: Parameter-space rectangle
            OwnedTestEntity::new(
                110,
                0,
                "P0",
                "00010500",
                uv_line(pcurve_u0, v0, pcurve_u1, v0),
            ),
            OwnedTestEntity::new(
                110,
                0,
                "P1",
                "00010500",
                uv_line(pcurve_u1, v0, pcurve_u1, v1),
            ),
            OwnedTestEntity::new(
                110,
                0,
                "P2",
                "00010500",
                uv_line(pcurve_u1, v1, pcurve_u0, v1),
            ),
            OwnedTestEntity::new(
                110,
                0,
                "P3",
                "00010500",
                uv_line(pcurve_u0, v1, pcurve_u0, v0),
            ),
            // D15: Composite parameter curve
            OwnedTestEntity::new(102, 0, "PC", "00010500", "102,4,7,9,11,13;"),
            // D17, D19, D21, D23: Exact model-space boundary arcs matching (model_u0..model_u1, v0..v1)
            OwnedTestEntity::new(126, 0, "M0", "00010000", u_arc_pd(model_u0, model_u1, v0)),
            OwnedTestEntity::new(126, 0, "M1", "00010000", v_arc_pd(model_u1, v0, v1)),
            OwnedTestEntity::new(126, 0, "M2", "00010000", u_arc_pd(model_u1, model_u0, v1)),
            OwnedTestEntity::new(126, 0, "M3", "00010000", v_arc_pd(model_u0, v1, v0)),
            // D25: Composite model curve
            OwnedTestEntity::new(102, 0, "MC", "00010000", "102,4,17,19,21,23;"),
            // D27: Type 142 curve on surface (PREF=1 parameter curves preferred)
            OwnedTestEntity::new(142, 0, "ONS", "00010500", "142,1,5,15,25,1;"),
            // D29: Type 144 trimmed surface
            OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,5,1,0,27;"),
        ],
        global,
    )
}

#[test]
fn decode_recovers_absolute_angle_pcurves_on_revolution_with_circular_arc_generatrix() {
    let start_angle = 0.25_f64;
    let sweep = 1.2_f64;
    let result = decode(build_revolution_arc_trimmed_file(
        start_angle,
        sweep,
        start_angle,
        start_angle + sweep,
        0.0,
        sweep,
    ));
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(
        reported_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees),
        0
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_recovers_wrapped_absolute_angle_pcurves_on_revolution_with_circular_arc_generatrix() {
    let start_angle = -0.8_f64;
    let sweep = 0.7_f64;
    let wrapped_start = start_angle + std::f64::consts::TAU;
    let result = decode(build_revolution_arc_trimmed_file(
        start_angle,
        sweep,
        wrapped_start,
        wrapped_start + sweep,
        0.0,
        sweep,
    ));
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(
        reported_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees),
        0
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_keeps_zero_based_pcurves_on_revolution_with_nonzero_arc_start_angle() {
    let start_angle = std::f64::consts::FRAC_PI_2;
    let sweep = std::f64::consts::PI;
    let result = decode(build_revolution_arc_trimmed_file(
        start_angle,
        sweep,
        0.0,
        std::f64::consts::FRAC_PI_2,
        0.0,
        std::f64::consts::FRAC_PI_2,
    ));
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(
        reported_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees),
        0
    );
}

#[test]
fn decode_rejects_arc_angle_shift_when_shifted_pcurves_disagree_or_stay_outside() {
    let start_angle = 0.25_f64;
    let sweep = 1.2_f64;
    // Pcurves match [start_angle, start_angle + sweep] bounds after shift,
    // but model curves correspond to a different sub-interval.
    let disagree = decode(build_revolution_arc_trimmed_file(
        start_angle,
        sweep,
        start_angle,
        start_angle + sweep,
        0.1,
        sweep - 0.1,
    ));
    assert!(
        reported_count(
            disagree.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ) > 0
    );
    // Pcurves lie outside both [0, sweep] and [start_angle + 2*pi*k, start_angle + 2*pi*k + sweep].
    let outside = decode(build_revolution_arc_trimmed_file(
        start_angle,
        sweep,
        start_angle + 0.5,
        start_angle + sweep + 0.5,
        0.0,
        sweep,
    ));
    assert!(
        reported_count(
            outside.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ) > 0
    );
}

#[test]
fn trimmed_surface_keeps_good_outer_and_hole_when_second_hole_is_absent() {
    let source = owned_test_file(&[
        // D1: plane z = 0
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        // D3: outer square [0,10]x[0,10]
        OwnedTestEntity::new(
            106,
            11,
            "OUTER",
            "00010000",
            "106,1,5,0,0,0,10,0,10,10,0,10,0,0;",
        ),
        // D5: outer type 142 (model-space preferred)
        OwnedTestEntity::new(142, 0, "OBND", "00010500", "142,0,1,0,3,2;"),
        // D7: good hole [1,2]x[1,2]
        OwnedTestEntity::new(
            106,
            11,
            "HOLE1",
            "00010000",
            "106,1,5,0,1,1,1,2,2,2,2,1,1,1;",
        ),
        // D9: good hole type 142
        OwnedTestEntity::new(142, 0, "HBND1", "00010500", "142,0,1,0,7,2;"),
        // D11: Type 144 with outer=D5, 2 inner boundaries: D9 (valid) and D99 (absent)
        OwnedTestEntity::new(144, 0, "TRIM", "00000000", "144,1,1,2,5,9,99;"),
    ]);
    let result = decode(source);
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        result.report().losses
    );
    let face = &result.ir().geometry.faces[0];
    assert_eq!(face.loops.stated().count(), 2, "{:?}", face.loops);
    assert!(
        matches!(
            face.loops,
            cadmpeg_ir::topology::FaceLoops::PartialClassified { .. }
        ),
        "{:?}",
        face.loops
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::GeometryNotProjected.kind()),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn offset_ruled_surface_model_preferred_boundary_reports_dropped_pcurve() {
    let source = owned_test_file(&[
        // D1, D3: rails for ruled surface
        OwnedTestEntity::new(
            126,
            0,
            "RAIL1",
            "00010000",
            "126,1,1,0,0,1,0,0,0,1,1,1,1,0,0,0,1,0,0,0,1;",
        ),
        OwnedTestEntity::new(
            126,
            0,
            "RAIL2",
            "00010000",
            "126,1,1,0,0,1,0,0,0,1,1,1,1,0,1,0,1,1,0,0,1;",
        ),
        // D5: ruled surface (Type 118)
        OwnedTestEntity::new(118, 1, "RULED", "00010000", "118,1,3,0,0;"),
        // D7: offset of Type 118 (Type 140)
        OwnedTestEntity::new(140, 0, "OFF", "00010000", "140,0,0,1,0.5,5;"),
        // D9: model-space curve on D7
        OwnedTestEntity::new(110, 0, "MC", "00010000", "110,0,0,0.5,1,0,0.5;"),
        // D11: parameter-space curve
        OwnedTestEntity::new(110, 0, "PC", "00010500", "110,0,0,0,1,0,0;"),
        // D13: Type 142 preferring model-space (PREF=2)
        OwnedTestEntity::new(142, 0, "BND", "00010500", "142,0,7,11,9,2;"),
        // D15: Type 144 face
        OwnedTestEntity::new(144, 0, "FACE", "00000000", "144,7,1,0,13;"),
    ]);
    let result = decode(source);
    assert!(
        result.report().losses.iter().any(|loss| matches!(
            loss.provenance.as_ref().and_then(|p| p.tag.as_deref()),
            Some("directory_entry:D13" | "directory_entry:D15")
        )),
        "{:#?}",
        result.report().losses
    );
}
