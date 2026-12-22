// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Coedge, Edge, Sense};
use cadmpeg_ir::CadIr;

use crate::test_support::test_drawing_and_trimming::{
    explicit_multi_pcurve_loop_file_with_first_edge, reversed_face_use_multi_pcurve_loop_file,
};
use crate::test_support::test_owned::explicit_void_solid_file;
use crate::test_support::test_solids_and_structure::{
    explicit_non_manifold_open_shell_file, explicit_open_shell_file,
    explicit_tetrahedron_solid_file, explicit_tetrahedron_solid_file_with_options,
    explicit_tetrahedron_solid_file_with_transform, explicit_vertex_loop_file,
    explicit_vertex_loop_file_with_outer_flag,
};
use crate::IgesCodec;

const EPS_EDGE_ENDPOINT_MATCH: f64 = 1.0e-9;

#[test]
fn brep_surface_endpoint_keeps_evaluator_resource_refusal() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let error = ctx
        .retain_bytes(2, "iges B-rep surface evaluation")
        .unwrap_err();
    let CodecError::ResourceLimit(limit) = error else {
        panic!("expected retained limit refusal");
    };
    let result = super::surface_point_or_refusal(Err(EvaluationFailure::ResourceLimit(limit)));
    assert!(matches!(
        result,
        Err(super::super::composite::CompositeCurveError::Resource(
            CodecError::ResourceLimit(actual)
        )) if actual == limit && actual.dimension == ResourceDimension::RetainedBytes
    ));
}

#[test]
fn source_edge_selection_matches_the_edge_occurrence_endpoints() {
    let curve_id = CurveId::mint("test:model:curve#curve").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    ir.geometry.edges.extend([
        Edge {
            id: EdgeId::mint("test:model:edge#wrong-occurrence").expect("identity grammar"),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(
                Some(curve_id.clone()),
                Some([10.0, 11.0]),
            )
            .unwrap(),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("test:model:vertex#wrong-start").expect("identity grammar"),
                VertexId::mint("test:model:vertex#wrong-end").expect("identity grammar"),
            )),
            tolerance: None,
        },
        Edge {
            id: EdgeId::mint("test:model:edge#matching-occurrence").expect("identity grammar"),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(
                Some(curve_id.clone()),
                Some([0.0, 2.0]),
            )
            .unwrap(),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("test:model:vertex#matching-start").expect("identity grammar"),
                VertexId::mint("test:model:vertex#matching-end").expect("identity grammar"),
            )),
            tolerance: None,
        },
    ]);

    let source_edge = crate::test_support::with_service_context(&[], |ctx| {
        super::source_edge_for_vertices(
            ctx,
            &ir,
            &[0, 1],
            &ir.geometry.curves[0].geometry,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            EPS_EDGE_ENDPOINT_MATCH,
        )
    })
    .expect("matching edge occurrence");
    assert_eq!(
        source_edge.id.as_str(),
        "test:model:edge#matching-occurrence"
    );
}

#[test]
fn source_edge_selection_rejects_multiple_matching_occurrences() {
    let curve_id = CurveId::mint("test:model:curve#curve").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    ir.geometry.edges.extend([
        Edge {
            id: EdgeId::mint("test:model:edge#first-occurrence").expect("identity grammar"),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(
                Some(curve_id.clone()),
                Some([0.0, std::f64::consts::TAU]),
            )
            .unwrap(),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("test:model:vertex#first-start").expect("identity grammar"),
                VertexId::mint("test:model:vertex#first-end").expect("identity grammar"),
            )),
            tolerance: None,
        },
        Edge {
            id: EdgeId::mint("test:model:edge#second-occurrence").expect("identity grammar"),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(
                Some(curve_id.clone()),
                Some([std::f64::consts::TAU, 2.0 * std::f64::consts::TAU]),
            )
            .unwrap(),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("test:model:vertex#second-start").expect("identity grammar"),
                VertexId::mint("test:model:vertex#second-end").expect("identity grammar"),
            )),
            tolerance: None,
        },
    ]);

    let result = crate::test_support::with_service_context(&[], |ctx| {
        super::source_edge_for_vertices(
            ctx,
            &ir,
            &[0, 1],
            &ir.geometry.curves[0].geometry,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            EPS_EDGE_ENDPOINT_MATCH,
        )
    });
    assert!(matches!(
        result,
        Err(super::SourceEdgeSelectionError::Ambiguous)
    ));
}

