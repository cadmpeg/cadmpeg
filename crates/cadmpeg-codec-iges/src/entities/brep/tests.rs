// SPDX-License-Identifier: Apache-2.0

use crate::loss::IgesLossCode;
use crate::test_support::{
    assert_lossless, assert_single_loss, assert_valid_model, code_count, decode, mentions,
};
use std::io::Cursor;

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::ids::{LoopId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::CadIr;

use crate::test_support::test_drawing_and_trimming::{
    explicit_multi_pcurve_loop_file_with_first_edge, reversed_face_use_multi_pcurve_loop_file,
};
use crate::test_support::test_owned::{explicit_void_solid_file, owned_test_file, OwnedTestEntity};
use crate::test_support::test_solids_and_structure::{
    explicit_tetrahedron_solid_file, explicit_tetrahedron_solid_file_extended,
    explicit_tetrahedron_solid_file_with_options, explicit_tetrahedron_solid_file_with_transform,
    explicit_vertex_loop_file_with_outer_flag, two_solids_of_one_shell_file,
};
use crate::IgesCodec;

const EPS_EDGE_ENDPOINT_MATCH: f64 = 1.0e-9;

/// `bytes` with the parameter text `from` replaced by `to`.
fn with_parameters(mut bytes: Vec<u8>, from: &str, to: &str) -> Vec<u8> {
    let width = from.len().max(to.len());
    let padded = format!("{from:<width$}");
    let start = bytes
        .windows(padded.len())
        .position(|window| window == padded.as_bytes())
        .expect("the parameter text");
    bytes[start..start + padded.len()].copy_from_slice(format!("{to:<width$}").as_bytes());
    bytes
}

fn vertex_tolerances(ir: &CadIr) -> Vec<f64> {
    ir.geometry
        .vertices
        .iter()
        .filter_map(|vertex| vertex.tolerance)
        .map(cadmpeg_ir::scalar::PositiveLength::get)
        .collect()
}

const ENDPOINTS_DISAGREE: &str = "edge curve endpoints disagree with the vertex-list points";

#[test]
fn a_vertex_apart_from_its_edge_curve_takes_the_distance_as_its_tolerance() {
    for (end_x, tolerance) in [
        ("1.000999", None),
        ("1.001001", Some(0.001_001)),
        ("1.05", Some(0.05)),
    ] {
        let result = decode(with_parameters(
            explicit_tetrahedron_solid_file(),
            "110,0,0,0,1,0,0;",
            &format!("110,0,0,0,{end_x},0,0;"),
        ));
        let tolerances = vertex_tolerances(result.ir());
        match tolerance {
            Some(tolerance) => {
                assert_single_loss(&result, IgesLossCode::EdgeVertexDisagrees);
                assert_eq!(tolerances.len(), 1, "{end_x}");
                assert!((tolerances[0] - tolerance).abs() < EPS_EDGE_ENDPOINT_MATCH);
            }
            None => {
                assert_lossless(&result);
                assert!(tolerances.is_empty(), "{end_x}");
            }
        }
        assert_eq!(result.ir().geometry.faces.len(), 4, "{end_x}");
        assert_valid_model(result.ir());
    }
}

#[test]
fn a_vertex_apart_from_its_edge_curve_keeps_the_parameter_curves_of_the_loop() {
    let result = decode(explicit_multi_pcurve_loop_file_with_first_edge(
        "110,0,0,0,1.05,0,0;",
    ));
    assert_single_loss(&result, IgesLossCode::EdgeVertexDisagrees);
    assert_eq!(vertex_tolerances(result.ir()).len(), 1);
    assert_eq!(result.ir().geometry.pcurves.len(), 2);
    assert_valid_model(result.ir());
}

#[test]
fn closed_shell_loops_about_the_face_use_normals_are_read_so() {
    let stated = decode(explicit_tetrahedron_solid_file());
    let first_support_flipped = with_parameters(
        explicit_tetrahedron_solid_file(),
        "123,0,0,-1;",
        "123,0,0,1;",
    );
    let result = decode(with_parameters(
        first_support_flipped,
        "514,4,45,1,47,1,49,1,51,1;",
        "514,4,45,0,47,1,49,1,51,1;",
    ));

    assert_single_loss(&result, IgesLossCode::LoopOrientationAssumed);
    assert_valid_model(result.ir());
    let (stated, read) = (&stated.ir().geometry, &result.ir().geometry);
    assert_eq!(read.coedges, stated.coedges);
    assert_eq!(read.loops, stated.loops);
    let senses = read.faces.iter().map(|face| face.sense).collect::<Vec<_>>();
    assert_eq!(
        senses,
        [
            Sense::Reversed,
            Sense::Forward,
            Sense::Forward,
            Sense::Forward
        ]
    );
}

/// The tetrahedron solid with the normals of its first `count` supports turned
/// into the solid. Its face uses keep the sense they had.
fn tetrahedron_with_turned_supports(count: usize) -> Vec<u8> {
    [
        ("123,0,0,-1;", "123,0,0,1;"),
        ("123,0,-1,0;", "123,0,1,0;"),
        ("123,-1,0,0;", "123,1,0,0;"),
    ]
    .into_iter()
    .take(count)
    .fold(explicit_tetrahedron_solid_file(), |bytes, (from, to)| {
        with_parameters(bytes, from, to)
    })
}

/// The first face of the tetrahedron, in the plane z = 0, lies on an offset by 1
/// against z whose indicator is zero. Its vertices are on the offset of a
/// support at z = 1 and not on that of a support at z = 0.5.
#[test]
fn the_vertices_of_a_face_show_the_side_of_its_offset_surface() {
    for (height, assumed) in [("1", 0), ("0.5", 1)] {
        let file = explicit_tetrahedron_solid_file_extended(
            false,
            false,
            vec![
                OwnedTestEntity::new(
                    128,
                    0,
                    "SUPPORT",
                    "00010000",
                    format!("128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,{height},0,1,{height},1,0,{height},1,1,{height},0,1,0,1;"),
                ),
                OwnedTestEntity::new(140, 0, "OFFSET", "00010000", "140,0,0,0,1,57;"),
            ],
        );
        let result = decode(with_parameters(file, "510,13,1,1,37;", "510,59,1,1,37;"));
        assert_eq!(
            code_count(result.report(), IgesLossCode::OffsetSideAssumed),
            assumed,
            "{:#?}",
            result.report().losses
        );
        if assumed == 0 {
            assert_eq!(result.ir().geometry.faces.len(), 4);
            assert_lossless(&result);
            assert_valid_model(result.ir());
        }
    }
}

fn face_senses(ir: &CadIr) -> Vec<Sense> {
    ir.geometry.faces.iter().map(|face| face.sense).collect()
}

#[test]
fn a_face_sense_that_contradicts_its_loop_in_a_closed_shell_is_reversed() {
    let stated = decode(explicit_tetrahedron_solid_file());
    let result = decode(tetrahedron_with_turned_supports(1));

    assert_single_loss(&result, IgesLossCode::FaceSenseAssumed);
    assert!(mentions(result.report(), "1 face uses of a closed shell"));
    assert_eq!(
        face_senses(result.ir()),
        [
            Sense::Reversed,
            Sense::Forward,
            Sense::Forward,
            Sense::Forward
        ]
    );
    assert_eq!(
        result.ir().geometry.coedges,
        stated.ir().geometry.coedges,
        "the loops keep their traversal"
    );
    assert_outer_loops_counterclockwise_about_oriented_normal(result.ir());
    assert_valid_model(result.ir());
}

#[test]
fn face_senses_stay_as_stated_where_the_loops_have_no_majority() {
    for turned in [2, 3] {
        let result = decode(tetrahedron_with_turned_supports(turned));
        assert_lossless(&result);
        assert_eq!(face_senses(result.ir()), [Sense::Forward; 4], "{turned}");
        assert_valid_model(result.ir());
    }
}

#[test]
fn a_vertex_tolerance_that_covers_an_edge_is_refused() {
    for (end_x, decoded) in [("1.4", true), ("2.01", false)] {
        let result = decode(with_parameters(
            explicit_tetrahedron_solid_file(),
            "110,0,0,0,1,0,0;",
            &format!("110,0,0,0,{end_x},0,0;"),
        ));
        assert_eq!(!result.ir().geometry.faces.is_empty(), decoded, "{end_x}");
        assert_eq!(
            mentions(result.report(), ENDPOINTS_DISAGREE),
            !decoded,
            "{end_x}"
        );
        assert_valid_model(result.ir());
    }
}

#[test]
fn a_vertex_tolerance_that_covers_the_middle_of_a_closed_edge_is_refused() {
    for (vertex_x, decoded) in [("1.05", true), ("-0.1", false)] {
        let result = decode(owned_test_file(&[
            OwnedTestEntity::new(116, 0, "LOCATION", "00010000", "116,0,0,0,0;"),
            OwnedTestEntity::new(123, 0, "NORMAL", "00010000", "123,0,0,1;"),
            OwnedTestEntity::new(190, 0, "SURFACE", "00010000", "190,1,3;"),
            OwnedTestEntity::new(100, 0, "CIRCLE", "00010000", "100,0,0,0,1,0,1,0;"),
            OwnedTestEntity::new(
                502,
                1,
                "VERTICES",
                "00010000",
                format!("502,1,{vertex_x},0,0;"),
            ),
            OwnedTestEntity::new(504, 1, "EDGES", "00010001", "504,1,7,9,1,9,1;"),
            OwnedTestEntity::new(508, 1, "LOOP", "00010000", "508,1,0,11,1,1,0;"),
            OwnedTestEntity::new(510, 1, "FACE", "00010000", "510,5,1,1,13;"),
            OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,1,15,1;"),
        ]));
        assert_eq!(
            !result.ir().geometry.faces.is_empty(),
            decoded,
            "{vertex_x}"
        );
        assert_eq!(
            mentions(result.report(), ENDPOINTS_DISAGREE),
            !decoded,
            "{vertex_x}"
        );
        assert_valid_model(result.ir());
    }
}

#[test]
fn decode_preserves_a_face_with_no_explicit_outer_loop() {
    let result = decode(explicit_vertex_loop_file_with_outer_flag(false));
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
    crate::test_support::assert_lossless(&result);
}

#[test]
fn decode_rejects_closed_shell_with_inconsistent_radial_sense() {
    let result = decode(explicit_tetrahedron_solid_file_with_options(false, true));

    assert!(result
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.id.as_str() != "iges:model:body#D55"));
    assert!(crate::test_support::mentions(
        result.report(),
        "IGES entity type 186 form 0 geometry was not projected: closed shell does not use every edge exactly twice with opposite senses",
    ));
    assert_eq!(
        crate::test_support::iges_arena(&result, "entities").len(),
        28
    );
}

