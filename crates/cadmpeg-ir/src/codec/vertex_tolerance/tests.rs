// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{settle, widen};
use crate::annotations::{AnnotationBuilder, Annotations, StreamHandle};
use crate::codec::loss::DecodeLossCode;
use crate::codec::{DecodeBody, DecodeResult, Decoded};
use crate::document::Topology;
use crate::examples::unit_cube;
use crate::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use crate::math::{Point3, Vector3};
use crate::provenance::Exactness;
use crate::source_fidelity::SourceFidelity;
use crate::topology::PcurveUse;
use crate::units::FinitePoint3;
use crate::validate::validate_neutral;
use crate::CadIr;

mod stored_history;

fn cube_with_corner_at(corner: usize, position: Point3) -> CadIr {
    let mut ir = unit_cube().unwrap();
    let suffix = format!("point#{corner}");
    ir.geometry
        .points
        .iter_mut()
        .find(|point| point.id.as_str().ends_with(&suffix))
        .unwrap()
        .set_position(FinitePoint3::new(position).unwrap());
    ir
}

fn vertex_tolerance(geometry: &Topology, corner: usize) -> Option<f64> {
    let suffix = format!("vertex#{corner}");
    geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id.as_str().ends_with(&suffix))
        .unwrap()
        .tolerance
        .map(crate::scalar::PositiveLength::get)
}

#[test]
fn a_vertex_off_the_ends_of_its_edges_states_its_largest_distance_marked_derived() {
    let ir = cube_with_corner_at(0, Point3::new(-0.02, -0.02, -0.02));
    let decoded = Decoded {
        ir,
        body: DecodeBody::new(crate::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        )),
        source_fidelity: SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(
            b"test source",
        )),
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let result = DecodeResult::from_decoded(
        &ctx,
        decoded,
        crate::format_id!("test"),
        &crate::report::strictness::Strictness::default(),
        crate::codec::ContentDigest::Record,
    )
    .unwrap();
    ctx.finish_session().unwrap();

    let expected = 0.02 * 3.0_f64.sqrt();
    let stated = vertex_tolerance(&result.ir().geometry, 0).unwrap();
    assert!(
        (stated - expected).abs() <= 16.0 * f64::EPSILON * expected,
        "{stated}"
    );
    for corner in 1..8 {
        assert_eq!(vertex_tolerance(&result.ir().geometry, corner), None);
    }
    let vertex = result
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id.as_str().ends_with("vertex#0"))
        .unwrap();
    let note = &result.source_fidelity().annotations.exactness()[vertex.id.as_str()];
    assert_eq!(note.entity(), Exactness::ByteExact);
    assert_eq!(
        note.fields()
            .iter()
            .map(|(field, exactness)| (field.as_str(), *exactness))
            .collect::<Vec<_>>(),
        [("tolerance", Exactness::Derived)]
    );
    let widened = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == DecodeLossCode::VertexToleranceWidened.note("").code)
        .collect::<Vec<_>>();
    let [loss] = widened.as_slice() else {
        panic!("one loss for the widened vertex: {widened:?}");
    };
    assert_eq!(loss.severity, crate::report::Severity::Info);
    assert!(
        loss.message.starts_with("widened 1 vertex tolerance(s)")
            && loss.message.ends_with(&format!(": {}", vertex.id.as_str())),
        "{}",
        loss.message
    );
}

#[test]
fn a_vertex_on_a_carrier_far_from_its_end_keeps_its_tolerance() {
    let mut ir = cube_with_corner_at(1, Point3::new(5.0, 0.0, 0.0));
    let before = ir.clone();
    let mut annotations = Annotations::default();
    assert_eq!(
        widen(&mut ir, &mut annotations, &DecodePolicy::default()),
        []
    );
    assert_eq!(ir, before);
}

#[test]
fn a_vertex_whose_point_the_decoder_computed_keeps_its_tolerance() {
    let mut ir = cube_with_corner_at(0, Point3::new(-0.02, -0.02, -0.02));
    let point = ir
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str().ends_with("point#0"))
        .unwrap()
        .id
        .clone();
    let mut builder = AnnotationBuilder::new();
    builder.exactness(&point, Exactness::Derived);
    let mut annotations = builder.build();
    let before = ir.clone();
    assert_eq!(
        widen(&mut ir, &mut annotations, &DecodePolicy::default()),
        []
    );
    assert_eq!(ir, before);
}