#[test]
fn decode_brackets_explicit_edge_vertex_agreement_at_the_global_resolution() {
    for (end_x, decoded) in [("1.000999", true), ("1.001001", false)] {
        let edge = format!("110,0,0,0,{end_x},0,0;");
        let result = IgesCodec
            .decode(
                &mut Cursor::new(explicit_multi_pcurve_loop_file_with_first_edge(&edge)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(
            result
                .ir()
                .geometry
                .bodies
                .iter()
                .any(|body| body.id.as_str() == "iges:model:body#D27"),
            decoded,
            "{end_x}"
        );
        assert_eq!(
            result.report().losses.iter().any(|loss| loss
                .message
                .contains("edge curve endpoints disagree with the vertex-list points")),
            !decoded,
            "{end_x}"
        );
        let validation =
            cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
        assert!(validation.is_ok(), "{:#?}", validation.findings);
    }
}

#[test]
fn decode_builds_a_vertex_only_pole_loop() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(explicit_vertex_loop_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let loop_ = result
        .ir()
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id.as_str() == "iges:model:loop#D11:D7")
        .unwrap_or_else(|| {
            panic!(
                "loops={:#?} losses={:#?}",
                result.ir().geometry.loops,
                result.report().losses
            )
        });
    assert!(loop_.coedges().is_empty());
    let (vertex, pcurves) = loop_.singular_vertex().expect("vertex-loop boundary");
    assert_eq!(vertex.as_str(), "iges:model:vertex#D11:D5:1");
    assert!(pcurves.is_empty());
    assert_eq!(
        result
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id == loop_.face)
            .map(|face| face.loop_role(&loop_.id))
            .unwrap_or_default(),
        cadmpeg_ir::topology::LoopBoundaryRole::Outer
    );
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_preserves_a_face_with_no_explicit_outer_loop() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(explicit_vertex_loop_file_with_outer_flag(false)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let loop_ = result
        .ir()
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id.as_str() == "iges:model:loop#D11:D7")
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
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_builds_a_solid_with_an_oriented_void_shell() {
    let (bytes, solid_sequence, outer_sequence, void_sequence) = explicit_void_solid_file();
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let body = result
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.id.as_str() == format!("iges:model:body#D{solid_sequence}"))
        .unwrap();
    assert_eq!(body.kind, cadmpeg_ir::topology::BodyKind::Solid);
    let region = result
        .ir()
        .geometry
        .regions
        .iter()
        .find(|region| region.body == body.id)
        .unwrap();
    assert_eq!(region.stated_shells().count(), 2);
    assert_eq!(
        region.stated_shells().cloned().collect::<Vec<_>>()[0].as_str(),
        format!("iges:model:shell#D{solid_sequence}:D{outer_sequence}")
    );
    assert_eq!(
        region.stated_shells().cloned().collect::<Vec<_>>()[1].as_str(),
        format!("iges:model:shell#D{solid_sequence}:D{void_sequence}")
    );
    let void_shell = result
        .ir()
        .geometry
        .shells
        .iter()
        .find(|shell| shell.id == region.stated_shells().cloned().collect::<Vec<_>>()[1])
        .unwrap();
    for face in result.ir().geometry.stated_shell_faces(&void_shell.id) {
        assert_eq!(face.sense, cadmpeg_ir::topology::Sense::Reversed);
    }
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_rejects_closed_shell_with_inconsistent_radial_sense() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(explicit_tetrahedron_solid_file_with_options(false, true)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.id.as_str() != "iges:model:body#D55"));
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains(
            "IGES entity type 186 form 0 geometry was not projected: closed shell does not use every edge exactly twice with opposite senses",
        )
    }));
    assert_eq!(
        result.ir().native.namespace_any("iges").unwrap().arenas()["entities"].len(),
        28
    );
}