#[test]
fn decode_applies_manifold_solid_placement_at_body_scope_once() {
    let result = decode(explicit_tetrahedron_solid_file_with_transform(true));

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
    crate::test_support::assert_lossless(&result);
}

#[test]
fn two_solids_on_the_same_edge_curves_both_decode() {
    let result = decode(two_solids_of_one_shell_file());
    crate::test_support::assert_lossless(&result);
    for solid in ["D55", "D57"] {
        let prefix = format!("iges:model:edge#{solid}:");
        let edges = result.ir().geometry.edges.iter();
        let ranges = edges
            .filter(|edge| edge.id.as_str().starts_with(&prefix))
            .filter_map(cadmpeg_ir::topology::Edge::param_range)
            .count();
        assert_eq!(ranges, 6, "{solid}");
    }
}

#[test]
fn topology_that_needs_a_quarantined_edge_list_is_dropped_with_its_part() {
    let mut bytes = explicit_tetrahedron_solid_file();
    let edge_list = bytes
        .windows(8)
        .position(|window| window == b"504,6,21")
        .expect("edge-list Parameter Data");
    bytes[edge_list..edge_list + 3].copy_from_slice(b"505");

    let result = decode(bytes);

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

fn shared_composite_pcurve_loop_file(uses: usize) -> Vec<u8> {
    use crate::test_support::test_curves_and_surfaces::planar_nurbs_parameters;
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let entity = |entity_type, form, label: &str, status, parameters: String| {
        OwnedTestEntity::new(entity_type, form, label, status, parameters)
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
    let decode = |uses| decode(shared_composite_pcurve_loop_file(uses));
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
    crate::test_support::assert_lossless(&single);
    let expected = use_pcurves(&single);
    assert_eq!(expected.len(), 1);
    assert!(matches!(
        &expected[0].0,
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } if nurbs.degree() == 127
    ));

    let uses = 16;
    let shared = decode(uses);
    crate::test_support::assert_lossless(&shared);
    assert!(shared
        .ir()
        .geometry
        .bodies
        .iter()
        .any(|body| body.id.as_str() == "iges:model:body#D23"));
    assert_eq!(use_pcurves(&shared), vec![expected[0].clone(); uses]);
}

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
    let result = decode(bytes);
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
    let validation =
        cadmpeg_check::validate::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok());
}