fn cube_with_derived_fields(curve_field: &str, edge_field: &str) -> (CadIr, Annotations) {
    let ir = cube_with_corner_at(0, Point3::new(-0.02, -0.02, -0.02));
    let mut builder = AnnotationBuilder::new();
    for curve in &ir.geometry.curves {
        builder.derived(&curve.id, curve_field).unwrap();
    }
    for edge in &ir.geometry.edges {
        builder.derived(&edge.id, edge_field).unwrap();
    }
    (ir, builder.build())
}

#[test]
fn a_converted_line_direction_and_edge_range_leave_their_records_measured() {
    let (mut ir, mut annotations) =
        cube_with_derived_fields("geometry.value.direction", "carrier.param_range");
    let [widened] = &widen(&mut ir, &mut annotations, &DecodePolicy::default())[..] else {
        panic!("one loss");
    };
    assert!(
        widened.message.starts_with("widened 1 vertex tolerance(s)"),
        "{}",
        widened.message
    );
    let expected = 0.02 * 3.0_f64.sqrt();
    let stated = vertex_tolerance(&ir.geometry, 0).unwrap();
    assert!(
        (stated - expected).abs() <= 16.0 * f64::EPSILON * expected,
        "{stated}"
    );
}

#[test]
fn a_curve_whose_geometry_the_decoder_computed_keeps_its_vertices_tolerances() {
    for curve_field in ["geometry", "geometry.value.origin"] {
        let (mut ir, mut annotations) =
            cube_with_derived_fields(curve_field, "carrier.param_range");
        let before = ir.clone();
        assert_eq!(
            widen(&mut ir, &mut annotations, &DecodePolicy::default()),
            [],
            "{curve_field}"
        );
        assert_eq!(ir, before, "{curve_field}");
    }
}

fn cube_with_face_pcurves(position: Point3, axis: Vector3) -> (CadIr, Annotations) {
    let stored = unit_cube().unwrap();
    let mut ir = cube_with_corner_at(0, position);
    let corner = |vertex: &crate::ids::VertexId| {
        let vertex = stored
            .geometry
            .vertices
            .iter()
            .find(|candidate| &candidate.id == vertex)
            .unwrap();
        stored
            .geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap()
            .position()
            .get()
    };
    let on_plane = |coedge: &crate::topology::Coedge| {
        let edge = stored
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap();
        edge.vertices().all(|vertex| {
            let at = corner(vertex);
            at.x * axis.x + at.y * axis.y + at.z * axis.z == 0.0
        })
    };
    let face = stored
        .geometry
        .faces
        .iter()
        .find(|face| {
            stored
                .geometry
                .loops
                .iter()
                .filter(|lp| lp.face == face.id)
                .all(|lp| {
                    stored
                        .geometry
                        .coedges
                        .iter()
                        .filter(|coedge| coedge.owner_loop == lp.id)
                        .all(on_plane)
                })
        })
        .unwrap();
    let plane = stored
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .unwrap()
        .geometry
        .solved()
        .unwrap()
        .clone();
    let loops: Vec<_> = stored
        .geometry
        .loops
        .iter()
        .filter(|lp| lp.face == face.id)
        .map(|lp| lp.id.clone())
        .collect();
    for coedge in &mut ir.geometry.coedges {
        if !loops.contains(&coedge.owner_loop) {
            continue;
        }
        let edge = stored
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap();
        let ends = edge.ends.as_ref().unwrap();
        let uv = |vertex| {
            crate::eval::analytic_surface_parameters_solved(&plane, corner(vertex))
                .unwrap()
                .get()
        };
        let pcurve: crate::ids::PcurveId =
            format!("test:model:pcurve#{}", ir.geometry.pcurves.len())
                .try_into()
                .unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    PcurveNurbsPoles::Polynomial {
                        points: vec![uv(&ends.start), uv(&ends.end)],
                    },
                    false,
                )
                .unwrap(),
            },
            metadata: PcurveMetadata::default(),
        });
        coedge.pcurves.push(PcurveUse {
            pcurve,
            isoparametric: None,
            parameter_range: None,
        });
    }
    let mut builder = AnnotationBuilder::new();
    for curve in &ir.geometry.curves {
        builder.exactness(&curve.id, Exactness::Derived);
    }
    (ir, builder.build())
}

#[test]
fn a_vertex_off_its_face_surface_states_its_distance_from_the_pcurve_images() {
    let (mut ir, mut annotations) =
        cube_with_face_pcurves(Point3::new(0.0, 0.0, -0.03), Vector3::new(0.0, 0.0, 1.0));
    let [widened] = &widen(&mut ir, &mut annotations, &DecodePolicy::default())[..] else {
        panic!("one loss");
    };
    assert!(
        widened.message.starts_with("widened 1 vertex tolerance(s)"),
        "{}",
        widened.message
    );
    let stated = vertex_tolerance(&ir.geometry, 0).unwrap();
    assert!(
        (stated - 0.03).abs() <= 16.0 * f64::EPSILON * 0.03,
        "{stated}"
    );
}