#[test]
fn decode_applies_manifold_solid_placement_at_body_scope_once() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(explicit_tetrahedron_solid_file_with_transform(true)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let body = result
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.id.as_str() == "iges:model:body#D55")
        .unwrap();
    assert_eq!(
        body.transform.as_ref().unwrap().rows(),
        [
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    );
    let points = result
        .ir()
        .geometry
        .points
        .iter()
        .filter(|point| point.id.as_str().starts_with("iges:model:point#D55:"))
        .map(|point| point.position().get())
        .collect::<Vec<_>>();
    assert!(points.contains(&cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)));
    assert!(points.contains(&cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0)));
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_builds_a_connected_manifold_tetrahedron() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(explicit_tetrahedron_solid_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    let body = result
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.id.as_str() == "iges:model:body#D55")
        .unwrap();
    assert_eq!(body.kind, cadmpeg_ir::topology::BodyKind::Solid);
    let region = result
        .ir()
        .geometry
        .regions
        .iter()
        .find(|region| region.body == body.id)
        .unwrap();
    assert_eq!(region.stated_shells().count(), 1);
    let shell = result
        .ir()
        .geometry
        .shells
        .iter()
        .find(|shell| shell.id == region.stated_shells().cloned().collect::<Vec<_>>()[0])
        .unwrap();
    assert_eq!(
        result.ir().geometry.stated_shell_faces(&shell.id).count(),
        4
    );
    let solid_edges = result
        .ir()
        .geometry
        .edges
        .iter()
        .filter(|edge| edge.id.as_str().starts_with("iges:model:edge#D55:"))
        .collect::<Vec<_>>();
    assert_eq!(solid_edges.len(), 6);
    for edge in solid_edges {
        let uses = result
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.edge == edge.id)
            .collect::<Vec<_>>();
        assert_eq!(uses.len(), 2);
        assert_ne!(uses[0].sense, uses[1].sense);
        assert_eq!(uses[0].radial_next, uses[1].id);
        assert_eq!(uses[1].radial_next, uses[0].id);
    }
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn topology_that_needs_a_quarantined_edge_list_is_dropped_with_its_part() {
    let mut bytes = explicit_tetrahedron_solid_file();
    let edge_list = bytes
        .windows(8)
        .position(|window| window == b"504,6,21")
        .expect("edge-list Parameter Data");
    bytes[edge_list..edge_list + 3].copy_from_slice(b"505");

    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();

    assert!(result.ir().geometry.bodies.is_empty());
    let native = result.ir().native.namespace_any("iges").unwrap();
    let mut dependents = Vec::new();
    let mut bodies = Vec::new();
    for record in &native.arenas()["entities"] {
        let fields = record.fields().unwrap();
        let sequence = fields["directory_sequence"].as_u64().unwrap();
        if matches!(fields["entity_type"].as_i64(), Some(508 | 510 | 514 | 186)) {
            dependents.push(sequence);
        }
        if fields["entity_type"].as_i64() == Some(186) {
            bodies.push(format!("iges:model:body#D{sequence}"));
        }
    }
    assert_eq!(dependents.len(), 10);
    assert_eq!(bodies.len(), 1);
    let given_up = result
        .report()
        .losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .collect::<Vec<_>>();
    for sequence in &dependents {
        assert!(
            !given_up.iter().any(|loss| loss
                .message
                .starts_with(&format!("part entity \"D{sequence}\" "))),
            "D{sequence}: {given_up:#?}"
        );
    }
    let edges = given_up
        .iter()
        .find(|loss| loss.message.starts_with("part parameter-data "))
        .expect("the give-up of the edge list");
    let dropped = edges
        .message
        .split("dropped=[")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .unwrap()
        .split(", ")
        .collect::<Vec<_>>();
    // The loop, face and shell entities mint no single id; the body names
    // the solid.
    assert_eq!(dropped, bodies, "{}", edges.message);
    for record in &native.arenas()["entities"] {
        assert!(!dropped.contains(&record.id()), "{}", edges.message);
    }
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| cadmpeg_ir::unknown::part::needs(loss).is_some()));
}