#[test]
fn reversed_face_use_lists_parameter_curves_in_traversal_order() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;

    let result = decode(reversed_face_use_multi_pcurve_loop_file());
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
    let validation =
        cadmpeg_check::validate::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok());
}

#[test]
fn a_brep_input_read_only_by_a_dropped_loop_is_lost_with_its_give_up() {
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
            entities.push(OwnedTestEntity::new(
                entity_type,
                form,
                format!("{label}_{body_idx}"),
                status,
                parameters,
            ));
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
    let result = decode(bytes.clone());
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    crate::test_support::assert_lossless(&result);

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

#[test]
fn type508_reversed_edge_use_admits_pcurve_in_edge_curve_direction_and_refuses_forward_mismatch() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let build = |orientation_flag: i64, pcurve_params: &str| {
        owned_test_file(&[
            // D1: Vertex list (0,0,0), (2,0,0), (0,2,0)
            OwnedTestEntity::new(502, 1, "VERTS", "00010000", "502,3,0,0,0,2,0,0,0,2,0;"),
            // D3, D5, D7: Model-space edges
            OwnedTestEntity::new(110, 0, "E1", "00010000", "110,2,0,0,0,0,0;"),
            OwnedTestEntity::new(110, 0, "E2", "00010000", "110,2,0,0,0,2,0;"),
            OwnedTestEntity::new(110, 0, "E3", "00010000", "110,0,2,0,0,0,0;"),
            // D9: Edge list: E1 runs v2->v1, E2 runs v2->v3, E3 runs v3->v1
            OwnedTestEntity::new(
                504,
                1,
                "EDGES",
                "00010000",
                "504,3,3,1,2,1,1,5,1,2,1,3,7,1,3,1,1;",
            ),
            // D11: Planar NURBS surface [0,2]x[0,2] -> (u, v, 0)
            OwnedTestEntity::new(
                128,
                0,
                "SURF",
                "00010000",
                "128,1,1,1,1,0,0,1,0,0,0,0,2,2,0,0,2,2,1,1,1,1,0,0,0,2,0,0,0,2,0,2,2,0,0,2,0,2;",
            ),
            // D13: Pcurve for E1 (parameterized in E1 forward direction v2->v1: (2,0)->(0,0))
            OwnedTestEntity::new(110, 0, "PC1", "00010500", pcurve_params),
            // D15: Pcurve for E2: (2,0)->(0,2)
            OwnedTestEntity::new(110, 0, "PC2", "00010500", "110,2,0,0,0,2,0;"),
            // D17: Pcurve for E3: (0,2)->(0,0)
            OwnedTestEntity::new(110, 0, "PC3", "00010500", "110,0,2,0,0,0,0;"),
            // D19: Loop: E1 with orientation_flag (0=reversed v1->v2), E2 forward (v2->v3), E3 forward (v3->v1)
            OwnedTestEntity::new(
                508,
                1,
                "LOOP",
                "00010000",
                format!("508,3,0,9,1,{orientation_flag},1,0,13,0,9,2,1,1,0,15,0,9,3,1,1,0,17;"),
            ),
            // D21: Face
            OwnedTestEntity::new(510, 1, "FACE", "00010000", "510,11,1,1,19;"),
            // D23: Open shell (Form 2)
            OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,1,21,1;"),
        ])
    };

    // OF=0 (reversed edge-use v1->v2) with pcurve running in edge-curve direction (v2->v1)
    let reversed_ok = decode(build(0, "110,2,0,0,0,0,0;"));
    assert_eq!(
        reversed_ok.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        reversed_ok.report().losses
    );
    assert!(
        reversed_ok.report().losses.is_empty(),
        "losses={:#?}",
        reversed_ok.report().losses
    );
    let validation = cadmpeg_check::validate::validate_neutral(reversed_ok.ir())
        .expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);

    // OF=1 (forward edge-use) with backward pcurve remains refused
    let forward_bad = decode(build(1, "110,0,0,0,2,0,0;"));
    assert!(forward_bad.ir().geometry.faces.is_empty());
    assert!(forward_bad.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, crate::loss::IgesLossCode::GeometryNotProjected)
    }));
}