#[test]
fn a_vertex_on_its_face_surface_keeps_its_tolerance_against_the_pcurve_images() {
    let (mut ir, mut annotations) =
        cube_with_face_pcurves(Point3::new(0.0, 0.0, -0.03), Vector3::new(1.0, 0.0, 0.0));
    let before = ir.clone();
    assert_eq!(
        widen(&mut ir, &mut annotations, &DecodePolicy::default()),
        []
    );
    assert_eq!(ir, before);
}

#[test]
fn a_session_refusal_widens_nothing_and_is_charged() {
    let mut ir = cube_with_corner_at(0, Point3::new(-0.02, -0.02, -0.02));
    let before = ir.clone();
    let mut annotations = Annotations::default();
    let mut policy = DecodePolicy::default();
    policy.limits.max_recursion_depth = 0;
    let [loss] = &widen(&mut ir, &mut annotations, &policy)[..] else {
        panic!("one loss");
    };
    assert_eq!(
        loss.code,
        DecodeLossCode::VertexToleranceUnmeasured.note("").code
    );
    assert_eq!(loss.severity, crate::report::Severity::Warning);
    assert_eq!(ir, before);
    assert_eq!(annotations, Annotations::default());
}

fn gaps_on(ir: &CadIr, holder: &str) -> usize {
    validate_neutral(ir)
        .unwrap()
        .findings
        .iter()
        .filter(|finding| {
            finding.message.contains("miss the edge's vertex positions")
                && (finding.entity.as_deref() == Some(holder)
                    || finding.related.first().map(String::as_str) == Some(holder))
        })
        .count()
}

fn assert_widened_in_deltas(mut ir: CadIr, keys: &[String]) -> CadIr {
    let mut annotations = Annotations::default();
    let losses = widen(&mut ir, &mut annotations, &DecodePolicy::default());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        DecodeLossCode::VertexToleranceWidened.note("").code
    );
    assert!(
        loss.message
            .starts_with(&format!("widened {} vertex tolerance(s)", keys.len()))
            && loss.message.ends_with(&format!(": {}", keys.join(", "))),
        "{}",
        loss.message
    );
    let marked = annotations
        .exactness()
        .iter()
        .map(|(key, note)| {
            assert_eq!(note.entity(), Exactness::ByteExact);
            assert_eq!(
                note.fields()
                    .iter()
                    .map(|(field, exactness)| (field.as_str(), *exactness))
                    .collect::<Vec<_>>(),
                [("tolerance", Exactness::Derived)]
            );
            key.as_str().to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(marked, keys);
    ir
}

fn delta_vertex_tolerance(delta: &crate::design::evaluation::StateDelta, corner: usize) -> f64 {
    vertex_tolerance(&delta.records, corner).unwrap()
}

fn vertex_id(ir: &CadIr, corner: usize) -> String {
    let suffix = format!("vertex#{corner}");
    ir.geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id.as_str().ends_with(&suffix))
        .unwrap()
        .id
        .as_str()
        .to_owned()
}

fn moved_corner_gap() -> f64 {
    0.02 * 3.0_f64.sqrt()
}

fn moved_origin_corner(ir: &CadIr) -> crate::topology::Point {
    moved_point(
        ir,
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(-0.02, -0.02, -0.02),
    )
}

fn assert_close(stated: f64, expected: f64) {
    assert!(
        (stated - expected).abs() <= 16.0 * f64::EPSILON * expected,
        "{stated}"
    );
}

#[test]
fn an_evaluation_vertex_off_an_edge_its_delta_does_not_restate_is_widened_in_its_delta() {
    let mut ir = crate::validate::design::fixture::document();
    let corner = moved_origin_corner(&ir);
    let evaluation = &mut ir.design.evaluations[0];
    let holder = evaluation.id.as_str().to_owned();
    evaluation.content.as_mut().unwrap().delta.records.points = vec![corner];
    assert!(gaps_on(&ir, &holder) > 0);
    let key = format!("{holder} {}", vertex_id(&ir, 0));
    let ir = assert_widened_in_deltas(ir, &[key]);
    let delta = &ir.design.evaluations[0].content.as_ref().unwrap().delta;
    assert_close(delta_vertex_tolerance(delta, 0), moved_corner_gap());
    assert_eq!(delta.records.vertices.len(), 1);
    assert_eq!(vertex_tolerance(&ir.geometry, 0), None);
    assert_eq!(gaps_on(&ir, &holder), 0);
}