#[test]
fn decode_builds_shared_explicit_open_shell_topology() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(explicit_open_shell_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    let body = result
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.id.as_str() == "iges:model:body#D23")
        .unwrap();
    assert_eq!(body.kind, cadmpeg_ir::topology::BodyKind::Sheet);
    let shell = result
        .ir()
        .geometry
        .shells
        .iter()
        .find(|shell| shell.id.as_str() == "iges:model:shell#D23")
        .unwrap();
    let shell_faces = result
        .ir()
        .geometry
        .stated_shell_faces(&shell.id)
        .collect::<Vec<_>>();
    assert_eq!(shell_faces.len(), 1);
    let face = shell_faces[0];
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
        cadmpeg_ir::topology::LoopBoundaryRole::Outer
    );
    assert_eq!(loop_.coedges().len(), 4);
    let explicit_edges = result
        .ir()
        .geometry
        .edges
        .iter()
        .filter(|edge| edge.id.as_str().starts_with("iges:model:edge#D23:"))
        .collect::<Vec<_>>();
    assert_eq!(explicit_edges.len(), 4);
    assert_eq!(
        explicit_edges
            .iter()
            .flat_map(|edge| [
                &edge.ends.as_ref().unwrap().start,
                &edge.ends.as_ref().unwrap().end
            ])
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_preserves_a_three_use_non_manifold_radial_ring() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(explicit_non_manifold_open_shell_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let edge = result
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == "iges:model:edge#D37:D23:1")
        .unwrap_or_else(|| panic!("losses={:#?}", result.report().losses));
    let uses = result
        .ir()
        .geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.edge == edge.id)
        .collect::<Vec<_>>();
    assert_eq!(uses.len(), 3);
    let by_id = uses
        .iter()
        .map(|coedge| (&coedge.id, *coedge))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut current = uses[0];
    let mut visited = std::collections::BTreeSet::new();
    for _ in 0..3 {
        assert!(visited.insert(current.id.clone()));
        current = by_id[&current.radial_next];
    }
    assert_eq!(current.id, uses[0].id);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn brep_projected_pcurve_use_adds_one_model_pcurve() {
    let uses = [(false, 7_u32)];
    let resolved = vec![(
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
            )
            .unwrap(),
        ),
        [0.0, 1.0],
    )];
    let stem = crate::ids::Stem::directory(9_u32);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut candidate = super::ModelDraft::new();
    let projected = super::project_pcurve_uses(
        &mut candidate,
        &uses,
        resolved,
        Sense::Forward,
        None,
        &stem,
        &ctx,
    )
    .unwrap();
    assert_eq!(projected.len(), 1);
    assert_eq!(candidate.geometry().pcurves.len(), 1);
}

/// An open shell whose loop repeats one edge `uses` times, each use naming
/// the same composite pcurve: a degree-1, 64-span child joined to a
/// single-span degree-127 child.
fn shared_composite_pcurve_loop_file(uses: usize) -> Vec<u8> {
    use crate::test_support::test_curves_and_surfaces::planar_nurbs_parameters;
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let entity = |entity_type, form, label: &str, status, parameters: String| OwnedTestEntity {
        entity_type,
        form,
        label: label.into(),
        status,
        parameters,
    };
    let loop_uses = vec!["0,11,1,1,1,0,17"; uses].join(",");
    owned_test_file(&[
        entity(116, 0, "LOCATION", "00010000", "116,0,0,0,0;".into()),
        entity(123, 0, "NORMAL", "00010000", "123,0,0,1;".into()),
        entity(190, 0, "SURFACE", "00010000", "190,1,3;".into()),
        entity(110, 0, "EDGE1", "00010000", "110,0,0,0,1,0,0;".into()),
        entity(502, 1, "VERTICES", "00010000", "502,2,0,0,0,1,0,0;".into()),
        entity(504, 1, "EDGES", "00010001", "504,1,7,9,1,9,2;".into()),
        entity(
            126,
            0,
            "LOW",
            "00010500",
            planar_nurbs_parameters(1, 64, false, |index| [f64::from(index) / 128.0, 0.0]),
        ),
        entity(
            126,
            0,
            "HIGH",
            "00010500",
            planar_nurbs_parameters(127, 1, false, |index| [0.5 + f64::from(index) / 254.0, 0.0]),
        ),
        entity(102, 0, "PCURVE", "00010500", "102,2,13,15;".into()),
        entity(
            508,
            1,
            "LOOP",
            "00010000",
            format!("508,{uses},{loop_uses};"),
        ),
        entity(510, 1, "FACE", "00010000", "510,5,1,1,19;".into()),
        entity(514, 2, "SHELL", "00000000", "514,1,21,1;".into()),
    ])
}