#[test]
fn explicit_loop_reports_a_support_check_over_the_blend_limit_as_unchecked() {
    use crate::test_support::test_curves_and_surfaces::planar_nurbs_parameters;

    let last = 255 + 1025 - 1;
    let pcurve = planar_nurbs_parameters(255, 1025, false, |index| {
        if index == 0 {
            [2.0, 0.0]
        } else if index == last {
            [0.0, 0.0]
        } else {
            [1.0, 5.0]
        }
    });
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(502, 1, "VERTS", "00010000", "502,3,0,0,0,2,0,0,0,2,0;"),
        OwnedTestEntity::new(110, 0, "E1", "00010000", "110,2,0,0,0,0,0;"),
        OwnedTestEntity::new(110, 0, "E2", "00010000", "110,2,0,0,0,2,0;"),
        OwnedTestEntity::new(110, 0, "E3", "00010000", "110,0,2,0,0,0,0;"),
        OwnedTestEntity::new(
            504,
            1,
            "EDGES",
            "00010000",
            "504,3,3,1,2,1,1,5,1,2,1,3,7,1,3,1,1;",
        ),
        OwnedTestEntity::new(
            128,
            0,
            "SURF",
            "00010000",
            "128,1,1,1,1,0,0,1,0,0,0,0,2,2,0,0,2,2,1,1,1,1,0,0,0,2,0,0,0,2,0,2,2,0,0,2,0,2;",
        ),
        OwnedTestEntity::new(126, 0, "PC1", "00010500", pcurve.as_str()),
        OwnedTestEntity::new(110, 0, "PC2", "00010500", "110,2,0,0,0,2,0;"),
        OwnedTestEntity::new(110, 0, "PC3", "00010500", "110,0,2,0,0,0,0;"),
        OwnedTestEntity::new(
            508,
            1,
            "LOOP",
            "00010000",
            "508,3,0,9,1,0,1,0,13,0,9,2,1,1,0,15,0,9,3,1,1,0,17;",
        ),
        OwnedTestEntity::new(510, 1, "FACE", "00010000", "510,11,1,1,19;"),
        OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,1,21,1;"),
    ]));
    let losses = &result.report().losses;
    assert_eq!(result.ir().geometry.faces.len(), 1, "{losses:#?}");
    assert!(
        code_count(result.report(), IgesLossCode::GeometryNotProjected) > 0,
        "{losses:#?}"
    );
    assert_eq!(
        code_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0,
        "{losses:#?}"
    );
}