fn moved_edge_line(ir: &CadIr, offset: f64) -> crate::geometry::Curve {
    let mut line = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str().ends_with("curve#0"))
        .unwrap()
        .clone();
    line.geometry =
        crate::geometry::CurveGeometry::Solved(crate::geometry::SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, -offset),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
    line
}

#[test]
fn a_base_vertex_copied_into_a_delta_is_annotated_as_the_base_record_with_a_derived_tolerance() {
    let mut ir = crate::validate::design::fixture::document();
    let first = ir.design.evaluations[0].id.clone();
    let line = moved_edge_line(&ir, 0.05);
    ir.design.evaluations[0]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
        .curves = vec![line];
    let mut chained = ir.design.evaluations[0].clone();
    chained.id = crate::validate::design::fixture::id("evaluation", "a-chained");
    let content = chained.content.as_mut().unwrap();
    content.base = crate::design::evaluation::StateBase::Evaluation(first.clone());
    content.delta.records.curves = vec![moved_edge_line(&ir, 0.08)];
    let second = chained.id.clone();
    ir.design.evaluations.insert(0, chained);
    let vertex = vertex_id(&ir, 0);
    let stream = StreamHandle::new(crate::stream_name!("source"));
    let mut builder = AnnotationBuilder::new();
    builder.note(&vertex, &stream, 11, None);
    let mut annotations = builder.build();
    let read = annotations.provenance[vertex.as_str()].clone();
    let losses = widen(&mut ir, &mut annotations, &DecodePolicy::default());
    assert_eq!(losses.len(), 1, "{losses:?}");
    for holder in [first.as_str(), second.as_str()] {
        let key = format!("{holder} {vertex}");
        assert_eq!(annotations.provenance[key.as_str()], read);
        let note = &annotations.exactness()[key.as_str()];
        assert_eq!(note.entity(), Exactness::ByteExact);
        assert_eq!(
            note.fields()
                .iter()
                .map(|(field, exactness)| (field.as_str(), *exactness))
                .collect::<Vec<_>>(),
            [("tolerance", Exactness::Derived)]
        );
    }
    let other = format!("{first} {}", vertex_id(&ir, 1));
    assert!(!annotations.provenance.contains_key(other.as_str()));
    let [chained, base] = &ir.design.evaluations[..2] else {
        panic!("unexpected branch")
    };
    assert_close(
        delta_vertex_tolerance(&chained.content.as_ref().unwrap().delta, 0),
        0.08,
    );
    assert_close(
        delta_vertex_tolerance(&base.content.as_ref().unwrap().delta, 0),
        0.05,
    );
}

#[test]
fn a_ceiling_met_in_the_resolved_states_keeps_the_current_widening_and_is_charged() {
    let mut ir = crate::validate::design::fixture::document();
    let corner = moved_origin_corner(&ir);
    for point in &mut ir.geometry.points {
        if point.id == corner.id {
            *point = corner.clone();
        }
    }
    let line = moved_edge_line(&ir, 0.05);
    ir.design.evaluations[0]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
        .curves = vec![line];
    let before = ir.design.clone();
    let mut annotations = Annotations::default();
    let mut policy = DecodePolicy::default();
    policy.limits.max_recursion_depth = 1;
    let losses = widen(&mut ir, &mut annotations, &policy);
    let [widened, unmeasured] = &losses[..] else {
        panic!("two losses: {losses:?}");
    };
    assert_eq!(
        widened.code,
        DecodeLossCode::VertexToleranceWidened.note("").code
    );
    assert!(
        widened
            .message
            .ends_with(&format!(": {}", vertex_id(&ir, 0))),
        "{}",
        widened.message
    );
    assert_eq!(
        unmeasured.code,
        DecodeLossCode::VertexToleranceUnmeasured.note("").code
    );
    assert!(
        unmeasured
            .message
            .ends_with(&format!(": {}", ir.design.evaluations[0].id.as_str())),
        "{}",
        unmeasured.message
    );
    assert_close(
        vertex_tolerance(&ir.geometry, 0).unwrap(),
        moved_corner_gap(),
    );
    assert_eq!(ir.design, before);
}