#[test]
fn decode_resolves_a_pcurve_shared_by_many_edge_uses_like_a_single_reference() {
    // Raising 64 spans to degree 127 needs 2^20 blends; resolving the
    // composite per edge use would cost that once for each use.
    let decode = |uses| {
        IgesCodec
            .decode(
                &mut Cursor::new(shared_composite_pcurve_loop_file(uses)),
                &DecodeOptions::default(),
            )
            .unwrap()
    };
    let use_pcurves = |result: &cadmpeg_ir::codec::DecodeResult| {
        let geometry = &result.ir().geometry;
        geometry
            .coedges
            .iter()
            .map(|coedge| {
                assert_eq!(coedge.pcurves.len(), 1);
                geometry
                    .pcurves
                    .iter()
                    .find(|pcurve| pcurve.id == coedge.pcurves[0].pcurve)
                    .map(|pcurve| (pcurve.geometry.clone(), pcurve.metadata.clone()))
                    .unwrap()
            })
            .collect::<Vec<_>>()
    };
    let single = decode(1);
    assert!(
        single.report().losses.is_empty(),
        "{:#?}",
        single.report().losses
    );
    let expected = use_pcurves(&single);
    assert_eq!(expected.len(), 1);
    assert!(matches!(
        &expected[0].0,
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } if nurbs.degree() == 127
    ));

    let uses = 16;
    let shared = decode(uses);
    assert!(
        shared.report().losses.is_empty(),
        "{:#?}",
        shared.report().losses
    );
    assert!(shared
        .ir()
        .geometry
        .bodies
        .iter()
        .any(|body| body.id.as_str() == "iges:model:body#D23"));
    assert_eq!(use_pcurves(&shared), vec![expected[0].clone(); uses]);
}

fn test_coedge(id: &str, sense: Sense) -> Coedge {
    Coedge {
        id: CoedgeId::mint(id).unwrap(),
        owner_loop: LoopId::mint("test:model:loop#loop").unwrap(),
        edge: EdgeId::mint("test:model:edge#edge").unwrap(),
        radial_next: CoedgeId::mint(id).unwrap(),
        sense,
        pcurves: Vec::new(),
        use_curve: None,
    }
}

fn scan_coedge<'a>(coedges: &'a [Coedge], id: &CoedgeId) -> Option<&'a Coedge> {
    coedges.iter().find(|coedge| coedge.id == *id)
}

#[test]
fn coedge_index_lookups_match_the_unindexed_scan() {
    let first = "test:model:coedge#first";
    let second = "test:model:coedge#second";
    let missing = "test:model:coedge#missing";
    let coedges = vec![
        test_coedge(first, Sense::Forward),
        test_coedge(first, Sense::Reversed),
        test_coedge(second, Sense::Reversed),
    ];
    let positions = super::first_coedge_positions(&coedges);
    for id in [first, second, missing] {
        let id = CoedgeId::mint(id).unwrap();
        assert_eq!(
            positions
                .get(&id)
                .and_then(|position| coedges.get(*position))
                .map(|coedge| (&coedge.id, coedge.sense)),
            scan_coedge(&coedges, &id).map(|coedge| (&coedge.id, coedge.sense)),
            "{}",
            id.as_str()
        );
    }

    let first_id = CoedgeId::mint(first).unwrap();
    let second_id = CoedgeId::mint(second).unwrap();
    let radial = BTreeMap::from([((1, 1, 0), vec![first_id.clone(), second_id.clone()])]);
    assert_eq!(
        super::closed_shell_radial_is_inconsistent(&coedges, &positions, &radial),
        {
            let mut senses = radial[&(1, 1, 0)]
                .iter()
                .filter_map(|id| scan_coedge(&coedges, id).map(|coedge| coedge.sense));
            match (senses.next(), senses.next()) {
                (Some(left), Some(right)) => left == right,
                _ => true,
            }
        }
    );

    let mut indexed = coedges.clone();
    let mut scanned = coedges;
    super::assign_radial_next(&mut indexed, &positions, &radial);
    for ring in radial.values() {
        for (index, id) in ring.iter().enumerate() {
            if let Some(coedge) = scanned.iter_mut().find(|coedge| coedge.id == *id) {
                coedge.radial_next = ring[(index + 1) % ring.len()].clone();
            }
        }
    }
    assert_eq!(
        indexed
            .iter()
            .map(|coedge| (coedge.id.as_str(), coedge.radial_next.as_str()))
            .collect::<Vec<_>>(),
        scanned
            .iter()
            .map(|coedge| (coedge.id.as_str(), coedge.radial_next.as_str()))
            .collect::<Vec<_>>(),
    );
    assert_eq!(indexed[0].radial_next.as_str(), second);
    assert_eq!(indexed[1].radial_next.as_str(), first);
}