#[test]
fn explicit_loop_keeps_pcurve_with_zero_use_flag_and_charges_noncanonical() {
    let build =
        |pcurve_status: &'static str, pcurve_params: &'static str| {
            owned_test_file(&[
            OwnedTestEntity::new(110, 0, "E1", "00010000", "110,0,0,0,2,0,0;"),
            OwnedTestEntity::new(110, 0, "E2", "00010000", "110,2,0,0,0,2,0;"),
            OwnedTestEntity::new(110, 0, "E3", "00010000", "110,0,2,0,0,0,0;"),
            OwnedTestEntity::new(126, 0, "PC1", pcurve_status, pcurve_params),
            OwnedTestEntity::new(502, 1, "V", "00010001", "502,3,0,0,0,2,0,0,0,2,0;"),
            OwnedTestEntity::new(504, 1, "E", "00010001", "504,3,1,9,1,9,2,3,9,2,9,3,5,9,3,9,1;"),
            OwnedTestEntity::new(
                128,
                0,
                "SURF",
                "00010000",
                "128,1,1,1,1,0,0,1,0,0,0,0,2,2,0,0,2,2,1,1,1,1,0,0,0,2,0,0,0,2,0,2,2,0,0,2,0,2;",
            ),
            OwnedTestEntity::new(110, 0, "PC2", "00010500", "110,2,0,0,0,2,0;"),
            OwnedTestEntity::new(110, 0, "PC3", "00010500", "110,0,2,0,0,0,0;"),
            OwnedTestEntity::new(
                508,
                1,
                "LOOP",
                "00010000",
                "508,3,0,11,1,1,1,0,7,0,11,2,1,1,0,15,0,11,3,1,1,0,17;",
            ),
            OwnedTestEntity::new(510, 1, "FACE", "00010000", "510,13,1,1,19;"),
            OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,1,21,1;"),
        ])
        };

    let missing_flag = decode(build(
        "00010000",
        "126,1,1,0,0,1,0,0,0,1,1,1,1,0,0,0,2,0,0,0,1;",
    ));
    assert_eq!(
        missing_flag.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        missing_flag.report().losses
    );
    assert!(
        code_count(
            missing_flag.report(),
            IgesLossCode::DirectoryMetadataNoncanonical
        ) > 0,
        "losses={:#?}",
        missing_flag.report().losses
    );

    let out_of_range = decode(build(
        "00010500",
        "126,2,2,0,0,1,0,0,0,0,1,1,1,1,1,1,0,0,0,1,5,0,2,0,0,0,1;",
    ));
    assert!(
        code_count(
            out_of_range.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ) > 0,
        "losses={:#?}",
        out_of_range.report().losses
    );
}

#[test]
fn explicit_solid_with_missing_edge_curve_keeps_readable_faces() {
    let result = decode(with_parameters(
        explicit_tetrahedron_solid_file(),
        "504,6,21,33,1",
        "504,6,99,33,1",
    ));
    assert!(
        !result.ir().geometry.faces.is_empty(),
        "expected readable faces to remain, losses={:#?}",
        result.report().losses
    );
}