#[test]
fn a_base_vertex_that_a_delta_moves_an_edge_away_from_is_widened_in_that_delta() {
    let mut ir = crate::validate::design::fixture::document();
    let mut line = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str().ends_with("curve#0"))
        .unwrap()
        .clone();
    line.geometry =
        crate::geometry::CurveGeometry::Solved(crate::geometry::SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, -0.05),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
    let evaluation = &mut ir.design.evaluations[0];
    let holder = evaluation.id.as_str().to_owned();
    evaluation.content.as_mut().unwrap().delta.records.curves = vec![line];
    assert!(gaps_on(&ir, &holder) > 0);
    let keys = [0, 1].map(|corner| format!("{holder} {}", vertex_id(&ir, corner)));
    let ir = assert_widened_in_deltas(ir, &keys);
    let delta = &ir.design.evaluations[0].content.as_ref().unwrap().delta;
    assert_close(delta_vertex_tolerance(delta, 0), 0.05);
    assert_close(delta_vertex_tolerance(delta, 1), 0.05);
    for corner in 0..8 {
        assert_eq!(vertex_tolerance(&ir.geometry, corner), None);
    }
    assert_eq!(gaps_on(&ir, &holder), 0);
}

#[test]
fn a_state_measured_after_its_base_restates_no_vertex_its_base_widens() {
    let mut ir = crate::validate::design::fixture::document();
    let corner = moved_origin_corner(&ir);
    let far = ir
        .geometry
        .points
        .iter()
        .find(|point| point.position().get() == Point3::new(10.0, 10.0, 10.0))
        .unwrap()
        .clone();
    let base = &mut ir.design.evaluations[0];
    base.content.as_mut().unwrap().delta.records.points = vec![corner];
    let holder = base.id.as_str().to_owned();
    let mut chained = base.clone();
    chained.id = crate::validate::design::fixture::id("evaluation", "a-chained");
    let content = chained.content.as_mut().unwrap();
    content.base = crate::design::evaluation::StateBase::Evaluation(base.id.clone());
    content.delta.records.points = vec![far];
    assert!(chained.id < base.id);
    ir.design.evaluations.insert(0, chained);
    let key = format!("{holder} {}", vertex_id(&ir, 0));
    let ir = assert_widened_in_deltas(ir, &[key]);
    let [chained, base] = &ir.design.evaluations[..2] else {
        panic!("unexpected branch")
    };
    assert!(chained
        .content
        .as_ref()
        .unwrap()
        .delta
        .records
        .vertices
        .is_empty());
    assert_close(
        delta_vertex_tolerance(&base.content.as_ref().unwrap().delta, 0),
        moved_corner_gap(),
    );
}

fn gaps(ir: &CadIr) -> usize {
    validate_neutral(ir)
        .unwrap()
        .findings
        .iter()
        .filter(|finding| finding.message.contains("miss the edge's vertex positions"))
        .count()
}

fn moved_point(ir: &CadIr, at: Point3, to: Point3) -> crate::topology::Point {
    let mut point = ir
        .geometry
        .points
        .iter()
        .find(|point| point.position().get() == at)
        .unwrap()
        .clone();
    point.set_position(FinitePoint3::new(to).unwrap());
    point
}

fn chained_corner_points(ir: &CadIr) -> Vec<crate::topology::Point> {
    vec![
        moved_origin_corner(ir),
        moved_point(
            ir,
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(10.0 - 0.015_625, 0.0, 0.0),
        ),
        moved_point(
            ir,
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(10.0, 10.0 - 0.011_718_75, 0.0),
        ),
    ]
}

#[test]
fn a_chain_of_vertices_each_kept_by_a_miss_at_the_one_before_is_widened_in_turn() {
    let mut ir = unit_cube().unwrap();
    for moved in chained_corner_points(&ir) {
        for point in &mut ir.geometry.points {
            if point.id == moved.id {
                *point = moved.clone();
            }
        }
    }
    assert!(gaps(&ir) > 0);
    let mut annotations = Annotations::default();
    let losses = widen(&mut ir, &mut annotations, &DecodePolicy::default());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        DecodeLossCode::VertexToleranceWidened.note("").code
    );
    let vertices = [0, 1, 2].map(|corner| vertex_id(&ir, corner));
    assert!(
        loss.message.starts_with("widened 3 vertex tolerance(s)")
            && loss
                .message
                .ends_with(&format!(": {}", vertices.join(", "))),
        "{}",
        loss.message
    );
    assert_close(
        vertex_tolerance(&ir.geometry, 0).unwrap(),
        moved_corner_gap(),
    );
    assert_close(vertex_tolerance(&ir.geometry, 1).unwrap(), 0.015_625);
    assert_close(vertex_tolerance(&ir.geometry, 2).unwrap(), 0.011_718_75);
    let largest: f64 = loss
        .message
        .split_once("the largest widening is ")
        .and_then(|(_, rest)| rest.split_once(" mm"))
        .map(|(value, _)| value.parse().unwrap())
        .unwrap();
    assert_close(largest, moved_corner_gap() - ir.tolerances.linear.get());
    assert_eq!(gaps(&ir), 0);
}