/// The area of the face loop `loop_id` about `normal`, from the start vertex
/// of each coedge in traversal order: positive when the loop runs
/// counterclockwise about `normal`.
fn polygon_loop_area_about(ir: &CadIr, loop_id: &LoopId, normal: Vector3) -> f64 {
    let loop_ = ir
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id == *loop_id)
        .unwrap();
    let position = |vertex_id: &VertexId| {
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id == *vertex_id)
            .unwrap();
        ir.geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap()
            .position()
            .get()
    };
    let points = loop_
        .coedges()
        .iter()
        .map(|coedge_id| {
            let coedge = ir
                .geometry
                .coedges
                .iter()
                .find(|coedge| coedge.id == *coedge_id)
                .unwrap();
            let edge = ir
                .geometry
                .edges
                .iter()
                .find(|edge| edge.id == coedge.edge)
                .unwrap();
            match coedge.sense {
                Sense::Forward => position(&edge.ends.as_ref().unwrap().start),
                Sense::Reversed => position(&edge.ends.as_ref().unwrap().end),
            }
        })
        .collect::<Vec<Point3>>();
    let origin = points[0];
    let mut area = 0.0;
    for (index, point) in points.iter().enumerate() {
        let next = points[(index + 1) % points.len()];
        area += point
            .vector_from(origin)
            .cross(next.vector_from(origin))
            .dot(normal);
    }
    area
}

/// Every planar face of `ir` has an outer loop that runs counterclockwise
/// about its oriented normal: the plane normal, reversed for the sense
/// `reversed`.
fn assert_outer_loops_counterclockwise_about_oriented_normal(ir: &CadIr) {
    assert!(!ir.geometry.faces.is_empty());
    for face in &ir.geometry.faces {
        let surface = ir
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .unwrap();
        let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane),
        ) = &surface.geometry
        else {
            panic!("every face is planar");
        };
        let normal = *plane.frame().axis().as_raw();
        let oriented = match face.sense {
            Sense::Forward => normal,
            Sense::Reversed => Vector3::new(-normal.x, -normal.y, -normal.z),
        };
        let [loop_id] = face.loops.stated().collect::<Vec<_>>()[..] else {
            panic!("every face has one loop");
        };
        let area = polygon_loop_area_about(ir, loop_id, oriented);
        assert!(area > 0.0, "an outer loop runs counterclockwise");
    }
}

#[test]
fn decode_runs_the_loops_of_reversed_void_faces_backward() {
    let (bytes, _, _, void_sequence) = explicit_void_solid_file();
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    let void_faces = ir
        .geometry
        .faces
        .iter()
        .filter(|face| face.shell.as_str().ends_with(&format!(":D{void_sequence}")))
        .collect::<Vec<_>>();
    assert_eq!(void_faces.len(), 4);
    assert!(void_faces.iter().all(|face| face.sense == Sense::Reversed));
    assert_outer_loops_counterclockwise_about_oriented_normal(ir);
    let validation = cadmpeg_ir::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok());
}

#[test]
fn decode_keeps_the_loops_of_forward_faces() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(explicit_tetrahedron_solid_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(result
        .ir()
        .geometry
        .faces
        .iter()
        .all(|face| face.sense == Sense::Forward));
    assert_outer_loops_counterclockwise_about_oriented_normal(result.ir());
}

#[test]
fn pole_use_follows_the_next_edge_use_of_a_reversed_face() {
    let coedge = |name: &str| CoedgeId::mint(format!("test:iges:coedge#{name}")).unwrap();
    let coedge_by_use = BTreeMap::from([(0, coedge("a")), (2, coedge("b"))]);
    assert_eq!(
        super::vertex_use_anchor(&coedge_by_use, 1, 4, Sense::Forward),
        Some(&coedge("a"))
    );
    assert_eq!(
        super::vertex_use_anchor(&coedge_by_use, 1, 4, Sense::Reversed),
        Some(&coedge("b"))
    );
    assert_eq!(
        super::vertex_use_anchor(&coedge_by_use, 3, 4, Sense::Reversed),
        Some(&coedge("a"))
    );
    assert_eq!(
        super::vertex_use_anchor(&BTreeMap::new(), 0, 1, Sense::Reversed),
        None
    );
}