/// The entities up to D21 of the two loops: L1 (D19) names a missing edge curve
/// after an edge with a vertex gap and a pcurve outside its support, and L2
/// (D21) is a clean triangle. `rest` follows them.
fn two_loop_file<const N: usize>(rest: [OwnedTestEntity; N]) -> Vec<u8> {
    let mut entities = vec![
        // D1: Vertex list V1(0,0,0), V2(1,0,0), V3(0,1,0), V4(2,0,0), V5(2,1,0)
        OwnedTestEntity::new(
            502,
            1,
            "V",
            "00010001",
            "502,5,0,0,0,1,0,0,0,1,0,2,0,0,2,1,0;",
        ),
        // D3: E1 curve for V1->V2 (start shifted by 1.5 along -X -> gap 1.5 > reach 1.0)
        OwnedTestEntity::new(110, 0, "E1", "00010000", "110,-1.5,0,0,1,0,0;"),
        // D5: E2 curve for V2->V3
        OwnedTestEntity::new(110, 0, "E2", "00010000", "110,1,0,0,0,1,0;"),
        // D7: Clean E4 curve V1->V4
        OwnedTestEntity::new(110, 0, "E4", "00010000", "110,0,0,0,2,0,0;"),
        // D9: Clean E5 curve V4->V5
        OwnedTestEntity::new(110, 0, "E5", "00010000", "110,2,0,0,2,1,0;"),
        // D11: Clean E6 curve V5->V1
        OwnedTestEntity::new(110, 0, "E6", "00010000", "110,2,1,0,0,0,0;"),
        // D13: Edge list (1:E1 V1->V2, 2:E2 V2->V3, 3:missing D99 V3->V1, 4:E4 V1->V4, 5:E5 V4->V5, 6:E6 V5->V1)
        OwnedTestEntity::new(
            504,
            1,
            "E",
            "00010001",
            "504,6,3,1,1,1,2,5,1,2,1,3,99,1,3,1,1,7,1,1,1,4,9,1,4,1,5,11,1,5,1,1;",
        ),
        // D15: Planar NURBS surface [0,2]x[0,2] -> (u, v, 0)
        OwnedTestEntity::new(
            128,
            0,
            "SURF",
            "00010000",
            "128,1,1,1,1,0,0,1,0,0,0,0,2,2,0,0,2,2,1,1,1,1,0,0,0,2,0,0,0,2,0,2,2,0,0,2,0,2;",
        ),
        // D17: Out-of-domain pcurve for E1 (extends to u=5, outside [0,2])
        OwnedTestEntity::new(
            126,
            0,
            "PC1",
            "00010500",
            "126,2,2,0,0,1,0,0,0,0,1,1,1,1,1,1,-1.5,0,0,1,5,0,2,0,0,0,1;",
        ),
        // D19: Loop L1 (uses E1 with gap+out-of-domain pcurve, E2, then failing E3)
        OwnedTestEntity::new(
            508,
            1,
            "L1",
            "00010000",
            "508,3,0,13,1,1,1,0,17,0,13,2,1,0,0,13,3,1,0;",
        ),
        // D21: Loop L2 (clean triangle using V1, V4, V5)
        OwnedTestEntity::new(
            508,
            1,
            "L2",
            "00010000",
            "508,3,0,13,4,1,0,0,13,5,1,0,0,13,6,1,0;",
        ),
    ];
    entities.extend(rest);
    owned_test_file(&entities)
}

#[test]
fn discarded_face_rolls_back_vertex_gaps_and_pcurve_domain_loss() {
    // Two-face open shell sharing vertex 1 (0,0,0):
    // - F1 (dropped) uses E1 with gap 1.5 > edge reach 1.0 on V1, an out-of-domain
    //   pcurve on E1, and E3 referencing a missing curve D99.
    // - F2 (kept) uses clean edges E4, E5, E6 between V1, V2, V3.
    let result = decode(two_loop_file([
        // D23: Face F1 (dropped)
        OwnedTestEntity::new(510, 1, "F1", "00010000", "510,15,1,1,19;"),
        // D25: Face F2 (kept)
        OwnedTestEntity::new(510, 1, "F2", "00010000", "510,15,1,1,21;"),
        // D27: Open shell (Form 2)
        OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,2,23,1,25,1;"),
    ]));
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "clean face must survive discarded face's edge gap, losses={:#?}",
        result.report().losses
    );
    assert!(
        vertex_tolerances(result.ir()).is_empty(),
        "discarded face gap must be rolled back"
    );
    assert_eq!(
        code_count(result.report(), IgesLossCode::EdgeVertexDisagrees),
        0,
        "losses={:#?}",
        result.report().losses
    );
    assert_eq!(
        code_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0,
        "discarded face pcurve domain loss must be rolled back, losses={:#?}",
        result.report().losses
    );
}