#[test]
fn a_chain_of_state_vertices_each_kept_by_a_miss_at_the_one_before_is_widened_in_its_delta() {
    let mut ir = crate::validate::design::fixture::document();
    let points = chained_corner_points(&ir);
    let evaluation = &mut ir.design.evaluations[0];
    let holder = evaluation.id.as_str().to_owned();
    evaluation.content.as_mut().unwrap().delta.records.points = points;
    assert!(gaps_on(&ir, &holder) > 0);
    let keys = [0, 1, 2].map(|corner| format!("{holder} {}", vertex_id(&ir, corner)));
    let ir = assert_widened_in_deltas(ir, &keys);
    let delta = &ir.design.evaluations[0].content.as_ref().unwrap().delta;
    assert_close(delta_vertex_tolerance(delta, 0), moved_corner_gap());
    assert_close(delta_vertex_tolerance(delta, 1), 0.015_625);
    assert_close(delta_vertex_tolerance(delta, 2), 0.011_718_75);
    assert_eq!(gaps_on(&ir, &holder), 0);
}

fn a_measure(widened: &[(&str, f64)]) -> BTreeMap<String, f64> {
    widened
        .iter()
        .map(|&(vertex, tolerance)| (vertex.to_owned(), tolerance))
        .collect()
}

#[test]
fn settling_stops_unsettled_after_one_measure_more_than_the_geometry_holds_vertices() {
    let mut again = 0;
    let settled = settle(2, a_measure(&[("a", 1.0)]), |_| {
        again += 1;
        Ok(a_measure(&[("a", 1.0 + f64::from(again))]))
    })
    .unwrap();
    assert_eq!(again, 2);
    assert!(!settled.settled);
    assert_eq!(settled.widened, BTreeMap::from([("a".into(), 3.0)]));
}

fn single_edge_ir(
    curve_geometry: crate::geometry::CurveGeometry,
    curve_range: Option<[f64; 2]>,
    edge_range: [f64; 2],
    start_pos: Point3,
    end_pos: Point3,
) -> CadIr {
    use crate::geometry::Curve;
    use crate::ids::{CurveId, EdgeId, PointId, VertexId};
    use crate::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};

    let mut ir = CadIr::empty();
    let p0 = PointId::mint("test:model:point#0").unwrap();
    let p1 = PointId::mint("test:model:point#1").unwrap();
    let v0 = VertexId::mint("test:model:vertex#0").unwrap();
    let v1 = VertexId::mint("test:model:vertex#1").unwrap();
    let c0 = CurveId::mint("test:model:curve#0").unwrap();
    let e0 = EdgeId::mint("test:model:edge#0").unwrap();
    ir.geometry.points.push(Point::new(
        p0.clone(),
        FinitePoint3::new(start_pos).unwrap(),
        None,
    ));
    ir.geometry.points.push(Point::new(
        p1.clone(),
        FinitePoint3::new(end_pos).unwrap(),
        None,
    ));
    ir.geometry.vertices.push(Vertex::new(v0.clone(), p0));
    ir.geometry.vertices.push(Vertex::new(v1.clone(), p1));
    ir.geometry.curves.push(Curve {
        id: c0.clone(),
        geometry: curve_geometry,
        parameter_range: curve_range
            .map(|r| crate::topology::IncreasingParameterInterval::new(r).unwrap()),
        source_object: None,
    });
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds { start: v0, end: v1 }),
        ..Edge::new(e0, EdgeCarrier::new(Some(c0), Some(edge_range)).unwrap())
    });
    ir
}