/// A face used through a false `OF` traverses its loop backward, so the two
/// parameter curves of its first edge use are listed from the coedge's start
/// to its end, each on the reversed interval of its parameter curve.
#[test]
fn reversed_face_use_lists_parameter_curves_in_traversal_order() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;

    let result = IgesCodec
        .decode(
            &mut Cursor::new(reversed_face_use_multi_pcurve_loop_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = result.ir();
    let [face] = ir.geometry.faces.as_slice() else {
        panic!("one face");
    };
    assert_eq!(face.sense, Sense::Reversed);
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .unwrap();
    let [coedge] = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.pcurves.len() == 2)
        .collect::<Vec<_>>()[..]
    else {
        panic!("one coedge has two parameter curves");
    };
    assert_eq!(coedge.sense, Sense::Reversed);
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == coedge.edge)
        .unwrap();
    let position = |vertex_id: &VertexId| {
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id == *vertex_id)
            .unwrap();
        ir.geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap()
            .position()
            .get()
    };
    let mut previous = position(&edge.ends.as_ref().unwrap().end);
    for pcurve_use in &coedge.pcurves {
        let pcurve = ir
            .geometry
            .pcurves
            .iter()
            .find(|pcurve| pcurve.id == pcurve_use.pcurve)
            .unwrap();
        let [start, end] = pcurve_use
            .parameter_range
            .expect("a backward use states its interval")
            .endpoints();
        assert!(end < start, "the use runs its parameter curve backward");
        let point = |parameter| {
            let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                EvaluationAdmission::Standard,
                &pcurve.geometry,
                parameter,
            )
            .unwrap()
            .get();
            cadmpeg_ir::eval::model_surface_point(
                EvaluationAdmission::Standard,
                &cadmpeg_ir::index::ModelIndex::new_model_only(ir),
                &surface.geometry,
                uv.u,
                uv.v,
            )
            .unwrap()
            .get()
        };
        assert!(
            point(start).distance(previous) <= EPS_EDGE_ENDPOINT_MATCH,
            "each use starts where the chain stands"
        );
        previous = point(end);
    }
    assert!(
        previous.distance(position(&edge.ends.as_ref().unwrap().start)) <= EPS_EDGE_ENDPOINT_MATCH,
        "the chain ends at the coedge's end"
    );
    let validation = cadmpeg_ir::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok());
}

#[test]
fn a_brep_input_read_only_by_a_dropped_loop_is_lost_with_its_give_up() {
    // The second edge use of the loop D17 names the parameter curve D15,
    // whose Parameter Data is quarantined. The loop and the face D19 that
    // uses it are dropped with D15, and so are the edge list D11 and the
    // vertex list D9 that only the loop reads: the give-up of D15 is the one
    // entry for the lost face.
    let source = include_bytes!("../../../tests/golden/fixtures/explicit_cylinder_seam.igs");
    let result = IgesCodec
        .decode(&mut Cursor::new(source.to_vec()), &DecodeOptions::default())
        .unwrap();
    let losses = &result.report().losses;
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert!(cadmpeg_ir::unknown::part::gives_up(&losses[0].code));
    assert!(losses[0].message.contains("\"D15\""), "{losses:#?}");
}