#[test]
fn a_face_keeps_its_outer_loop_when_an_inner_loop_is_not_read() {
    // The inner loop names a missing edge curve, or the face names a loop that
    // the file does not hold. Both give up that loop alone.
    for face in ["510,15,2,1,21,19;", "510,15,2,1,21,99;"] {
        let result = decode(two_loop_file([
            OwnedTestEntity::new(510, 1, "F1", "00010000", face),
            OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,1,23,1;"),
        ]));
        let losses = &result.report().losses;
        let faces = &result.ir().geometry.faces;
        assert_eq!(faces.len(), 1, "{face} {losses:#?}");
        assert!(faces[0].loops.is_partial(), "{face}");
        assert_eq!(faces[0].loops.stated().count(), 1, "{face}");
        assert!(!losses.is_empty(), "{face} {losses:#?}");
        assert!(vertex_tolerances(result.ir()).is_empty(), "{face}");
        assert_eq!(
            code_count(
                result.report(),
                IgesLossCode::BoundaryPcurveOutsideSupportDomain
            ),
            0,
            "{face} {losses:#?}"
        );
    }
}

#[test]
fn a_face_without_a_stated_outer_loop_keeps_the_loops_after_an_invalid_first_pointer() {
    let result = decode(two_loop_file([
        OwnedTestEntity::new(510, 1, "F1", "00010000", "510,15,2,0,2,21;"),
        OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,1,23,1;"),
    ]));
    let losses = &result.report().losses;
    let faces = &result.ir().geometry.faces;
    assert_eq!(faces.len(), 1, "{losses:#?}");
    assert!(faces[0].loops.is_partial());
    assert_eq!(faces[0].loops.stated().count(), 1);
    assert!(!losses.is_empty());
}

#[test]
fn type508_pcurve_uses_source_control_interval_bounds() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,15H20260714.000000,0.00001,2000.0,6Hauthor,3Horg,11,0,15H20260714.000000;";
    let build = |mid_v: &str| {
        crate::test_support::test_owned::owned_test_file_with_global(
            &[
                OwnedTestEntity::new(502, 1, "V", "00010001", "502,3,0,1000,0,1000,1000,0,0,0,0;"),
                OwnedTestEntity::new(110, 0, "E1", "00010000", "110,0,1000,0,1000,1000,0;"),
                OwnedTestEntity::new(110, 0, "E2", "00010000", "110,1000,1000,0,0,0,0;"),
                OwnedTestEntity::new(110, 0, "E3", "00010000", "110,0,0,0,0,1000,0;"),
                OwnedTestEntity::new(
                    504,
                    1,
                    "E",
                    "00010001",
                    "504,3,3,1,1,1,2,5,1,2,1,3,7,1,3,1,1;",
                ),
                OwnedTestEntity::new(
                    128,
                    0,
                    "SURF",
                    "00010000",
                    "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,1000,0,0,0,1000,0,1000,1000,0,0,1,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "PC1",
                    "00010500",
                    format!("126,2,2,0,0,1,0,0,0,0,1,1,1,1,1,1,0,1,0,0.5,{mid_v},0,1,1,0,0,1,0,0,1;"),
                ),
                OwnedTestEntity::new(
                    508,
                    1,
                    "L1",
                    "00010000",
                    "508,3,0,9,1,1,1,0,13,0,9,2,1,0,0,9,3,1,0;",
                ),
                OwnedTestEntity::new(510, 1, "F1", "00010000", "510,11,1,1,15;"),
                OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,1,17,1;"),
            ],
            global,
        )
    };
    let admitted = decode(build("1.000004"));
    assert_eq!(
        code_count(
            admitted.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0,
        "within source control interval must be admitted, losses={:#?}",
        admitted.report().losses
    );

    let rejected = decode(build("1.00002"));
    assert!(
        code_count(
            rejected.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ) > 0,
        "beyond source control interval must charge loss, losses={:#?}",
        rejected.report().losses
    );
}