#[test]
fn a_vertex_on_an_unbounded_parabola_or_hyperbola_widens_to_its_distance() {
    use crate::geometry::analytic::{HyperbolaCurve, ParabolaCurve};
    use crate::geometry::{CurveGeometry, SolvedCurveGeometry};

    let axis = Vector3::new(0.0, 0.0, 1.0);
    let major = Vector3::new(1.0, 0.0, 0.0);
    let cases = [
        (
            "parabola",
            CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
                ParabolaCurve::try_new(Point3::new(0.0, 0.0, 0.0), axis, major, 1.0).unwrap(),
            )),
            Point3::new(0.0, 0.0, 0.02),
            Point3::new(1.0, 2.0, 0.0),
        ),
        (
            "hyperbola",
            CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
                HyperbolaCurve::try_new(Point3::new(0.0, 0.0, 0.0), axis, major, 1.0, 1.0).unwrap(),
            )),
            Point3::new(1.0, 0.0, 0.02),
            Point3::new(1.0_f64.cosh(), 1.0_f64.sinh(), 0.0),
        ),
    ];
    for (name, geometry, start_pos, end_pos) in cases {
        let mut ir = single_edge_ir(geometry.clone(), None, [0.0, 1.0], start_pos, end_pos);
        ir.tolerances.linear = crate::scalar::PositiveLength::new(1e-6).unwrap();
        let mut annotations = Annotations::default();
        widen(&mut ir, &mut annotations, &DecodePolicy::default());
        let widened = vertex_tolerance(&ir.geometry, 0);
        assert!(
            widened.is_some_and(|tol| (tol - 0.02).abs() <= 1e-12),
            "{name}: expected tolerance ~= 0.02, got {widened:?}"
        );

        // A vertex lying 0.02 from the curve at t = 1.0 (not t = 0.0) while
        // the edge ends at t = 0.0 (far away) must NOT be widened.
        let near_t1 = Point3::new(end_pos.x, end_pos.y, 0.02);
        let mut far = single_edge_ir(geometry, None, [0.0, 1.0], near_t1, end_pos);
        far.tolerances.linear = crate::scalar::PositiveLength::new(1e-6).unwrap();
        let mut annotations = Annotations::default();
        widen(&mut far, &mut annotations, &DecodePolicy::default());
        assert_eq!(
            vertex_tolerance(&far.geometry, 0),
            None,
            "{name}: vertex far from t=0 but near t=1 must not be widened"
        );
    }
}

#[test]
fn a_vertex_near_a_closer_curve_branch_between_samples_is_not_widened() {
    use crate::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    use crate::geometry::{CurveGeometry, SolvedCurveGeometry};

    // Degree-1 polyline over [0, 1]: at t = 0 it is at distance 1.5 from the
    // vertex (0, 0, 0); at t = 32/64 it sits at distance 1.0 (the lowest of
    // the 65 uniform samples); between samples 16/64 and 17/64 it dips to
    // distance 0.01 (both surrounding samples are at distance 1.1).
    let knots = vec![
        0.0,
        0.0,
        15.0 / 64.0,
        16.0 / 64.0,
        16.5 / 64.0,
        17.0 / 64.0,
        18.0 / 64.0,
        32.0 / 64.0,
        1.0,
        1.0,
    ];
    let points = vec![
        Point3::new(1.5, 0.0, 0.0),
        Point3::new(0.0, 1.2, 0.0),
        Point3::new(0.0, 1.1, 0.0),
        Point3::new(0.0, 0.01, 0.0),
        Point3::new(0.0, 1.1, 0.0),
        Point3::new(0.0, 1.2, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(1.5, 0.0, 0.0),
    ];
    let nurbs = NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap();
    let mut ir = single_edge_ir(
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        Some([0.0, 1.0]),
        [0.0, 1.0],
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.5, 0.0, 0.0),
    );
    let mut annotations = Annotations::default();
    widen(&mut ir, &mut annotations, &DecodePolicy::default());
    assert_eq!(
        vertex_tolerance(&ir.geometry, 0),
        None,
        "vertex must not be widened against a curve that passes within 0.01"
    );
}