#[test]
fn type186_parallel_bodies_match_serial_and_refuse_deterministically() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let mut entities = Vec::new();
    for body_idx in 0..2_usize {
        let offset = body_idx * 28;
        let shift = f64::from(u32::try_from(body_idx).unwrap()) * 10.0;
        let seq = |local: usize| -> usize { offset * 2 + local };
        let push = |entities: &mut Vec<OwnedTestEntity>,
                    entity_type: i64,
                    form: i64,
                    label: &str,
                    status: &'static str,
                    parameters: String| {
            entities.push(OwnedTestEntity {
                entity_type,
                form,
                label: format!("{label}_{body_idx}"),
                status,
                parameters,
            });
        };
        push(
            &mut entities,
            116,
            0,
            "PA",
            "00010000",
            format!("116,{shift},0,0,0;"),
        );
        push(
            &mut entities,
            116,
            0,
            "PB",
            "00010000",
            format!("116,{},0,0,0;", shift + 1.0),
        );
        push(
            &mut entities,
            123,
            0,
            "NZ",
            "00010000",
            "123,0,0,-1;".into(),
        );
        push(
            &mut entities,
            123,
            0,
            "NY",
            "00010000",
            "123,0,-1,0;".into(),
        );
        push(
            &mut entities,
            123,
            0,
            "NX",
            "00010000",
            "123,-1,0,0;".into(),
        );
        push(
            &mut entities,
            123,
            0,
            "DG",
            "00010000",
            "123,0.5773502691896258,0.5773502691896258,0.5773502691896258;".into(),
        );
        push(
            &mut entities,
            190,
            0,
            "S1",
            "00010000",
            format!("190,{},{};", seq(1), seq(5)),
        );
        push(
            &mut entities,
            190,
            0,
            "S2",
            "00010000",
            format!("190,{},{};", seq(1), seq(7)),
        );
        push(
            &mut entities,
            190,
            0,
            "S3",
            "00010000",
            format!("190,{},{};", seq(1), seq(9)),
        );
        push(
            &mut entities,
            190,
            0,
            "S4",
            "00010000",
            format!("190,{},{};", seq(3), seq(11)),
        );
        push(
            &mut entities,
            110,
            0,
            "AB",
            "00010000",
            format!("110,{shift},0,0,{},0,0;", shift + 1.0),
        );
        push(
            &mut entities,
            110,
            0,
            "AC",
            "00010000",
            format!("110,{shift},0,0,{shift},1,0;"),
        );
        push(
            &mut entities,
            110,
            0,
            "AD",
            "00010000",
            format!("110,{shift},0,0,{shift},0,1;"),
        );
        push(
            &mut entities,
            110,
            0,
            "BC",
            "00010000",
            format!("110,{},0,0,{shift},1,0;", shift + 1.0),
        );
        push(
            &mut entities,
            110,
            0,
            "BD",
            "00010000",
            format!("110,{},0,0,{shift},0,1;", shift + 1.0),
        );
        push(
            &mut entities,
            110,
            0,
            "CD",
            "00010000",
            format!("110,{shift},1,0,{shift},0,1;"),
        );
        push(
            &mut entities,
            502,
            1,
            "V",
            "00010000",
            format!(
                "502,4,{shift},0,0,{},0,0,{shift},1,0,{shift},0,1;",
                shift + 1.0
            ),
        );
        let v = seq(33);
        push(
            &mut entities,
            504,
            1,
            "E",
            "00010001",
            format!(
                "504,6,{},{v},1,{v},2,{},{v},1,{v},3,{},{v},1,{v},4,{},{v},2,{v},3,{},{v},2,{v},4,{},{v},3,{v},4;",
                seq(21),
                seq(23),
                seq(25),
                seq(27),
                seq(29),
                seq(31)
            ),
        );
        let e = seq(35);
        push(
            &mut entities,
            508,
            1,
            "L1",
            "00010000",
            format!("508,3,0,{e},2,1,0,0,{e},4,0,0,0,{e},1,0,0;"),
        );
        push(
            &mut entities,
            508,
            1,
            "L2",
            "00010000",
            format!("508,3,0,{e},1,1,0,0,{e},5,1,0,0,{e},3,0,0;"),
        );
        push(
            &mut entities,
            508,
            1,
            "L3",
            "00010000",
            format!("508,3,0,{e},3,1,0,0,{e},6,0,0,0,{e},2,0,0;"),
        );
        push(
            &mut entities,
            508,
            1,
            "L4",
            "00010000",
            format!("508,3,0,{e},4,1,0,0,{e},6,1,0,0,{e},5,0,0;"),
        );
        push(
            &mut entities,
            510,
            1,
            "F1",
            "00010000",
            format!("510,{},1,1,{};", seq(13), seq(37)),
        );
        push(
            &mut entities,
            510,
            1,
            "F2",
            "00010000",
            format!("510,{},1,1,{};", seq(15), seq(39)),
        );
        push(
            &mut entities,
            510,
            1,
            "F3",
            "00010000",
            format!("510,{},1,1,{};", seq(17), seq(41)),
        );
        push(
            &mut entities,
            510,
            1,
            "F4",
            "00010000",
            format!("510,{},1,1,{};", seq(19), seq(43)),
        );
        push(
            &mut entities,
            514,
            1,
            "SH",
            "00010000",
            format!(
                "514,4,{},1,{},1,{},1,{},1;",
                seq(45),
                seq(47),
                seq(49),
                seq(51)
            ),
        );
        push(
            &mut entities,
            186,
            0,
            "SO",
            "00000000",
            format!("186,{},1,0;", seq(53)),
        );
    }

    let bytes = owned_test_file(&entities);
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );

    // Trigger entity-limit refusal during the second Type 186 body.
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 175;
    let err = IgesCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap_err();
    assert!(
        matches!(
            err,
            cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "iges_geometry_brep"
        ),
        "{err:?}"
    );
}