#[test]
fn overflowed_loop_vertex_use_is_not_silently_dropped() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,6,1HM,1,1.0,15H20260714.000000,0.00001,2000.0,6Hauthor,3Horg,11,0,15H20260714.000000;";
    let bytes = crate::test_support::test_owned::owned_test_file_with_global(
        &[
            OwnedTestEntity::new(
                502,
                1,
                "V",
                "00010001",
                "502,4,0,1,0,1,1,0,0,0,0,1e307,0,0;",
            ),
            OwnedTestEntity::new(110, 0, "E1", "00010000", "110,0,1,0,1,1,0;"),
            OwnedTestEntity::new(110, 0, "E2", "00010000", "110,1,1,0,0,0,0;"),
            OwnedTestEntity::new(110, 0, "E3", "00010000", "110,0,0,0,0,1,0;"),
            OwnedTestEntity::new(
                504,
                1,
                "E",
                "00010001",
                "504,3,3,1,1,1,2,5,1,2,1,3,7,1,3,1,1;",
            ),
            OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
            OwnedTestEntity::new(
                508,
                1,
                "L1",
                "00010000",
                "508,4,0,9,1,1,0,0,9,2,1,0,0,9,3,1,0,1,1,4,0,0;",
            ),
            OwnedTestEntity::new(510, 1, "F1", "00010000", "510,11,1,1,13;"),
            OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,1,15,1;"),
        ],
        global,
    );
    let result = decode(bytes);
    assert!(
        result.ir().geometry.bodies.is_empty(),
        "post-scale overflowed Type 502 vertex list must produce no body: bodies={}, losses={:#?}",
        result.ir().geometry.bodies.len(),
        result.report().losses
    );
    assert!(
        result.report().losses.iter().any(|loss| {
            crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
                && loss.message.starts_with("part entity \"D1\" ")
        }),
        "expected geometry.not-projected for D1 vertex list, got {:#?}",
        result.report().losses
    );
}

#[test]
fn loop_vertex_use_with_non_finite_point_reports_loss() {
    use super::{
        stage_brep_body, BodyDefinition, BodyKind, BodyPcurveIndexes, BrepEdgesLookup,
        BrepPcurveLookup, BrepSharedContext, EdgesByCurve, FaceDefinition, FaceLoopPointers,
        LoopUse, ShellDefinition,
    };
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use std::collections::BTreeMap;

    let mut ir = CadIr::empty();
    let surface_id = crate::ids::surface(&crate::ids::Stem::directory(1_u32));
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
    ));
    let surface_positions = BTreeMap::from([(surface_id.as_str().to_owned(), 0)]);
    let curve_positions = BTreeMap::new();
    let vertex_lists = BTreeMap::from([(3, vec![Point3::new(f64::INFINITY, 0.0, 0.0)])]);
    let edge_lists = BTreeMap::new();
    let loops = BTreeMap::from([(
        5,
        vec![LoopUse::Vertex {
            vertex_list: 3,
            vertex_index: 0,
            pcurves: Vec::new(),
        }],
    )]);
    let faces = BTreeMap::from([(
        7,
        FaceDefinition {
            partial: false,
            surface: 1,
            loops: FaceLoopPointers::Unclassified {
                first: 5,
                rest: Vec::new(),
            },
        },
    )]);
    let shell_definitions = BTreeMap::from([(
        9,
        ShellDefinition {
            form: 2,
            faces: vec![(7, Sense::Forward)],
        },
    )]);
    let entry = crate::test_support::directory_target(9, 514);
    let definition = BodyDefinition {
        entry: &entry,
        kind: BodyKind::Sheet,
        shells: vec![(9, Sense::Forward)],
        closed: false,
        transform: None,
    };
    let entries = crate::directory::SeqIndex::default();
    let records = BTreeMap::new();
    let shared = BrepSharedContext {
        ir: &ir,
        surface_positions: &surface_positions,
        curve_positions: &curve_positions,
        shell_definitions: &shell_definitions,
        faces: &faces,
        loops: &loops,
        vertex_lists: &vertex_lists,
        edge_lists: &edge_lists,
        entries: &entries,
        records: &records,
        precision: crate::global::RealPrecision {
            single_significance: 6,
            double_significance: 15,
        },
        factor: 1.0,
        tolerance: 1.0e-6,
        _marker: std::marker::PhantomData,
    };
    let mut edges_by_curve = EdgesByCurve::default();
    let mut pcurve_indexes = BodyPcurveIndexes {
        model: None,
        composite: None,
    };
    let mut edges_lookup = BrepEdgesLookup::Owned(&mut edges_by_curve);
    let mut pcurve_lookup = BrepPcurveLookup::Owned(&mut pcurve_indexes);
    let staged = crate::test_support::with_service_context(&[], |ctx| {
        stage_brep_body(
            &definition,
            &shared,
            &mut edges_lookup,
            &mut pcurve_lookup,
            ctx,
        )
    })
    .expect("stage_brep_body");
    assert!(
        staged.candidate.is_none(),
        "non-finite loop vertex use must invalidate the body instead of continuing"
    );
    assert!(
        staged
            .losses
            .iter()
            .any(|loss| loss.message.contains("non-finite coordinate")),
        "expected non-finite coordinate loss, got {:#?}",
        staged.losses
    );
}