#[test]
fn nurbs_distance_handles_diagonal_cubic_rational_cubic_tiny_distance_and_many_spans() {
    use super::{curve_distance, nurbs_distance, NurbsDistance};
    use crate::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    use crate::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use crate::ids::CurveId;

    let value_of = |res: Option<NurbsDistance>| match res.expect("must not return None") {
        NurbsDistance::Exact(d) | NurbsDistance::UpperBound(d) => d,
    };

    // 1. Diagonal cubic quarter-circle arc (k = 4*(sqrt(2)-1)/3).
    let k = 0.552_284_749_830_793_6_f64;
    let arc = NurbsCurve::new(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, k, 0.0),
                Point3::new(k, 1.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
        },
        false,
    )
    .unwrap();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let arc_curve = Curve {
        id: CurveId::mint("test:model:curve#arc").unwrap(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(arc.clone())),
        parameter_range: None,
        source_object: None,
    };
    for (query, expected) in [
        (Point3::new(0.0, 0.0, 0.0), 1.0),
        (Point3::new(0.3, 0.3, 0.0), 1.0 - (0.3_f64 * 2.0_f64.sqrt())),
        (Point3::new(1.5, 1.5, 0.0), (1.5_f64 * 2.0_f64.sqrt()) - 1.0),
        (
            Point3::new(0.7, 0.7, 0.01),
            (0.7_f64 * 2.0_f64.sqrt() - 1.0).hypot(0.01),
        ),
    ] {
        let got = value_of(nurbs_distance(&arc, None, query));
        assert!(
            (got - expected).abs() <= 1e-3,
            "arc at {query:?}: expected {expected}, got {got}"
        );
        let fallback_got = curve_distance(&ctx, &arc_curve, query).unwrap().unwrap();
        assert!(
            (fallback_got - expected).abs() <= 1e-3,
            "curve_distance arc at {query:?}: expected {expected}, got {fallback_got}"
        );
    }

    // 2. Rational cubic queried at (0, 0.2, 0).
    let rational = NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(0.0, 4.0, 0.0),
            Point3::new(-1.0, 0.0, 0.0),
        ],
        Some(vec![1.0, 2.0, 0.5, 1.0]),
        false,
    )
    .unwrap();
    let rational_query = Point3::new(0.0, 0.2, 0.0);
    let rat_got = value_of(nurbs_distance(&rational, None, rational_query));
    assert!(
        (rat_got - 0.840_042_510_441_339).abs() <= 1e-6,
        "rational cubic: got {rat_got}"
    );

    // 3. Quadratic Bezier with true distance 5e-14 (below old 1e-12 floor).
    let tiny = NurbsCurve::new(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![
                Point3::new(1e-12, 0.0, 0.0),
                Point3::new(0.0, 1e-13, 0.0),
                Point3::new(-1e-12, 0.0, 0.0),
            ],
        },
        false,
    )
    .unwrap();
    let tiny_got = nurbs_distance(&tiny, None, Point3::new(0.0, 0.0, 0.0)).unwrap();
    let NurbsDistance::Exact(tiny_d) = tiny_got else {
        panic!("expected Exact for tiny quadratic");
    };
    assert!(
        (tiny_d - 5e-14).abs() <= 1e-20,
        "tiny quadratic: expected 5e-14, got {tiny_d}"
    );

    // 4. 3,000-span polyline with wide-bbox spans ahead of a close span at d = 0.1.
    let span_count = 3000_usize;
    let mut knots = Vec::with_capacity(span_count + 3);
    knots.push(0.0);
    for i in 0..=span_count {
        knots.push(f64::from(u32::try_from(i).unwrap()));
    }
    knots.push(f64::from(u32::try_from(span_count).unwrap()));
    let mut points = Vec::with_capacity(span_count + 1);
    for i in 0..=span_count {
        if i == span_count - 1 {
            points.push(Point3::new(0.0, 0.1, 0.0));
        } else if i % 2 == 0 {
            points.push(Point3::new(-10.0, 10.0, 0.0));
        } else {
            points.push(Point3::new(10.0, 10.0, 0.0));
        }
    }
    let many = NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap();
    let many_got = value_of(nurbs_distance(&many, None, Point3::new(0.0, 0.0, 0.0)));
    assert!(
        (many_got - 0.1).abs() <= 1e-6,
        "3000-span curve: expected 0.1, got {many_got}"
    );
}

#[test]
fn parabola_distance_scales_when_discriminant_overflows() {
    use super::parabola_distance;
    use crate::geometry::analytic::ParabolaCurve;
    use crate::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use crate::ids::CurveId;

    let parabola = ParabolaCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .unwrap();
    let curve = Curve {
        id: CurveId::mint("test:model:curve#parabola").unwrap(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Parabola(parabola)),
        parameter_range: None,
        source_object: None,
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();

    // Discriminant (q/2)^2 overflows in unscaled form when py = 1e160.
    let d1 = parabola_distance(&ctx, &curve, &parabola, Point3::new(0.0, 1e160, 0.0))
        .unwrap()
        .expect("scaled cubic handles py = 1e160");
    assert!(d1.is_finite() && d1 <= 1e160, "got {d1}");

    // At (1e160, 1e160, 0), t = 1e80 gives distance ~1e160, strictly below
    // vertex distance sqrt(2) * 1e160.
    let d2 = parabola_distance(&ctx, &curve, &parabola, Point3::new(1e160, 1e160, 0.0))
        .unwrap()
        .expect("scaled cubic handles px = py = 1e160");
    let vertex_dist = 2.0_f64.sqrt() * 1e160;
    assert!(
        d2.is_finite() && d2 < 0.9 * vertex_dist,
        "expected distance below vertex {vertex_dist}, got {d2}"
    );
}
